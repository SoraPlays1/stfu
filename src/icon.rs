//! The app icon: sound bars on a disc. Drawn in code so the tray, the window and
//! the .exe (see build.rs) all share it. Uses only the standard library.

const BARS: [f32; 5] = [0.20, 0.42, 0.62, 0.42, 0.20];
const BAR_WIDTH: f32 = 0.085;
const BAR_SPACING: f32 = 0.145;

/// RGBA pixels, row by row from the top. Grey when paused.
pub fn rgba(size: u32, paused: bool) -> Vec<u8> {
    let disc = if paused {
        [110, 110, 118]
    } else {
        [214, 28, 40]
    };
    const SAMPLES: u32 = 4;
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (mut inside, mut white) = (0, 0);
            for i in 0..SAMPLES * SAMPLES {
                let at = |p: u32, s: u32| {
                    (p as f32 + (s as f32 + 0.5) / SAMPLES as f32) / size as f32 - 0.5
                };
                let (px, py) = (at(x, i % SAMPLES), at(y, i / SAMPLES));
                if px.hypot(py) <= 0.49 {
                    inside += 1;
                    white += u32::from(on_a_bar(px, py));
                }
            }
            let mix = |c: u8| match (255 * white + c as u32 * (inside - white)).checked_div(inside)
            {
                Some(c) => c as u8,
                None => 0,
            };
            let alpha = inside * 255 / (SAMPLES * SAMPLES);
            pixels.extend([mix(disc[0]), mix(disc[1]), mix(disc[2]), alpha as u8]);
        }
    }
    pixels
}

fn on_a_bar(x: f32, y: f32) -> bool {
    BARS.iter().enumerate().any(|(i, height)| {
        let center = (i as f32 - 2.0) * BAR_SPACING;
        (x - center).abs() <= BAR_WIDTH / 2.0 && y.abs() <= height / 2.0
    })
}
