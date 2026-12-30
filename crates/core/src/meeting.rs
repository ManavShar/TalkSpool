//! Turns the two sides of a meeting (microphone and system sound) into one transcript.

use crate::{clip::Clip, text::letters};
use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use sherpa_onnx::{LinearResampler, SileroVadModelConfig, VadModelConfig, VoiceActivityDetector};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

const RATE: i32 = 16_000;
/// Long speeches are cut into pieces of at most this many seconds.
const MAX_SPEECH: f32 = 20.0;
/// Audio kept from before and after each piece, in samples.
const LEAD_IN: usize = RATE as usize * 4 / 10;
const LEAD_OUT: usize = RATE as usize / 10;
/// Longer than any piece plus its lead-in.
const RECENT: usize = RATE as usize * (MAX_SPEECH as usize + 10);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speaker {
    /// The microphone.
    You,
    /// Whatever the PC was playing.
    Others,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub speaker: Speaker,
    /// Milliseconds since the meeting began.
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notes {
    pub summary: String,
    pub key_points: Vec<String>,
    pub decisions: Vec<String>,
    pub action_items: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meeting {
    /// When it began, in milliseconds since 1970. Also names its file.
    pub id: u64,
    /// Empty until the user or the summary gives it one.
    pub title: String,
    pub duration_ms: u64,
    /// In the order they were spoken.
    pub lines: Vec<Line>,
    pub notes: Option<Notes>,
}

impl Meeting {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            title: String::new(),
            duration_ms: 0,
            lines: vec![],
            notes: None,
        }
    }

    /// Adds a line in its place. Without headphones the microphone also hears the other side, so
    /// lines of yours that repeat theirs are left out.
    pub fn add(&mut self, line: Line) {
        self.duration_ms = self.duration_ms.max(line.end_ms);
        match line.speaker {
            Speaker::You if is_echo(&line, &self.lines) => return,
            Speaker::You => {}
            Speaker::Others => {
                let mut lines = std::mem::take(&mut self.lines);
                lines.push(line.clone());
                let echoes: Vec<bool> = lines
                    .iter()
                    .map(|l| l.speaker == Speaker::You && overlap(l, &line) && is_echo(l, &lines))
                    .collect();
                lines.pop();
                let mut echoes = echoes.into_iter();
                lines.retain(|_| !echoes.next().unwrap_or(false));
                self.lines = lines;
            }
        }
        let at = self.lines.partition_point(|l| l.start_ms <= line.start_ms);
        self.lines.insert(at, line);
    }
}

fn overlap(a: &Line, b: &Line) -> bool {
    const SLACK: u64 = 1500;
    a.start_ms < b.end_ms + SLACK && b.start_ms < a.end_ms + SLACK
}

fn is_echo(yours: &Line, lines: &[Line]) -> bool {
    let theirs: Vec<String> = lines
        .iter()
        .filter(|l| l.speaker == Speaker::Others && overlap(l, yours))
        .flat_map(|l| l.text.split_whitespace().map(letters))
        .collect();
    let words: Vec<String> = yours.text.split_whitespace().map(letters).collect();
    let repeated = words.iter().filter(|w| theirs.contains(w)).count();
    // Short replies such as "Yes, sure" can match by chance.
    words.len() >= 3 && repeated * 10 >= words.len() * 7
}

/// Keeps an audio stream in step with the clock. Windows delivers no system sound at all while
/// nothing is playing, so the silence has to be put back.
#[derive(Default)]
pub struct Timeline {
    /// How much audio, in seconds, has gone by.
    seconds: f64,
}

impl Timeline {
    /// Call when `new` samples have arrived by `now`, measured from the start of the meeting.
    /// Returns how many samples of silence belong before them.
    pub fn advance(&mut self, now: Duration, new: usize, rate: u32) -> usize {
        const TOLERANCE: f64 = 0.3;
        let new = new as f64 / rate as f64;
        let missing = now.as_secs_f64() - self.seconds - new;
        let silence = if missing > TOLERANCE { missing } else { 0.0 };
        self.seconds += silence + new;
        (silence * rate as f64).round() as usize
    }
}

