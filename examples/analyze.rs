//! Runs detection over recordings, for checking and tuning it without a microphone.
//!
//! `cargo run --example analyze -- normal-talking.wav [other.wav ...]`
//!
//! Calibrates on the first file, then reports how much louder each file has to
//! be played before it counts as Too Loud.

use stfu::detector::{Analyzer, Calibration, Detector, Frame};

fn frames(path: &str, gain_db: f32) -> Vec<Frame> {
    let mut wav = hound::WavReader::open(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let spec = wav.spec();
    assert_eq!(
        spec.bits_per_sample, 16,
        "{path}: only 16-bit files are supported"
    );
    let gain = 10.0_f32.powf(gain_db / 20.0) / 32768.0;
    let samples: Vec<f32> = wav
        .samples::<i16>()
        .map(|s| s.unwrap() as f32 * gain)
        .collect();
    let mut analyzer = Analyzer::new(spec.sample_rate);
    samples
        .chunks(spec.channels as usize)
        .filter_map(|c| analyzer.push((c.iter().sum::<f32>() / c.len() as f32).clamp(-1.0, 1.0)))
        .collect()
}

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    // Real microphones record talking far quieter than these files usually are.
    const QUIETER_DB: f32 = -20.0;
    let mut calibration = Calibration::default();
    for frame in frames(files.first().expect("give at least one .wav"), QUIETER_DB) {
        calibration.step(frame);
    }
    let result = calibration
        .finish()
        .expect("not enough voice in the first file");
    println!(
        "usual {:.1} dB, limit {:.1} dB",
        result.usual_db, result.limit_db
    );

    for file in &files {
        print!("{file}:");
        for louder in [0.0, 5.0, 10.0, 15.0, 20.0] {
            let frames = frames(file, QUIETER_DB + louder);
            let voiced = frames.iter().filter(|f| f.voiced).count() * 100 / frames.len().max(1);
            let mut detector = Detector::default();
            let loud = frames
                .iter()
                .position(|&f| detector.step(f, result.limit_db));
            match loud {
                Some(i) => print!("  +{louder} dB at {:.2}s", i as f32 / 100.0),
                None => print!("  +{louder} dB no"),
            }
            if louder == 0.0 {
                print!(" ({voiced}% voiced)");
            }
        }
        println!();
    }
}
