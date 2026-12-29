use std::time::Duration;

/// Presses shorter than this are treated as accidental.
const MIN_LENGTH: Duration = Duration::from_millis(300);
/// Peak level (about -46 dBFS) below which a clip is treated as silence. Speech models tend to
/// invent words when given silence.
const SILENCE_PEAK: f32 = 0.005;

/// Mono audio, at whatever rate the microphone runs. The engine resamples.
pub struct Clip {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
}

impl Clip {
    pub fn duration(&self) -> Duration {
        Duration::from_secs_f64(self.samples.len() as f64 / self.sample_rate as f64)
    }

    pub fn is_worth_transcribing(&self) -> bool {
        self.duration() >= MIN_LENGTH && self.samples.iter().any(|s| s.abs() > SILENCE_PEAK)
    }
}

/// Averages interleaved channels and appends the result to `out`.
pub fn append_mono(interleaved: impl Iterator<Item = f32>, channels: usize, out: &mut Vec<f32>) {
    let (mut sum, mut n) = (0.0, 0);
    for s in interleaved {
        sum += s;
        n += 1;
        if n == channels {
            out.push(sum / channels as f32);
            (sum, n) = (0.0, 0);
        }
    }
}

/// Converts loudness (RMS, 0 to 1) to a meter position from 0 to 1, covering -55 to -10 dB.
pub fn meter(rms: f32) -> f32 {
    ((20.0 * rms.max(1e-6).log10() + 55.0) / 45.0).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmixes_stereo() {
        let mut out = vec![];
        append_mono([1.0, 0.0, -0.5, -0.5].into_iter(), 2, &mut out);
        assert_eq!(out, [0.5, -0.5]);
    }

    #[test]
    fn meter_covers_quiet_to_loud() {
        assert_eq!(meter(0.0), 0.0);
        assert_eq!(meter(1.0), 1.0);
        assert!((0.3..0.8).contains(&meter(0.03)));
    }

    #[test]
    fn rejects_taps_and_silence() {
        let clip = |level, n| Clip {
            samples: vec![level; n],
            sample_rate: 16_000,
        };
        assert!(clip(0.1, 16_000).is_worth_transcribing());
        assert!(!clip(0.1, 1_600).is_worth_transcribing());
        assert!(!clip(0.001, 16_000).is_worth_transcribing());
        assert!(!clip(0.0, 0).is_worth_transcribing());
    }
}