/// Cuts one side of the meeting into pieces of speech.
pub struct Segmenter {
    vad: VoiceActivityDetector,
    resampler: Option<(u32, LinearResampler)>,
    /// The latest audio, so that pieces can include what came just before them.
    recent: Vec<f32>,
    /// Position of `recent` in the stream, in samples.
    recent_start: usize,
    /// Where the previous piece ended.
    last_end: usize,
}

/// Speech, and when it began.
pub struct Speech {
    pub start_ms: u64,
    pub clip: Clip,
}

impl Speech {
    pub fn end_ms(&self) -> u64 {
        self.start_ms + self.clip.duration().as_millis() as u64
    }
}

impl Segmenter {
    /// Keeps its small voice detection model in `folder`.
    pub fn new(folder: &Path) -> Result<Self> {
        let model = folder.join("silero_vad.onnx");
        fs::create_dir_all(folder)?;
        let bytes = include_bytes!("../data/silero_vad.int8.onnx");
        if fs::metadata(&model).map_or(0, |m| m.len()) != bytes.len() as u64 {
            fs::write(&model, bytes).context("Could not save the voice detection model")?;
        }
        let config = VadModelConfig {
            silero_vad: SileroVadModelConfig {
                model: Some(model.to_string_lossy().into_owned()),
                threshold: 0.5,
                min_silence_duration: 0.6,
                min_speech_duration: 0.25,
                window_size: 512,
                max_speech_duration: MAX_SPEECH,
            },
            sample_rate: RATE,
            num_threads: 1,
            ..Default::default()
        };
        let vad = VoiceActivityDetector::create(&config, MAX_SPEECH * 2.0)
            .ok_or_else(|| anyhow!("Could not start voice detection"))?;
        Ok(Self {
            vad,
            resampler: None,
            recent: vec![],
            recent_start: 0,
            last_end: 0,
        })
    }

    /// Takes the next piece of audio and returns any speech that has ended.
    pub fn push(&mut self, samples: &[f32], rate: u32) -> Result<Vec<Speech>> {
        if self.resampler.as_ref().map(|r| r.0) != Some(rate) {
            let new = LinearResampler::create(rate as i32, RATE)
                .ok_or_else(|| anyhow!("Unsupported sample rate: {rate}"))?;
            self.resampler = Some((rate, new));
        }
        let mut found = Vec::new();
        // In small steps, because the detector only holds a limited amount at once.
        for chunk in samples.chunks(rate as usize) {
            let (_, resampler) = self.resampler.as_ref().expect("just set");
            let chunk = resampler.resample(chunk, false);
            self.vad.accept_waveform(&chunk);
            self.recent.extend(chunk);
            self.collect(&mut found);
            let excess = self.recent.len().saturating_sub(RECENT);
            self.recent.drain(..excess);
            self.recent_start += excess;
        }
        Ok(found)
    }

    /// Returns the speech still in progress when the meeting ends.
    pub fn finish(&mut self) -> Vec<Speech> {
        self.vad.flush();
        let mut found = Vec::new();
        self.collect(&mut found);
        found
    }

    fn collect(&mut self, found: &mut Vec<Speech>) {
        while let Some(segment) = self.vad.front() {
            let start = segment.start().max(0) as usize;
            let end = start + segment.samples().len();
            drop(segment);
            self.vad.pop();
            // The detector reacts a moment late, which would cut off the first word.
            let from = start.saturating_sub(LEAD_IN).max(self.last_end);
            let to = (end + LEAD_OUT).min(self.recent_start + self.recent.len());
            let range = from.max(self.recent_start) - self.recent_start..to - self.recent_start;
            self.last_end = to;
            found.push(Speech {
                start_ms: from as u64 * 1000 / RATE as u64,
                clip: Clip {
                    samples: self.recent.get(range).unwrap_or_default().to_vec(),
                    sample_rate: RATE as u32,
                },
            });
        }
    }
}

/// Saved meetings, one file each.
pub struct Archive(PathBuf);

/// What the list of meetings shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Header {
    pub id: u64,
    pub title: String,
    pub duration_ms: u64,
    pub has_notes: bool,
}

