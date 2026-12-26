//! The optional sound played once when a Warning appears.

use std::f32::consts::TAU;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FLAGS, SND_MEMORY, SND_NODEFAULT};
use windows::core::PCWSTR;

use crate::settings::Settings;
use crate::sounds::{self, Sound};

/// Plays the Chime the Talker chose, or the built-in one if theirs is gone.
pub fn play(settings: &Settings, sounds_folder: &Path) {
    let sound = settings
        .chime_sound
        .as_ref()
        .and_then(|name| sounds::load(sounds_folder, name).ok())
        .unwrap_or_else(built_in);
    // Squaring makes the middle of the slider sound like the middle.
    start(sound.wav(settings.chime_volume.powi(2)));
}

fn start(wav: Vec<u8>) {
    // Windows reads this while the sound plays, so it's kept until the next one.
    static PLAYING: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    let mut playing = PLAYING.lock().unwrap_or_else(PoisonError::into_inner);
    unsafe {
        // Stops the last sound, so its memory can go.
        let _ = PlaySoundW(PCWSTR::null(), None, SND_FLAGS(0));
        *playing = wav;
        // Without a sound device there's nothing to do, and the Warning still shows.
        let _ = PlaySoundW(
            PCWSTR(playing.as_ptr().cast()),
            None,
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

/// Two short falling notes.
fn built_in() -> Sound {
    const RATE: u32 = 44_100;
    const NOTES: [f32; 2] = [660.0, 440.0];
    const NOTE_SECONDS: f32 = 0.16;
    let count = (NOTES.len() as f32 * NOTE_SECONDS * RATE as f32) as u32;
    let samples = (0..count)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let note = ((t / NOTE_SECONDS) as usize).min(NOTES.len() - 1);
            let into = t - note as f32 * NOTE_SECONDS;
            let envelope = (into / 0.005).min(1.0) * ((NOTE_SECONDS - into) / 0.08).clamp(0.0, 1.0);
            (TAU * NOTES[note] * into).sin() * envelope
        })
        .collect();
    Sound {
        channels: 1,
        rate: RATE,
        samples,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_chime_is_a_valid_wav_at_the_chosen_loudness() {
        let wav = built_in().wav(0.5);
        let mut reader = hound::WavReader::new(&wav[..]).unwrap();
        assert_eq!(reader.spec().channels, 1);
        let samples: Vec<i16> = reader.samples().map(Result::unwrap).collect();
        assert_eq!(samples.len(), 14_112);
        let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap();
        assert!((15_900..=16_400).contains(&peak), "{peak}");
    }
}
