//! The sounds the Talker has added. STFU keeps its own copies, so theirs can be moved or deleted.

use std::fs::{self, File};
use std::io::Cursor;
use std::path::{Path, PathBuf};

use hound::{SampleFormat, WavSpec, WavWriter};
use symphonia::core::errors::Error;
use symphonia::core::formats::{TrackType, probe::Hint};
use symphonia::core::io::MediaSourceStream;

/// What can be added.
pub const EXTENSIONS: [&str; 7] = ["mp3", "wav", "ogg", "flac", "m4a", "aac", "mp4"];
/// Anything longer is cut off here.
pub const LONGEST_SECONDS: usize = 10;
const CUT_OFF_FADE_SECONDS: f32 = 0.3;
const LONGEST_NAME: usize = 40;

pub const UNREADABLE: &str = "STFU can't read that file. Try an MP3 or WAV.";

/// A sound ready to play, as loud as it can be without distorting.
#[derive(Debug, PartialEq)]
pub struct Sound {
    pub channels: u16,
    pub rate: u32,
    pub samples: Vec<f32>,
}

impl Sound {
    /// A complete 16-bit .wav file. `amplitude` is from 0 to 1.
    pub fn wav(&self, amplitude: f32) -> Vec<u8> {
        let spec = WavSpec {
            channels: self.channels,
            sample_rate: self.rate,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let mut file = Cursor::new(Vec::new());
        // Writing to memory only fails past 4 GB, far beyond the longest sound.
        let mut writer = WavWriter::new(&mut file, spec).expect("a valid format");
        for sample in &self.samples {
            let value = sample * amplitude * f32::from(i16::MAX);
            writer.write_sample(value as i16).expect("room in memory");
        }
        writer.finalize().expect("room in memory");
        file.into_inner()
    }
}

/// Where the sounds are kept for this settings file.
pub fn folder(settings_file: &Path) -> PathBuf {
    settings_file.with_file_name("sounds")
}

/// The names of every sound added so far.
pub fn list(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            Some(name.strip_suffix(".wav")?.to_owned())
        })
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names
}

/// Copies a sound in and returns the name it was given.
pub fn add(folder: &Path, source: &Path) -> Result<String, String> {
    let wav = read(source)?.wav(1.0);
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let short: String = stem.chars().take(LONGEST_NAME).collect();
    let base = short.trim();

    let mut name = base.to_owned();
    let mut number = 1;
    loop {
        match fs::read(path(folder, &name)) {
            Ok(existing) if existing == wav => return Ok(name), // Added before.
            Ok(_) => {
                number += 1;
                name = format!("{base} {number}");
            }
            Err(_) => break,
        }
    }
    let file = path(folder, &name);
    fs::create_dir_all(folder)
        .and_then(|()| fs::write(&file, wav))
        .map_err(|e| {
            let _ = fs::remove_file(&file);
            format!("The sound couldn't be saved. {e}")
        })?;
    Ok(name)
}

/// Deletes STFU's copy of a sound.
pub fn remove(folder: &Path, name: &str) -> Result<(), String> {
    fs::remove_file(path(folder, name)).map_err(|e| format!("Couldn't remove it. {e}"))
}

pub fn load(folder: &Path, name: &str) -> Result<Sound, String> {
    read(&path(folder, name))
}

fn path(folder: &Path, name: &str) -> PathBuf {
    folder.join(format!("{name}.wav"))
}

