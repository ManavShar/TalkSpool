use anyhow::{bail, Context, Result};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
};
use std::{
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc, Mutex,
    },
    thread::sleep,
    time::Duration,
};
use talkspool_core::clip::{append_mono, meter, Clip};

/// Keeps recording briefly after release, because people let go while finishing the last word.
const TAIL: Duration = Duration::from_millis(150);

/// A recording in progress. The microphone is only open while one of these exists.
pub struct Recording {
    stream: Stream,
    samples: Arc<Mutex<Vec<f32>>>,
    /// Loudness of the latest audio, as the bits of an `f32`.
    rms: Arc<AtomicU32>,
    sample_rate: u32,
}

impl Recording {
    pub fn start() -> Result<Self> {
        let device = cpal::default_host()
            .default_input_device()
            .context("No microphone found")?;
        let config = device
            .default_input_config()
            .context("Could not open the microphone. Check Windows microphone privacy settings")?;
        let format = config.sample_format();
        let config: StreamConfig = config.into();
        let samples = Arc::new(Mutex::new(Vec::new()));
        let rms = Arc::new(AtomicU32::new(0));
        let stream = match format {
            SampleFormat::F32 => open::<f32>(&device, &config, &samples, &rms),
            SampleFormat::I16 => open::<i16>(&device, &config, &samples, &rms),
            SampleFormat::I32 => open::<i32>(&device, &config, &samples, &rms),
            SampleFormat::U8 => open::<u8>(&device, &config, &samples, &rms),
            other => bail!("Unsupported microphone format: {other}"),
        }
        .context("Could not open the microphone")?;
        stream.play().context("Could not start the microphone")?;
        Ok(Self {
            stream,
            samples,
            rms,
            sample_rate: config.sample_rate,
        })
    }

    /// How loud the microphone is right now, from 0 to 1.
    pub fn level(&self) -> f32 {
        meter(f32::from_bits(self.rms.load(Ordering::Relaxed)))
    }

    pub fn finish(self) -> Clip {
        sleep(TAIL);
        drop(self.stream);
        let samples = std::mem::take(&mut *self.samples.lock().unwrap());
        Clip {
            samples,
            sample_rate: self.sample_rate,
        }
    }
}

fn open<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    samples: &Arc<Mutex<Vec<f32>>>,
    rms: &Arc<AtomicU32>,
) -> Result<Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let (samples, rms) = (samples.clone(), rms.clone());
    let channels = config.channels as usize;
    device.build_input_stream(
        *config,
        move |data: &[T], _: &_| {
            let data = data.iter().map(|&s| f32::from_sample_(s));
            let mut samples = samples.lock().unwrap();
            let before = samples.len();
            append_mono(data, channels, &mut samples);
            let new = &samples[before..];
            let power = new.iter().map(|s| s * s).sum::<f32>() / new.len().max(1) as f32;
            rms.store(power.sqrt().to_bits(), Ordering::Relaxed);
        },
        |error| eprintln!("microphone: {error}"),
        None,
    )
}