impl Archive {
    pub fn new(folder: PathBuf) -> Self {
        Self(folder)
    }

    fn path(&self, id: u64) -> PathBuf {
        self.0.join(format!("{id}.json"))
    }

    /// Newest first. Skips files it can't read.
    pub fn list(&self) -> Vec<Header> {
        let mut headers: Vec<Header> = fs::read_dir(&self.0)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|file| file.path().file_stem()?.to_str()?.parse().ok())
            .filter_map(|id| self.load(id).ok())
            .map(|m| Header {
                id: m.id,
                title: m.title,
                duration_ms: m.duration_ms,
                has_notes: m.notes.is_some(),
            })
            .collect();
        headers.sort_by_key(|h| std::cmp::Reverse(h.id));
        headers
    }

    pub fn load(&self, id: u64) -> Result<Meeting> {
        let json = fs::read(self.path(id)).context("Could not open this meeting")?;
        serde_json::from_slice(&json).context("This meeting's file is damaged")
    }

    pub fn save(&self, meeting: &Meeting) -> Result<()> {
        let path = self.path(meeting.id);
        let partial = path.with_extension("partial");
        fs::create_dir_all(&self.0)
            .and_then(|()| fs::write(&partial, serde_json::to_vec(meeting)?))
            .and_then(|()| fs::rename(&partial, &path))
            .context("Could not save the meeting")
    }

    pub fn delete(&self, id: u64) -> Result<()> {
        fs::remove_file(self.path(id)).context("Could not delete this meeting")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Speaker::*;

    fn line(speaker: Speaker, start_ms: u64, text: &str) -> Line {
        Line {
            speaker,
            start_ms,
            end_ms: start_ms + 3000,
            text: text.into(),
        }
    }

    fn texts(meeting: &Meeting) -> Vec<&str> {
        meeting.lines.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn orders_lines_and_drops_echo_whichever_side_comes_first() {
        let mut m = Meeting::new(1);
        m.add(line(Others, 5000, "Shall we ship it on Friday?"));
        m.add(line(You, 5200, "shall we ship it on friday"));
        m.add(line(You, 0, "Hello everyone, good morning."));
        m.add(line(You, 20_000, "The budget is approved now."));
        m.add(line(Others, 19_900, "The budget is approved now"));
        assert_eq!(
            texts(&m),
            [
                "Hello everyone, good morning.",
                "Shall we ship it on Friday?",
                "The budget is approved now"
            ]
        );
        assert_eq!(m.duration_ms, 23_000);
    }

    #[test]
    fn keeps_real_replies() {
        let mut m = Meeting::new(1);
        m.add(line(Others, 0, "Can you ship it on Friday?"));
        m.add(line(You, 1000, "Yes, Friday."));
        m.add(line(You, 60_000, "Can you ship it on Friday?"));
        assert_eq!(m.lines.len(), 3);
    }

    #[test]
    fn timeline_fills_gaps_but_not_jitter() {
        let secs = Duration::from_secs_f64;
        let mut t = Timeline::default();
        // The device took a second to open.
        assert_eq!(t.advance(secs(1.1), 100, 1000), 1000);
        assert_eq!(t.advance(secs(1.3), 100, 1000), 0);
        // Nothing played until 10 s in, by when another device had taken over.
        assert_eq!(t.advance(secs(10.0), 200, 2000), 17_400);
        assert_eq!(t.advance(secs(10.1), 200, 2000), 0);
    }

    #[test]
    fn archive_round_trip() {
        let dir = std::env::temp_dir().join(format!("talkspool-meetings-{}", std::process::id()));
        let archive = Archive::new(dir.clone());
        assert!(archive.list().is_empty());
        let mut m = Meeting::new(7);
        m.add(line(You, 0, "Hello"));
        archive.save(&m).unwrap();
        archive.save(&Meeting::new(9)).unwrap();
        fs::write(dir.join("8.json"), "{").unwrap();
        assert_eq!(archive.load(7).unwrap(), m);
        let ids: Vec<u64> = archive.list().iter().map(|h| h.id).collect();
        assert_eq!(ids, [9, 7]);
        archive.delete(7).unwrap();
        assert!(archive.load(7).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
