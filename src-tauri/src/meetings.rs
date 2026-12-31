//! Records meetings: microphone and system sound in, a transcript and a summary out.

use crate::{
    dictation::Dictation,
    recorder::{Input, Recording},
    status::{Phase, Status},
};
use anyhow::{bail, Result};
use serde::Serialize;
use std::{
    os::windows::io::AsRawHandle,
    path::PathBuf,
    process::Child,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use talkspool_core::{
    clip::Clip,
    meeting::{Archive, Header, Line, Meeting, Segmenter, Speaker, Speech, Timeline},
    notes,
};
use tauri::{AppHandle, Emitter, Manager};
use windows_sys::Win32::System::{
    JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    },
    Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED},
};

/// How often new audio is looked at.
const STEP: Duration = Duration::from_millis(200);
/// How often to check for unplugged or switched devices.
const DEVICE_CHECK: Duration = Duration::from_secs(2);

/// Speech from a meeting, on its way to the transcriber.
pub struct Piece {
    pub speaker: Speaker,
    pub start_ms: u64,
    pub end_ms: u64,
    pub clip: Clip,
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Model {
    Missing,
    Downloading { percent: u8 },
    Ready,
}

#[derive(Clone, Serialize)]
pub struct Overview {
    /// The meeting being recorded.
    recording: Option<u64>,
    /// The meeting whose last words are still being transcribed.
    finishing: Option<u64>,
    summarizing: Option<u64>,
    model: Model,
    error: Option<String>,
    meetings: Vec<Header>,
}

struct State {
    /// The meeting being recorded or finished.
    current: Option<Meeting>,
    /// Set while recording; setting it to false stops the recorder.
    running: Option<Arc<AtomicBool>>,
    summarizing: Option<u64>,
    model: Model,
    error: Option<String>,
}

pub struct Meetings {
    app: AppHandle,
    archive: Archive,
    models: PathBuf,
    state: Mutex<State>,
}

impl Meetings {
    pub fn new(app: AppHandle, folder: PathBuf, models: PathBuf) -> Self {
        let model = if notes::is_installed(&models) {
            Model::Ready
        } else {
            Model::Missing
        };
        Self {
            app,
            archive: Archive::new(folder),
            models,
            state: Mutex::new(State {
                current: None,
                running: None,
                summarizing: None,
                model,
                error: None,
            }),
        }
    }

    pub fn overview(&self) -> Overview {
        let state = self.state.lock().unwrap();
        let current = state.current.as_ref().map(|m| m.id);
        Overview {
            recording: current.filter(|_| state.running.is_some()),
            finishing: current.filter(|_| state.running.is_none()),
            summarizing: state.summarizing,
            model: state.model,
            error: state.error.clone(),
            meetings: self.archive.list(),
        }
    }

    pub fn get(&self, id: u64) -> Result<Meeting> {
        let state = self.state.lock().unwrap();
        match &state.current {
            Some(meeting) if meeting.id == id => Ok(meeting.clone()),
            _ => self.archive.load(id),
        }
    }

    /// Changes the state, then tells the window.
    fn update<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        let result = change(&mut self.state.lock().unwrap());
        let _ = self.app.emit("meetings", self.overview());
        result
    }

    fn fail(&self, error: anyhow::Error) {
        self.update(|s| s.error = Some(format!("{error:#}")));
    }

    /// Changes one meeting, whether it is in progress or saved.
    fn edit(&self, id: u64, change: impl FnOnce(&mut Meeting)) -> Result<()> {
        self.update(|s| match &mut s.current {
            Some(meeting) if meeting.id == id => {
                change(meeting);
                self.archive.save(meeting)
            }
            _ => {
                let mut meeting = self.archive.load(id)?;
                change(&mut meeting);
                self.archive.save(&meeting)
            }
        })
    }

    pub fn rename(&self, id: u64, title: String) -> Result<()> {
        self.edit(id, |m| m.title = title.trim().to_owned())
    }

    pub fn delete(&self, id: u64) -> Result<()> {
        self.update(|s| {
            if s.current.as_ref().is_some_and(|m| m.id == id) || s.summarizing == Some(id) {
                bail!("This meeting is still being worked on");
            }
            self.archive.delete(id)
        })
    }

    pub fn start(&self) -> Result<()> {
        if !matches!(
            self.app.state::<Status>().snapshot().phase,
            Phase::Ready | Phase::Recording { .. } | Phase::Transcribing
        ) {
            bail!("The speech model isn't ready yet");
        }
        let id = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
        let running = Arc::new(AtomicBool::new(true));
        self.update(|s| {
            if s.current.is_some() {
                bail!("The last meeting is still being finished");
            }
            let meeting = Meeting::new(id);
            self.archive.save(&meeting)?;
            s.current = Some(meeting);
            s.running = Some(running.clone());
            s.error = None;
            Ok(())
        })?;
        let app = self.app.clone();
        thread::spawn(move || {
            let meetings = app.state::<Meetings>();
            if let Err(error) = record(&app, &running) {
                meetings.fail(error);
            }
            meetings.update(|s| s.running = None);
            // Goes through the same queue as the audio, so it arrives after the last words.
            app.state::<Dictation>().finish_meeting();
        });
        Ok(())
    }

    pub fn stop(&self) {
        if let Some(running) = &self.state.lock().unwrap().running {
            running.store(false, Ordering::Relaxed);
        }
    }

    /// Called by the transcriber for each piece of speech.
    pub fn add_line(&self, line: Line) {
        let saved = {
            let mut state = self.state.lock().unwrap();
            let Some(meeting) = &mut state.current else {
                return;
            };
            meeting.add(line);
            let _ = self.app.emit("meeting", &*meeting);
            self.archive.save(meeting)
        };
        if let Err(error) = saved {
            self.fail(error);
        }
    }

