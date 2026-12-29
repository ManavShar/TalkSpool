use crate::clip::Clip;
use anyhow::{anyhow, Result};
use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig};
use std::path::Path;

/// Implement this to add another speech model (Whisper, a cloud API, ...).
pub trait SpeechEngine: Send {
    fn transcribe(&self, clip: &Clip) -> Result<String>;
}

/// NVIDIA Parakeet TDT 0.6B v3 (int8), on CPU through sherpa-onnx.
pub struct Parakeet(OfflineRecognizer);

impl Parakeet {
    pub fn load(model_dir: &Path) -> Result<Self> {
        let file = |name: &str| Some(model_dir.join(name).to_string_lossy().into_owned());
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.transducer = OfflineTransducerModelConfig {
            encoder: file("encoder.int8.onnx"),
            decoder: file("decoder.int8.onnx"),
            joiner: file("joiner.int8.onnx"),
        };
        config.model_config.tokens = file("tokens.txt");
        config.model_config.model_type = Some("nemo_transducer".into());
        // Laptop chips mix fast and slow cores, so using all of them mostly adds heat.
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        config.model_config.num_threads = (cores / 2).clamp(1, 6) as i32;

        OfflineRecognizer::create(&config)
            .map(Self)
            .ok_or_else(|| anyhow!("Could not load the speech model in {}", model_dir.display()))
    }
}

impl SpeechEngine for Parakeet {
    fn transcribe(&self, clip: &Clip) -> Result<String> {
        let stream = self.0.create_stream();
        stream.accept_waveform(clip.sample_rate as i32, &clip.samples);
        self.0.decode(&stream);
        let result = stream
            .get_result()
            .ok_or_else(|| anyhow!("The speech model returned nothing"))?;
        Ok(result.text)
    }
}
