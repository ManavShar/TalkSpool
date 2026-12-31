//! Ties it together: hotkey or button -> recorder thread -> transcriber thread -> paste.

use crate::{
    hotkey,
    hud::Hud,
    meetings::{Meetings, Piece},
    paste,
    recorder::{Input, Recording},
    status::{Phase, Status},
    store::Store,
    watch,
};
use anyhow::Result;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{channel, Receiver, RecvTimeoutError, Sender},
        Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use talkspool_core::{
    chord::ChordEvent,
    clip::Clip,
    engine::{Parakeet, SpeechEngine},
    learn::Edit,
    library::Entry,
    meeting::Line,
    model, text,
};
use tauri::{AppHandle, Emitter, Manager};

/// Recording stops by itself after this long, in case a key release is never seen.
const MAX_RECORDING: Duration = Duration::from_secs(120);
/// How often the waveform gets a new level while recording.
const LEVEL_INTERVAL: Duration = Duration::from_millis(40);

enum Command {
    Hotkey(ChordEvent),
    /// The record button in the window.
    Button,
    /// The floating bar.
    Bar,
    Cancel,
}

#[derive(Clone, Copy, PartialEq)]
enum Source {
    /// Paste into the focused app.
    Hotkey,
    /// Also paste, but it runs until the next click.
    Bar,
    /// The focused app is our own window, so only add to the history.
    Button,
}

enum Job {
    UseEngine(Box<dyn SpeechEngine>),
    Transcribe(Clip, Source),
    Meeting(Piece),
    MeetingEnded,
}

pub struct Dictation {
    jobs: Mutex<Sender<Job>>,
    commands: Mutex<Sender<Command>>,
    preparing: AtomicBool,
}

impl Dictation {
    pub fn transcribe_piece(&self, piece: Piece) {
        let _ = self.jobs.lock().unwrap().send(Job::Meeting(piece));
    }

    /// Reports back to `Meetings` once everything sent so far is transcribed.
    pub fn finish_meeting(&self) {
        let _ = self.jobs.lock().unwrap().send(Job::MeetingEnded);
    }

    fn send(&self, command: Command) {
        let _ = self.commands.lock().unwrap().send(command);
    }

    pub fn press_button(&self) {
        self.send(Command::Button);
    }

    pub fn press_bar(&self) {
        self.send(Command::Bar);
    }

    pub fn cancel(&self) {
        self.send(Command::Cancel);
    }
}

pub fn start(app: AppHandle) -> Dictation {
    let (jobs, job_queue) = channel();
    let (commands, command_queue) = channel();

    let recorder = Recorder {
        app: app.clone(),
        jobs: jobs.clone(),
        active: None,
    };
    thread::spawn(move || recorder.run(command_queue));
    let transcriber_app = app.clone();
    thread::spawn(move || transcribe_loop(&transcriber_app, job_queue));

    let hotkey_commands = commands.clone();
    if let Err(error) = hotkey::listen(move |event| {
        let _ = hotkey_commands.send(Command::Hotkey(event));
    }) {
        app.state::<Status>()
            .update(|s| s.error = Some(format!("{error:#}")));
    }
    Dictation {
        jobs: Mutex::new(jobs),
        commands: Mutex::new(commands),
        preparing: AtomicBool::new(false),
    }
}

/// Loads the speech model in the background, downloading it first if allowed.
pub fn prepare_engine(app: AppHandle, may_download: bool) {
    if app
        .state::<Dictation>()
        .preparing
        .swap(true, Ordering::SeqCst)
    {
        return;
    }
    thread::spawn(move || {
        let status = app.state::<Status>();
        let dictation = app.state::<Dictation>();
        match load_engine(&app, &status, may_download) {
            Ok(Some(engine)) => {
                let _ = dictation.jobs.lock().unwrap().send(Job::UseEngine(engine));
                status.set_phase(Phase::Ready);
            }
            Ok(None) => status.set_phase(Phase::NeedsModel),
            Err(error) => status.update(|s| {
                s.phase = Phase::Failed;
                s.error = Some(format!("{error:#}"));
            }),
        }
        dictation.preparing.store(false, Ordering::SeqCst);
    });
}

