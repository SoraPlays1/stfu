//! Decides when the Talker is Too Loud. Pure signal processing: no devices, no clock.
//!
//! Samples go through an [`Analyzer`], which produces a [`Frame`] every 10 ms.
//! A [`Detector`] turns frames into Too Loud, and a [`Calibration`] turns them into a Limit.

use std::collections::VecDeque;
use std::f32::consts::{FRAC_1_SQRT_2, TAU};

pub const FRAMES_PER_SECOND: usize = 100;

/// The quietest level reported, in dB relative to the loudest the microphone can record.
pub const SILENCE_DB: f32 = -100.0;

/// Voice that clips the microphone still measures a few dB below 0, so a Limit
/// above this could never be crossed.
pub const HIGHEST_LIMIT_DB: f32 = -9.0;
pub const LOWEST_LIMIT_DB: f32 = -60.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub level_db: f32,
    /// Whether the sound repeats at a pitch a person can make.
    pub voiced: bool,
}

/// Turns microphone samples into one [`Frame`] every 10 ms.
pub struct Analyzer {
    filters: [Biquad; 3],
    keep_every: usize,
    until_kept: usize,
    rate: f32,
    window: VecDeque<f32>,
    window_len: usize,
    hop: usize,
    until_frame: usize,
}

impl Analyzer {
    const WINDOW_SECONDS: f32 = 0.04;
    const LOWEST_PITCH_HZ: f32 = 70.0;
    /// Screams and high laughs reach about this far.
    const HIGHEST_PITCH_HZ: f32 = 1000.0;
    /// How closely the sound must repeat itself, from 0 (noise) to 1 (a pure tone).
    const VOICED_CLARITY: f32 = 0.6;
    /// Below this, mains hum could pass for a pitch.
    const QUIETEST_VOICE_DB: f32 = -65.0;

    pub fn new(sample_rate: u32) -> Self {
        let full_rate = sample_rate.max(1) as f32;
        // Voice pitch doesn't need the full rate, and the pitch search costs its square.
        let keep_every = ((full_rate / 12_000.0) as usize).max(1);
        let rate = full_rate / keep_every as f32;
        let top = 4000.0_f32.min(rate * 0.4);
        let window_len = (rate * Self::WINDOW_SECONDS) as usize;
        let hop = ((rate / FRAMES_PER_SECOND as f32).round() as usize).max(1);
        Self {
            // Keep only the band that carries voice: desk rumble is below it, hiss above.
            filters: [
                Biquad::high_pass(120.0, full_rate, FRAC_1_SQRT_2),
                // These two together make one steep fourth-order filter.
                Biquad::low_pass(top, full_rate, 0.541_196_1),
                Biquad::low_pass(top, full_rate, 1.306_563),
            ],
            keep_every,
            until_kept: keep_every,
            rate,
            window: VecDeque::from(vec![0.0; window_len]),
            window_len,
            hop,
            until_frame: hop,
        }
    }

    pub fn push(&mut self, sample: f32) -> Option<Frame> {
        // One bad sample from a driver would otherwise stay in the filters forever.
        let mut x = if sample.is_finite() { sample } else { 0.0 };
        for filter in &mut self.filters {
            x = filter.run(x);
        }

        self.until_kept -= 1;
        if self.until_kept > 0 {
            return None;
        }
        self.until_kept = self.keep_every;

        self.window.push_back(x);
        if self.window.len() > self.window_len {
            self.window.pop_front();
        }

        self.until_frame -= 1;
        if self.until_frame > 0 {
            return None;
        }
        self.until_frame = self.hop;
        Some(self.frame())
    }

    fn frame(&mut self) -> Frame {
        let rate = self.rate;
        let window: &[f32] = self.window.make_contiguous();
        let mean_square = window.iter().map(|x| x * x).sum::<f32>() / window.len() as f32;
        let level_db = (10.0 * mean_square.max(1e-12).log10()).max(SILENCE_DB);
        Frame {
            level_db,
            voiced: level_db > Self::QUIETEST_VOICE_DB
                && clarity(window, rate) >= Self::VOICED_CLARITY,
        }
    }
}