/// Reads the start of a sound file of any supported kind.
fn read(file: &Path) -> Result<Sound, String> {
    let source = File::open(file).map_err(|e| format!("That file couldn't be opened. {e}"))?;
    let mut hint = Hint::new();
    if let Some(extension) = file.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let stream = MediaSourceStream::new(Box::new(source), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(&hint, stream, Default::default(), Default::default())
        .map_err(|_| UNREADABLE)?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or("That file has no sound in it.")?;
    let track_id = track.id;
    let mut decoder = track
        .codec_params
        .as_ref()
        .and_then(|codec| codec.audio())
        .and_then(|codec| {
            symphonia::default::get_codecs()
                .make_audio_decoder(codec, &Default::default())
                .ok()
        })
        .ok_or(UNREADABLE)?;

    let mut samples: Vec<f32> = Vec::new();
    let mut shape = None;
    let mut part = Vec::new();
    let mut cut_off = false;
    // A file that breaks off or goes bad partway still gives the sound up to there.
    while let Ok(Some(packet)) = format.next_packet() {
        if packet.track_id != track_id {
            continue;
        }
        let audio = match decoder.decode(&packet) {
            Ok(audio) => audio,
            Err(Error::DecodeError(_)) => continue,
            Err(_) => break,
        };
        let now = (audio.spec().rate(), audio.spec().channels().count());
        if now.0 == 0 || now.1 == 0 || *shape.get_or_insert(now) != now {
            break;
        }
        audio.copy_to_vec_interleaved(&mut part);
        samples.extend_from_slice(&part);
        let longest = now.0 as usize * now.1 * LONGEST_SECONDS;
        if samples.len() > longest {
            samples.truncate(longest);
            cut_off = true;
            break;
        }
    }
    let (rate, mut channels) = shape.ok_or(UNREADABLE)?;

    if channels > 2 {
        // Surround sound becomes mono, so nothing in it is lost.
        samples = samples
            .chunks_exact(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect();
        channels = 1;
    }
    if cut_off {
        let fade = (rate as f32 * CUT_OFF_FADE_SECONDS) as usize * channels;
        for (i, sample) in samples.iter_mut().rev().take(fade).enumerate() {
            *sample *= i as f32 / fade as f32;
        }
    }
    let peak = samples.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
    if !peak.is_finite() {
        return Err(UNREADABLE.into());
    }
    if peak < 0.0001 {
        return Err("That file is silent.".into());
    }
    for sample in &mut samples {
        *sample /= peak;
    }
    Ok(Sound {
        channels: channels as u16,
        rate,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty folder for one test, deleted afterwards.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let id = std::process::id();
            let folder = std::env::temp_dir().join(format!("stfu-sounds-{id}-{name}"));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        fn library(&self) -> PathBuf {
            self.0.join("sounds")
        }

        fn tone(&self, name: &str, seconds: f32, channels: u16, amplitude: f32) -> PathBuf {
            let rate = 8000;
            let samples = (0..(seconds * rate as f32) as usize)
                .flat_map(|i| {
                    let value = (i as f32 * 0.4).sin();
                    std::iter::repeat_n(value, channels.into())
                })
                .collect();
            let sound = Sound {
                channels,
                rate,
                samples,
            };
            let file = self.0.join(name);
            fs::write(&file, sound.wav(amplitude)).unwrap();
            file
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0, |peak, s| peak.max(s.abs()))
    }

    #[test]
    fn an_added_sound_outlives_the_original() {
        let temp = Temp::new("outlives");
        let original = temp.tone("Air horn.wav", 0.5, 2, 0.1);
        let name = add(&temp.library(), &original).unwrap();
        fs::remove_file(original).unwrap();

        assert_eq!(name, "Air horn");
        assert_eq!(list(&temp.library()), ["Air horn"]);
        let sound = load(&temp.library(), &name).unwrap();
        assert_eq!((sound.channels, sound.rate), (2, 8000));
        assert_eq!(sound.samples.len(), 8000);
        assert!(peak(&sound.samples) > 0.99, "quiet files are brought up");

        remove(&temp.library(), &name).unwrap();
        assert!(list(&temp.library()).is_empty());
        assert!(load(&temp.library(), &name).is_err());
    }

    #[test]
    fn long_sounds_are_cut_off_gently() {
        let temp = Temp::new("long");
        let name = add(&temp.library(), &temp.tone("song.wav", 14.0, 1, 0.8)).unwrap();
        let sound = load(&temp.library(), &name).unwrap();
        assert_eq!(sound.samples.len(), 8000 * LONGEST_SECONDS);
        let end = sound.samples.len();
        assert!(peak(&sound.samples[end - 40..]) < 0.05);
        assert!(peak(&sound.samples[end - 4000..end - 3000]) > 0.9);
    }

    #[test]
    fn surround_sound_becomes_mono() {
        let temp = Temp::new("surround");
        let name = add(&temp.library(), &temp.tone("film.wav", 0.5, 6, 0.8)).unwrap();
        let sound = load(&temp.library(), &name).unwrap();
        assert_eq!((sound.channels, sound.samples.len()), (1, 4000));
    }

    #[test]
    fn different_sounds_with_the_same_name_are_both_kept() {
        let temp = Temp::new("names");
        let first = add(&temp.library(), &temp.tone("a.wav", 0.5, 1, 0.8)).unwrap();
        let again = add(&temp.library(), &temp.tone("a.wav", 0.5, 1, 0.8)).unwrap();
        let other = add(&temp.library(), &temp.tone("a.wav", 0.7, 1, 0.8)).unwrap();
        assert_eq!([&*first, &*again, &*other], ["a", "a", "a 2"]);
        assert_eq!(list(&temp.library()), ["a", "a 2"]);
    }

    #[test]
    fn files_without_a_usable_sound_are_refused() {
        let temp = Temp::new("refused");
        let text = temp.0.join("notes.mp3");
        fs::write(&text, "not a sound at all, just words. ".repeat(500)).unwrap();
        assert_eq!(add(&temp.library(), &text).unwrap_err(), UNREADABLE);
        let empty = temp.0.join("empty.wav");
        fs::write(&empty, "").unwrap();
        assert_eq!(add(&temp.library(), &empty).unwrap_err(), UNREADABLE);
        let silent = temp.tone("silent.wav", 0.5, 1, 0.0);
        assert!(
            add(&temp.library(), &silent)
                .unwrap_err()
                .contains("silent")
        );
        assert!(add(&temp.library(), &temp.0.join("missing.wav")).is_err());
        assert!(list(&temp.library()).is_empty());
    }
}