    pub fn transcription_failed(&self, error: anyhow::Error) {
        self.fail(error);
    }

    /// Called by the transcriber once the last words are in.
    pub fn finished(&self) {
        let Some((id, empty)) = self.update(|s| {
            let meeting = s.current.take()?;
            if meeting.lines.is_empty() {
                let _ = self.archive.delete(meeting.id);
                s.error
                    .get_or_insert("Nobody spoke, so nothing was saved".into());
            }
            Some((meeting.id, meeting.lines.is_empty()))
        }) else {
            return;
        };
        if !empty && self.state.lock().unwrap().model == Model::Ready {
            self.summarize(id);
        }
    }

    /// Writes the summary in the background. One at a time, as each needs a few GB of memory.
    pub fn summarize(&self, id: u64) {
        let ready = self.update(|s| {
            let ready = s.summarizing.is_none() && s.model == Model::Ready;
            if ready {
                s.summarizing = Some(id);
                s.error = None;
            }
            ready
        });
        if !ready {
            return;
        }
        let app = self.app.clone();
        thread::spawn(move || {
            let meetings = app.state::<Meetings>();
            let result = meetings.get(id).and_then(|meeting| {
                let (title, notes) =
                    notes::summarize(&meetings.models, &meeting, stop_with_this_app)?;
                meetings.edit(id, |m| {
                    if m.title.is_empty() {
                        m.title = title;
                    }
                    m.notes = Some(notes);
                })
            });
            meetings.update(|s| {
                s.summarizing = None;
                if let Err(error) = result {
                    s.error = Some(format!("{error:#}"));
                }
            });
        });
    }

    /// Downloads the summary model in the background.
    pub fn install_model(&self) {
        let start = self.update(|s| {
            let start = s.model == Model::Missing;
            if start {
                s.model = Model::Downloading { percent: 0 };
                s.error = None;
            }
            start
        });
        if !start {
            return;
        }
        let app = self.app.clone();
        thread::spawn(move || {
            let meetings = app.state::<Meetings>();
            let result = notes::install(&meetings.models, |percent| {
                meetings.update(|s| s.model = Model::Downloading { percent });
            });
            meetings.update(|s| match result {
                Ok(()) => s.model = Model::Ready,
                Err(error) => {
                    s.model = Model::Missing;
                    s.error = Some(format!("{error:#}"));
                }
            });
        });
    }
}

/// One side of the meeting.
struct Side {
    input: Input,
    speaker: Speaker,
    segmenter: Segmenter,
    timeline: Timeline,
    /// Missing while its device is unplugged.
    source: Option<Recording>,
}

impl Side {
    /// Passes on new audio, plus silence for any time that had none.
    fn step(&mut self, began: Instant) -> Result<Vec<Speech>> {
        let (new, rate) = match &self.source {
            Some(recording) => (recording.take(), recording.sample_rate),
            None => (vec![], 16_000),
        };
        let mut samples = vec![0.0; self.timeline.advance(began.elapsed(), new.len(), rate)];
        samples.extend(new);
        self.segmenter.push(&samples, rate)
    }
}

fn record(app: &AppHandle, running: &AtomicBool) -> Result<()> {
    let meetings = app.state::<Meetings>();
    let _awake = KeepAwake::new();
    let began = Instant::now();
    let side = |input, speaker| -> Result<Side> {
        Ok(Side {
            input,
            speaker,
            segmenter: Segmenter::new(&meetings.models)?,
            timeline: Timeline::default(),
            source: None,
        })
    };
    let mut sides = [
        side(Input::Microphone, Speaker::You)?,
        side(Input::Speakers, Speaker::Others)?,
    ];
    sides[0].source = Some(Recording::start(Input::Microphone)?);
    match Recording::start(Input::Speakers) {
        Ok(recording) => sides[1].source = Some(recording),
        Err(error) => meetings.fail(error.context("Only your own voice is being recorded")),
    }

    let mut checked = Instant::now();
    while running.load(Ordering::Relaxed) {
        thread::sleep(STEP);
        let check = checked.elapsed() > DEVICE_CHECK;
        if check {
            checked = Instant::now();
        }
        for side in &mut sides {
            let speech = side.step(began)?;
            send(app, side.speaker, speech);
            if check && side.source.as_ref().is_none_or(|r| r.is_stale(side.input)) {
                // If this fails, the next check tries again.
                side.source = None;
                side.source = Recording::start(side.input).ok();
            }
        }
        if let Some(microphone) = &sides[0].source {
            let _ = app.emit("meeting-level", microphone.level());
        }
    }
    for side in &mut sides {
        let mut speech = side.step(began)?;
        speech.extend(side.segmenter.finish());
        send(app, side.speaker, speech);
    }
    Ok(())
}

fn send(app: &AppHandle, speaker: Speaker, speech: Vec<Speech>) {
    for piece in speech {
        app.state::<Dictation>().transcribe_piece(Piece {
            speaker,
            start_ms: piece.start_ms,
            end_ms: piece.end_ms(),
            clip: piece.clip,
        });
    }
}

/// Stops the PC from going to sleep during a meeting. The screen may still turn off.
struct KeepAwake;

impl KeepAwake {
    fn new() -> Self {
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
        Self
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    }
}

/// Makes Windows end `process` when this app ends, even if it crashes.
fn stop_with_this_app(process: &Child) {
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        );
        // The handle is left open on purpose: Windows closes it when this app ends.
        AssignProcessToJobObject(job, process.as_raw_handle());
    }
}