/// How strongly the window repeats at its best pitch, using the normalised
/// square difference from McLeod and Wyvill's "A Smarter Way to Find Pitch".
fn clarity(window: &[f32], rate: f32) -> f32 {
    let shortest = (rate / Analyzer::HIGHEST_PITCH_HZ) as usize;
    let longest = ((rate / Analyzer::LOWEST_PITCH_HZ) as usize).min(window.len() / 2);
    let mut best = 0.0_f32;
    // Any smooth sound matches itself when barely shifted. A real repeat only
    // counts after the match has gone negative and come back.
    let mut went_negative = false;
    for lag in 1..=longest {
        let (mut product, mut energy) = (0.0_f32, 0.0_f32);
        for (a, b) in window.iter().zip(&window[lag..]) {
            product += a * b;
            energy += a * a + b * b;
        }
        let similarity = if energy > 0.0 {
            2.0 * product / energy
        } else {
            0.0
        };
        went_negative |= similarity < 0.0;
        if went_negative && lag >= shortest {
            best = best.max(similarity);
        }
    }
    best
}

/// Decides whether the Talker is Too Loud, ignoring Bumps.
#[derive(Default)]
pub struct Detector {
    counted: VecDeque<bool>,
    levels: VecDeque<f32>,
    /// Frames left in which a crack in the Voice is forgiven.
    forgiving: usize,
}

impl Detector {
    /// Loud Voice has to add up to this much...
    const NEEDED: usize = FRAMES_PER_SECOND / 5;
    /// ...within this long, so the gaps in a laugh don't reset it.
    const WITHIN: usize = FRAMES_PER_SECOND * 6 / 10;
    /// A knock dies away at once while Voice holds. Frames that have already
    /// dropped this far from the recent peak are not counted.
    const HELD_WITHIN_DB: f32 = 6.0;
    const RECENT_PEAK: usize = 6;
    /// Shouting is raspy, so the pitch can vanish for a moment mid-word.
    const LONGEST_CRACK: usize = 8;

    /// Takes the next frame and returns whether the Talker is Too Loud right now.
    pub fn step(&mut self, frame: Frame, limit_db: f32) -> bool {
        push_capped(&mut self.levels, frame.level_db, Self::RECENT_PEAK);
        let peak = self.levels.iter().copied().fold(SILENCE_DB, f32::max);
        let held = frame.level_db >= peak - Self::HELD_WITHIN_DB;
        self.forgiving = if frame.voiced {
            Self::LONGEST_CRACK
        } else {
            self.forgiving.saturating_sub(1)
        };
        let counts = self.forgiving > 0 && held && frame.level_db > limit_db;
        push_capped(&mut self.counted, counts, Self::WITHIN);
        counts && self.counted.iter().filter(|&&c| c).count() >= Self::NEEDED
    }
}

fn push_capped<T>(queue: &mut VecDeque<T>, value: T, cap: usize) {
    if queue.len() == cap {
        queue.pop_front();
    }
    queue.push_back(value);
}

/// Listens to the Talker speaking normally to place the Limit.
#[derive(Default)]
pub struct Calibration {
    voice_db: Vec<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Calibrated {
    pub usual_db: f32,
    pub limit_db: f32,
    /// The microphone is turned up so high that normal Voice nearly overloads it.
    pub mic_too_hot: bool,
}

impl Calibration {
    /// How much Voice is needed, not counting pauses.
    pub const NEEDED_SECONDS: f32 = 4.0;
    /// People measure about 7 dB up when they raise their voice, 14 when loud and
    /// 24 when shouting, so this sits between raised and loud.
    const ABOVE_USUAL_DB: f32 = 10.0;
    /// Room above the loudest syllables of normal talking.
    const ABOVE_PEAKS_DB: f32 = 4.0;

