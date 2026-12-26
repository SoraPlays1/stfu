//! The optional sound played once when a Warning appears.

use std::f32::consts::TAU;
use std::sync::OnceLock;

use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::core::PCWSTR;

pub fn play() {
    // Windows reads this while the sound plays, so it has to live forever.
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    let wav = WAV.get_or_init(wav);
    unsafe {
        // Without a sound device there's nothing to do, and the Warning still shows.
        let _ = PlaySoundW(
            PCWSTR(wav.as_ptr().cast()),
            None,
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

/// Two short falling notes as a complete 16-bit mono .wav file.
fn wav() -> Vec<u8> {
    const RATE: u32 = 44_100;
    const NOTES: [f32; 2] = [660.0, 440.0];
    const NOTE_SECONDS: f32 = 0.16;
    let samples = (NOTES.len() as f32 * NOTE_SECONDS * RATE as f32) as u32;
    let data: Vec<u8> = (0..samples)
        .flat_map(|i| {
            let t = i as f32 / RATE as f32;
            let note = ((t / NOTE_SECONDS) as usize).min(NOTES.len() - 1);
            let into = t - note as f32 * NOTE_SECONDS;
            let envelope = (into / 0.005).min(1.0) * ((NOTE_SECONDS - into) / 0.08).clamp(0.0, 1.0);
            let value = (TAU * NOTES[note] * into).sin() * envelope * 0.3;
            ((value * i16::MAX as f32) as i16).to_le_bytes()
        })
        .collect();

    let mut wav = Vec::with_capacity(44 + data.len());
    wav.extend(b"RIFF");
    wav.extend((36 + data.len() as u32).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes()); // Uncompressed.
    wav.extend(1u16.to_le_bytes()); // Mono.
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 2).to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend((data.len() as u32).to_le_bytes());
    wav.extend(data);
    wav
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_chime_is_a_valid_wav() {
        let wav = super::wav();
        let mut reader = hound::WavReader::new(&wav[..]).unwrap();
        assert_eq!(reader.spec().channels, 1);
        let samples: Vec<i16> = reader.samples().map(Result::unwrap).collect();
        assert_eq!(samples.len(), 14_112);
        assert!(samples.iter().any(|s| s.abs() > 5000));
    }
}