fn load_engine(
    app: &AppHandle,
    status: &Status,
    may_download: bool,
) -> Result<Option<Box<dyn SpeechEngine>>> {
    let models = app.path().app_local_data_dir()?.join("models");
    if !model::is_installed(&models) {
        if !may_download {
            return Ok(None);
        }
        status.update(|s| {
            s.phase = Phase::Downloading { percent: 0 };
            s.error = None;
        });
        model::install(&models, |percent| {
            status.set_phase(Phase::Downloading { percent })
        })?;
    }
    status.set_phase(Phase::Loading);
    Ok(Some(Box::new(Parakeet::load(&model::model_dir(&models))?)))
}

struct Active {
    recording: Recording,
    source: Source,
    since: Instant,
}

struct Recorder {
    app: AppHandle,
    jobs: Sender<Job>,
    active: Option<Active>,
}

impl Recorder {
    fn run(mut self, commands: Receiver<Command>) {
        loop {
            // Only wake up regularly while there is a waveform to draw.
            let command = if self.active.is_some() {
                commands.recv_timeout(LEVEL_INTERVAL)
            } else {
                commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            let source = self.active.as_ref().map(|a| a.source);
            match command {
                Ok(Command::Hotkey(ChordEvent::Start)) => {
                    paste::suppress_start_menu();
                    match source {
                        None => self.start(Source::Hotkey),
                        // The hotkey also ends a hands-free dictation.
                        Some(Source::Bar) => self.stop(),
                        Some(_) => {}
                    }
                }
                Ok(Command::Hotkey(ChordEvent::Stop)) if source == Some(Source::Hotkey) => {
                    self.stop()
                }
                Ok(Command::Hotkey(ChordEvent::Cancel)) if source == Some(Source::Hotkey) => {
                    self.cancel();
                }
                Ok(Command::Hotkey(_)) => {}
                Ok(Command::Cancel) => self.cancel(),
                Ok(Command::Button | Command::Bar) if source.is_some() => self.stop(),
                Ok(Command::Button) => self.start(Source::Button),
                Ok(Command::Bar) => self.start(Source::Bar),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if let Some(active) = &self.active {
                let _ = self.app.emit("level", active.recording.level());
                if active.since.elapsed() > MAX_RECORDING {
                    self.stop();
                }
            }
        }
    }

    fn start(&mut self, source: Source) {
        let status = self.app.state::<Status>();
        let not_ready = match status.snapshot().phase {
            Phase::Ready | Phase::Transcribing | Phase::Recording { .. } => None,
            Phase::Loading => Some("Still loading. Try again in a moment"),
            Phase::Downloading { .. } => Some("Still downloading the speech model"),
            Phase::NeedsModel | Phase::Failed => Some("Open TalkSpool to finish setup"),
        };
        if let Some(message) = not_ready {
            self.app.state::<Hud>().notify(message);
            return;
        }
        // Open the microphone before anything else, so the first word isn't lost.
        match Recording::start(Input::Microphone) {
            Ok(recording) => {
                self.active = Some(Active {
                    recording,
                    source,
                    since: Instant::now(),
                });
                status.update(|s| {
                    s.phase = Phase::Recording {
                        hands_free: source != Source::Hotkey,
                    };
                    s.error = None;
                });
            }
            Err(error) => {
                status.update(|s| s.error = Some(format!("{error:#}")));
                self.app
                    .state::<Hud>()
                    .notify("Couldn't open the microphone");
            }
        }
    }

    fn cancel(&mut self) {
        if self.active.take().is_some() {
            self.app.state::<Status>().set_phase(Phase::Ready);
        }
    }

    fn stop(&mut self) {
        let Some(active) = self.active.take() else {
            return;
        };
        let clip = active.recording.finish();
        // The transcriber sets the phase back to Ready, even for clips it skips.
        self.app.state::<Status>().set_phase(Phase::Transcribing);
        let _ = self.jobs.send(Job::Transcribe(clip, active.source));
    }
}

fn transcribe_loop(app: &AppHandle, jobs: Receiver<Job>) {
    let status = app.state::<Status>();
    let mut engine: Option<Box<dyn SpeechEngine>> = None;
    for job in jobs {
        let (clip, source) = match job {
            Job::UseEngine(new) => {
                engine = Some(new);
                continue;
            }
            Job::Transcribe(clip, source) => (clip, source),
            Job::Meeting(piece) => {
                if let Some(engine) = &engine {
                    transcribe_piece(app, engine.as_ref(), piece);
                }
                continue;
            }
            Job::MeetingEnded => {
                app.state::<Meetings>().finished();
                continue;
            }
        };
        let Some(engine) = &engine else { continue };
        let result = transcribe(app, engine.as_ref(), &clip, source);
        // A new recording may have started in the meantime; leave its phase alone.
        let mut finished = false;
        status.update(|s| {
            if let Err(error) = &result {
                s.error = Some(format!("{error:#}"));
            }
            if s.phase == Phase::Transcribing {
                s.phase = Phase::Ready;
                finished = true;
            }
        });
        if finished && result.is_err() {
            app.state::<Hud>()
                .notify("That didn't work. Open TalkSpool for details");
        }
    }
}

fn transcribe(
    app: &AppHandle,
    engine: &dyn SpeechEngine,
    clip: &Clip,
    source: Source,
) -> Result<()> {
    if !clip.is_worth_transcribing() {
        return Ok(());
    }
    let started = Instant::now();
    let raw = engine.transcribe(clip)?;
    let transcribe_ms = started.elapsed().as_millis() as u64;

    let store = app.state::<Store>();
    let polished = store.read(|l| text::polish(&raw, &l.dictionary, l.remove_fillers));
    let Some(polished) = polished else {
        return Ok(());
    };
    // Trailing space so that back-to-back dictations don't run together.
    let to_paste = format!("{} ", polished.text);

    // Kept before pasting, so the words aren't lost if that fails.
    let saved = store.update(|l| {
        l.add(Entry {
            id: 0,
            at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            text: polished.text,
            corrections: polished.corrections,
            audio_ms: clip.duration().as_millis() as u64,
            transcribe_ms,
        })
    });
    if source != Source::Button {
        paste::paste(&to_paste)?;
        if store.read(|l| l.learn_words) {
            let app = app.clone();
            watch::start(to_paste.clone(), move |edits| {
                learn(&app, &edits, &to_paste)
            });
        }
    }
    saved
}

/// Adds words the user corrected to the dictionary, and says so.
fn learn(app: &AppHandle, edits: &[Edit], text: &str) {
    let mut learned = Vec::new();
    let _ = app
        .state::<Store>()
        .update(|l| learned = l.learn(edits, text));
    if !learned.is_empty() {
        app.state::<Hud>()
            .notify(format!("Learned {}", learned.join(", ")));
    }
}

fn transcribe_piece(app: &AppHandle, engine: &dyn SpeechEngine, piece: Piece) {
    let meetings = app.state::<Meetings>();
    if !piece.clip.is_worth_transcribing() {
        return;
    }
    let raw = match engine.transcribe(&piece.clip) {
        Ok(raw) => raw,
        Err(error) => return meetings.transcription_failed(error),
    };
    let polished = app
        .state::<Store>()
        .read(|l| text::polish(&raw, &l.dictionary, l.remove_fillers));
    if let Some(polished) = polished {
        meetings.add_line(Line {
            speaker: piece.speaker,
            start_ms: piece.start_ms,
            end_ms: piece.end_ms,
            text: polished.text,
        });
    }
}