    pub fn step(&mut self, frame: Frame) {
        if frame.voiced {
            self.voice_db.push(frame.level_db);
        }
    }

    /// From 0 to 1.
    pub fn progress(&self) -> f32 {
        let heard = self.voice_db.len() as f32 / FRAMES_PER_SECOND as f32;
        (heard / Self::NEEDED_SECONDS).min(1.0)
    }

    pub fn finish(&self) -> Option<Calibrated> {
        if self.progress() < 1.0 {
            return None;
        }
        let mut sorted = self.voice_db.clone();
        sorted.sort_by(f32::total_cmp);
        let at = |part: f32| sorted[((sorted.len() - 1) as f32 * part) as usize];
        // The quieter half is mostly the tails of words, not how loud someone sounds.
        let usual_db = at(0.6);
        let wanted = (usual_db + Self::ABOVE_USUAL_DB).max(at(0.95) + Self::ABOVE_PEAKS_DB);
        Some(Calibrated {
            usual_db,
            limit_db: wanted.clamp(LOWEST_LIMIT_DB, HIGHEST_LIMIT_DB),
            mic_too_hot: wanted > HIGHEST_LIMIT_DB,
        })
    }
}

/// A standard second-order filter (Robert Bristow-Johnson's cookbook formulas).
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Biquad {
    fn low_pass(hz: f32, rate: f32, q: f32) -> Self {
        let cos = (TAU * hz / rate).cos();
        Self::new(
            hz,
            rate,
            q,
            [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0],
        )
    }

    fn high_pass(hz: f32, rate: f32, q: f32) -> Self {
        let cos = (TAU * hz / rate).cos();
        Self::new(
            hz,
            rate,
            q,
            [(1.0 + cos) / 2.0, -1.0 - cos, (1.0 + cos) / 2.0],
        )
    }

    fn new(hz: f32, rate: f32, q: f32, b: [f32; 3]) -> Self {
        let (sin, cos) = (TAU * hz / rate).sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b: b.map(|b| b / a0),
            a: [-2.0 * cos / a0, (1.0 - alpha) / a0],
            z: [0.0; 2],
        }
    }

