//! Checks the model download and speech engine without the app:
//!   cargo run --release -p talkspool-core --example transcribe -- <models-dir> <file.wav>...
//!
//! Downloads the model into `models-dir` if it isn't there. Files that don't exist are looked up
//! among the samples that come with the model (en.wav, de.wav, es.wav, fr.wav).

use std::{path::Path, time::Instant};
use talkspool_core::{
    clip::Clip,
    engine::{Parakeet, SpeechEngine},
    model, text,
};

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let models = args
        .next()
        .expect("usage: transcribe <models-dir> <file.wav>...");
    let models = Path::new(&models);
    if !model::is_installed(models) {
        println!("downloading the model...");
        model::install(models, |_| ())?;
    }
    let model_dir = model::model_dir(models);
    let start = Instant::now();
    let engine = Parakeet::load(&model_dir)?;
    println!("model loaded in {:.1?}", start.elapsed());
    for arg in args {
        let sample = model_dir.join("test_wavs").join(&arg);
        let path = if Path::new(&arg).exists() {
            arg.clone()
        } else {
            sample.to_string_lossy().into_owned()
        };
        let wave = sherpa_onnx::Wave::read(&path).expect("could not read wav file");
        let clip = Clip {
            samples: wave.samples().to_vec(),
            sample_rate: wave.sample_rate() as u32,
        };
        let start = Instant::now();
        let text = text::polish(&engine.transcribe(&clip)?, &[], true).map(|p| p.text);
        println!(
            "{arg}: {:.1?} of audio in {:.2?}\n  {text:?}",
            clip.duration(),
            start.elapsed()
        );
    }
    Ok(())
}
