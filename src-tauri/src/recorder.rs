use anyhow::{bail, Context, Result};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    Device, DeviceId, ErrorKind, FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
    SupportedStreamConfig,
};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc, Mutex,
    },
    thread::sleep,
    time::Duration,
};
use talkspool_core::clip::{append_mono, meter, Clip};

/// Keeps recording briefly after release, because people let go while finishing the last word.
const TAIL: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    Microphone,
    /// Everything the PC is playing.
    Speakers,
}

/// A recording in progress. The device is only open while one of these exists.
pub struct Recording {
    stream: Stream,
    shared: Arc<Shared>,
    pub sample_rate: u32,
    device: Option<DeviceId>,
}

#[derive(Default)]
struct Shared {
    samples: Mutex<Vec<f32>>,
    /// Loudness of the latest audio, as the bits of an `f32`.
    rms: AtomicU32,
    /// The device was unplugged or stopped working.
    lost: AtomicBool,
}

impl Recording {
    pub fn start(input: Input) -> Result<Self> {
        let (device, config) = match input {
            Input::Microphone => {
                let device = default_device(input).context("No microphone found")?;
                let config = device.default_input_config().context(
                    "Could not open the microphone. Check Windows microphone privacy settings",
                )?;
                (device, config)
            }
            // Opening an output device for input makes Windows hand over what it plays.
            Input::Speakers => {
                let device = default_device(input).context("No speakers or headphones found")?;
                let config = device
                    .default_output_config()
                    .context("Could not listen to the PC's sound")?;
                (device, config)
            }
        };
        let shared = Arc::new(Shared::default());
        let stream = open(&device, &config, &shared)?;
        stream.play().context("Could not start recording")?;
        Ok(Self {
            stream,
            shared,
            sample_rate: config.sample_rate(),
            device: device.id().ok(),
        })
    }

    /// How loud it is right now, from 0 to 1.
    pub fn level(&self) -> f32 {
        meter(f32::from_bits(self.shared.rms.load(Ordering::Relaxed)))
    }

    /// Takes what has been recorded since the last call.
    pub fn take(&self) -> Vec<f32> {
        std::mem::take(&mut *self.shared.samples.lock().unwrap())
    }

    /// Whether the device is gone, or Windows has switched to another one.
    pub fn is_stale(&self, input: Input) -> bool {
        self.shared.lost.load(Ordering::Relaxed)
            || default_device(input).and_then(|d| d.id().ok()) != self.device
    }

    pub fn finish(self) -> Clip {
        sleep(TAIL);
        let samples = self.take();
        drop(self.stream);
        Clip {
            samples,
            sample_rate: self.sample_rate,
        }
    }
}

fn default_device(input: Input) -> Option<Device> {
    let host = cpal::default_host();
    match input {
        Input::Microphone => host.default_input_device(),
        Input::Speakers => host.default_output_device(),
    }
}

fn open(device: &Device, config: &SupportedStreamConfig, shared: &Arc<Shared>) -> Result<Stream> {
    let format = config.sample_format();
    let config: StreamConfig = config.config();
    match format {
        SampleFormat::F32 => open_as::<f32>(device, config, shared),
        SampleFormat::I16 => open_as::<i16>(device, config, shared),
        SampleFormat::I32 => open_as::<i32>(device, config, shared),
        SampleFormat::U8 => open_as::<u8>(device, config, shared),
        other => bail!("Unsupported audio format: {other}"),
    }
    .context("Could not start recording")
}

fn open_as<T>(
    device: &Device,
    config: StreamConfig,
    shared: &Arc<Shared>,
) -> Result<Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let (shared, errors) = (shared.clone(), shared.clone());
    let channels = config.channels as usize;
    device.build_input_stream(
        config,
        move |data: &[T], _: &_| {
            let data = data.iter().map(|&s| f32::from_sample_(s));
            let mut samples = shared.samples.lock().unwrap();
            let before = samples.len();
            append_mono(data, channels, &mut samples);
            let new = &samples[before..];
            let power = new.iter().map(|s| s * s).sum::<f32>() / new.len().max(1) as f32;
            shared.rms.store(power.sqrt().to_bits(), Ordering::Relaxed);
        },
        move |error| {
            // A brief glitch or a lower thread priority doesn't stop the recording.
            if !matches!(error.kind(), ErrorKind::Xrun | ErrorKind::RealtimeDenied) {
                errors.lost.store(true, Ordering::Relaxed);
            }
        },
        None,
    )
}