    fn run(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    const LIMIT: f32 = -20.0;

    /// Repeatable noise, so a failure can be reproduced.
    struct Noise(u32);
    impl Noise {
        fn next(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
        }
    }

    fn silence(seconds: f32, rate: u32) -> Vec<f32> {
        vec![0.0; (seconds * rate as f32) as usize]
    }

    /// Harmonics that fall off like a voice, with soft edges and a drifting pitch.
    fn voice(seconds: f32, pitch: f32, db: f32, rate: u32) -> Vec<f32> {
        let n = (seconds * rate as f32) as usize;
        let mut phase = 0.0_f32;
        let raw: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / rate as f32;
                phase += TAU * pitch * (1.0 + 0.02 * (TAU * 5.0 * t).sin()) / rate as f32;
                let edge = (t / 0.015).min((seconds - t) / 0.015).clamp(0.0, 1.0);
                let sum: f32 = (1..=12)
                    .filter(|h| pitch * (*h as f32) < 3500.0)
                    .map(|h| (phase * h as f32).sin() / h as f32)
                    .sum();
                sum * edge
            })
            .collect();
        at_level(raw, db)
    }

    fn at_level(raw: Vec<f32>, db: f32) -> Vec<f32> {
        let rms = (raw.iter().map(|x| x * x).sum::<f32>() / raw.len() as f32).sqrt();
        let gain = 10.0_f32.powf(db / 20.0) / rms;
        raw.into_iter().map(|x| x * gain).collect()
    }

    /// A knock on the desk: a click, then a low ring that dies away.
    fn knock(ring_hz: f32, peak: f32) -> Vec<f32> {
        let mut noise = Noise(7);
        (0..(0.15 * RATE as f32) as usize)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let ring = (TAU * ring_hz * t).sin() * (-t / 0.025).exp();
                let click = noise.next() * (-t / 0.003).exp();
                (peak * (ring + 0.5 * click)).clamp(-1.0, 1.0)
            })
            .collect()
    }

    fn key_click(noise: &mut Noise) -> Vec<f32> {
        (0..(0.03 * RATE as f32) as usize)
            .map(|i| noise.next() * (-(i as f32) / RATE as f32 / 0.006).exp() * 0.9)
            .collect()
    }

    /// Seconds into the sound at which Too Loud first happened.
    fn first_too_loud_at(sound: &[f32], rate: u32, limit: f32) -> Option<f32> {
        let mut analyzer = Analyzer::new(rate);
        let mut detector = Detector::default();
        sound.iter().enumerate().find_map(|(i, &s)| {
            let frame = analyzer.push(s)?;
            detector
                .step(frame, limit)
                .then_some(i as f32 / rate as f32)
        })
    }

    #[test]
    fn a_shout_is_too_loud_within_a_quarter_second() {
        for pitch in [90.0, 150.0, 250.0, 450.0, 800.0] {
            let at = first_too_loud_at(&voice(3.0, pitch, LIMIT + 10.0, RATE), RATE, LIMIT)
                .unwrap_or_else(|| panic!("a {pitch} Hz shout was missed"));
            assert!((0.1..0.26).contains(&at), "{pitch} Hz took {at} s");
        }
    }

    #[test]
    fn a_half_second_laugh_is_too_loud() {
        // "Ha ha ha": short bursts of Voice with breaths between them.
        for pitch in [160.0, 300.0, 500.0] {
            let mut laugh = Vec::new();
            for _ in 0..3 {
                laugh.extend(voice(0.10, pitch, LIMIT + 10.0, RATE));
                laugh.extend(silence(0.07, RATE));
            }
            assert!(
                first_too_loud_at(&laugh, RATE, LIMIT).is_some(),
                "a {pitch} Hz laugh was missed"
            );
        }
    }

    #[test]
    fn a_short_shout_that_cracks_is_too_loud() {
        // "No!" where the pitch is lost to rasp in the middle of the word.
        let mut noise = Noise(11);
        let rasp = (0..RATE / 16).map(|_| noise.next()).collect();
        let mut shout = voice(0.12, 110.0, LIMIT + 10.0, RATE);
        shout.extend(at_level(rasp, LIMIT + 12.0));
        shout.extend(voice(0.09, 100.0, LIMIT + 10.0, RATE));
        assert!(first_too_loud_at(&shout, RATE, LIMIT).is_some());
    }

    #[test]
    fn shouting_until_the_microphone_overloads_beats_the_highest_limit() {
        for pitch in [110.0, 200.0, 400.0] {
            let overloaded: Vec<f32> = voice(1.0, pitch, 3.0, RATE)
                .into_iter()
                .map(|s| s.clamp(-1.0, 1.0))
                .collect();
            assert!(
                first_too_loud_at(&overloaded, RATE, HIGHEST_LIMIT_DB).is_some(),
                "{pitch} Hz"
            );
        }
    }

    #[test]
    fn normal_talking_is_not_too_loud() {
        let talking = voice(5.0, 150.0, LIMIT - 5.0, RATE);
        assert_eq!(first_too_loud_at(&talking, RATE, LIMIT), None);
    }

    #[test]
    fn bumps_are_never_too_loud_however_hard() {
        for ring_hz in [60.0, 120.0, 200.0, 350.0] {
            for peak in [0.5, 1.0, 4.0] {
                let mut sound = silence(0.2, RATE);
                sound.extend(knock(ring_hz, peak));
                sound.extend(silence(0.5, RATE));
                assert_eq!(
                    first_too_loud_at(&sound, RATE, LIMIT),
                    None,
                    "{ring_hz} Hz knock at {peak}"
                );
            }
        }
    }

    #[test]
    fn knocking_three_times_is_not_too_loud() {
        for ring_hz in [120.0, 200.0, 350.0] {
            let mut sound = Vec::new();
            for _ in 0..3 {
                sound.extend(knock(ring_hz, 1.0));
                sound.extend(silence(0.05, RATE));
            }
            assert_eq!(first_too_loud_at(&sound, RATE, LIMIT), None, "{ring_hz} Hz");
        }
    }

    #[test]
    fn fast_typing_is_not_too_loud() {
        let mut noise = Noise(99);
        let mut sound = Vec::new();
        for _ in 0..60 {
            sound.extend(key_click(&mut noise));
            sound.extend(silence(0.05, RATE));
        }
        assert_eq!(first_too_loud_at(&sound, RATE, -40.0), None);
    }

    #[test]
    fn steady_noise_such_as_a_fan_is_not_too_loud() {
        let mut noise = Noise(3);
        let raw = (0..RATE * 5).map(|_| noise.next()).collect();
        assert_eq!(
            first_too_loud_at(&at_level(raw, LIMIT + 12.0), RATE, LIMIT),
            None
        );
    }

    #[test]
    fn every_common_microphone_rate_measures_the_same() {
        for rate in [
            8_000, 16_000, 22_050, 32_000, 44_100, 48_000, 96_000, 192_000,
        ] {
            let mut analyzer = Analyzer::new(rate);
            let frames: Vec<Frame> = voice(2.0, 200.0, -20.0, rate)
                .into_iter()
                .filter_map(|s| analyzer.push(s))
                .collect();
            assert!(
                (195..=205).contains(&frames.len()),
                "{rate}: {}",
                frames.len()
            );
            let middle = &frames[50..150];
            let mean = middle.iter().map(|f| f.level_db).sum::<f32>() / 100.0;
            assert!((-22.0..-19.0).contains(&mean), "{rate}: {mean} dB");
            assert!(middle.iter().all(|f| f.voiced), "{rate}: not voiced");
        }
    }

    #[test]
    fn a_broken_sample_does_not_stop_detection() {
        let mut sound = vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
        sound.extend(voice(1.0, 150.0, LIMIT + 10.0, RATE));
        assert!(first_too_loud_at(&sound, RATE, LIMIT).is_some());
    }

    fn calibrate(sound: &[f32]) -> Option<Calibrated> {
        let mut analyzer = Analyzer::new(RATE);
        let mut calibration = Calibration::default();
        for &s in sound {
            if let Some(frame) = analyzer.push(s) {
                calibration.step(frame);
            }
        }
        calibration.finish()
    }

    #[test]
    fn calibration_puts_the_limit_between_talking_and_shouting() {
        let limit = calibrate(&voice(6.0, 150.0, -35.0, RATE)).unwrap().limit_db;
        let talking = voice(3.0, 150.0, -35.0, RATE);
        let shouting = voice(3.0, 200.0, -35.0 + 15.0, RATE);
        assert_eq!(first_too_loud_at(&talking, RATE, limit), None);
        assert!(first_too_loud_at(&shouting, RATE, limit).is_some());
    }

    #[test]
    fn calibration_needs_to_hear_voice() {
        assert_eq!(calibrate(&silence(10.0, RATE)), None);
        let mut noise = Noise(5);
        let hiss = (0..RATE * 10).map(|_| noise.next()).collect();
        assert_eq!(calibrate(&at_level(hiss, -30.0)), None);
    }

    #[test]
    fn calibration_flags_a_microphone_turned_up_too_high() {
        let result = calibrate(&voice(6.0, 150.0, -10.0, RATE)).unwrap();
        assert!(result.mic_too_hot);
        assert_eq!(result.limit_db, HIGHEST_LIMIT_DB);
    }
}
