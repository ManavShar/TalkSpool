//! Runs a recorded meeting through the whole pipeline, without the app:
//!   cargo run --release -p talkspool-core --example meeting -- <models-dir> <you.wav> <others.wav>
//!
//! Prints the transcript, then the summary if its model is installed. Add `--install` at the end
//! to download that model first.

use std::{path::Path, time::Instant};
use talkspool_core::{
    engine::{Parakeet, SpeechEngine},
    meeting::{Line, Meeting, Segmenter, Speaker},
    model, notes, text,
};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [models, you, others, rest @ ..] = args.as_slice() else {
        anyhow::bail!("usage: meeting <models-dir> <you.wav> <others.wav> [--install]");
    };
    let models = Path::new(models);
    if !model::is_installed(models) {
        model::install(models, |_| ())?;
    }
    let engine = Parakeet::load(&model::model_dir(models))?;
    let mut meeting = Meeting::new(1);
    for (speaker, path) in [(Speaker::You, you), (Speaker::Others, others)] {
        let wave = sherpa_onnx::Wave::read(path).expect("could not read wav file");
        let mut segmenter = Segmenter::new(models)?;
        let rate = wave.sample_rate() as u32;
        let mut speech = Vec::new();
        for step in wave.samples().chunks(rate as usize / 5) {
            speech.extend(segmenter.push(step, rate)?);
        }
        speech.extend(segmenter.finish());
        for piece in speech {
            let raw = engine.transcribe(&piece.clip)?;
            if let Some(polished) = text::polish(&raw, &[], true) {
                meeting.add(Line {
                    speaker,
                    start_ms: piece.start_ms,
                    end_ms: piece.end_ms(),
                    text: polished.text,
                });
            }
        }
    }
    for line in &meeting.lines {
        println!("{:>6} ms {:?}: {}", line.start_ms, line.speaker, line.text);
    }

    if rest.iter().any(|a| a == "--install") {
        notes::install(models, |percent| {
            if percent % 10 == 0 {
                println!("summary model: {percent}%");
            }
        })?;
    }
    if notes::is_installed(models) {
        let start = Instant::now();
        let (title, notes) = notes::summarize(models, &meeting, |_| ())?;
        println!("summarised in {:.0?}\n{title}\n{notes:#?}", start.elapsed());
    }
    Ok(())
}
