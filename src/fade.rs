//! When the Warning is visible, and how strongly.

use std::time::{Duration, Instant};

const FADE_IN: f32 = 0.10;
const FADE_OUT: f32 = 0.35;

pub struct Fade {
    until: Option<Instant>,
    stepped: Instant,
    opacity: f32,
}

impl Fade {
    pub fn new(now: Instant) -> Self {
        Self {
            until: None,
            stepped: now,
            opacity: 0.0,
        }
    }

    /// Keeps the Warning up for `linger` from now. Returns whether this is a new Warning.
    pub fn show(&mut self, now: Instant, linger: Duration) -> bool {
        if self.is_hidden() {
            self.stepped = now;
        }
        let new = self.until.is_none();
        self.until = Some(now + linger);
        new
    }

    /// Starts fading out at once.
    pub fn dismiss(&mut self) {
        self.until = None;
    }

    /// Moves time forward and returns the opacity, from 0 to 1.
    pub fn step(&mut self, now: Instant) -> f32 {
        let passed = now.saturating_duration_since(self.stepped).as_secs_f32();
        self.stepped = now;
        if self.until.is_some_and(|until| now >= until) {
            self.until = None;
        }
        self.opacity = if self.until.is_some() {
            (self.opacity + passed / FADE_IN).min(1.0)
        } else {
            (self.opacity - passed / FADE_OUT).max(0.0)
        };
        self.opacity
    }

    pub fn is_hidden(&self) -> bool {
        self.until.is_none() && self.opacity == 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINGER: Duration = Duration::from_millis(1500);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn stays_while_too_loud_then_lingers_then_fades() {
        let start = Instant::now();
        let mut fade = Fade::new(start);
        let mut t = 0;
        let mut step = |fade: &mut Fade| {
            t += 10;
            (t, fade.step(start + ms(t)))
        };
        // Two seconds of shouting.
        for i in 0..200 {
            assert_eq!(fade.show(start + ms(i * 10), LINGER), i == 0);
            let (t, opacity) = step(&mut fade);
            assert!(t < 110 || opacity == 1.0, "{opacity} at {t} ms");
        }
        // The last loud moment was at 1990 ms, so it holds until 3490 ms.
        loop {
            let (t, opacity) = step(&mut fade);
            if t < 3490 {
                assert_eq!(opacity, 1.0, "at {t} ms");
            } else if t >= 3850 {
                assert_eq!(opacity, 0.0, "at {t} ms");
                break;
            }
        }
        assert!(fade.is_hidden());
    }

    #[test]
    fn being_loud_again_while_fading_is_a_new_warning_without_a_jump() {
        let start = Instant::now();
        let mut fade = Fade::new(start);
        fade.show(start, ms(500));
        fade.step(start + ms(200));
        let fading = fade.step(start + ms(600));
        assert!((0.0..1.0).contains(&fading));
        assert!(fade.show(start + ms(600), LINGER));
        let next = fade.step(start + ms(610));
        assert!(next >= fading && next < 1.0, "{fading} then {next}");
    }

    #[test]
    fn a_long_quiet_time_does_not_skip_the_fade_in() {
        let start = Instant::now();
        let mut fade = Fade::new(start);
        let later = start + Duration::from_secs(3600);
        fade.show(later, LINGER);
        assert!(fade.step(later + ms(16)) < 0.5);
    }

    #[test]
    fn dismissing_hides_it_early() {
        let start = Instant::now();
        let mut fade = Fade::new(start);
        fade.show(start, Duration::from_secs(10));
        fade.step(start + ms(200));
        fade.dismiss();
        assert_eq!(fade.step(start + ms(600)), 0.0);
        assert!(fade.is_hidden());
    }
}
