//! Saves the Warning and icons as images, over a stand-in for a game.
//!
//! `cargo run --example preview -- out-folder`

use stfu::{icon, render};

fn save(path: String, width: u32, height: u32, rgb: impl Iterator<Item = [u8; 3]>) {
    // An uncompressed .bmp needs no image library.
    let mut file = b"BM".to_vec();
    file.extend((54 + width * height * 4).to_le_bytes());
    file.extend([0; 4]);
    for value in [54, 40, width, height.wrapping_neg()] {
        file.extend(value.to_le_bytes());
    }
    file.extend([1, 0, 32, 0]);
    file.extend([0; 24]);
    file.extend(rgb.flat_map(|[r, g, b]| [b, g, r, 255]));
    std::fs::write(path, file).unwrap();
}

fn main() {
    let folder = std::env::args().nth(1).expect("give a folder");
    let (width, height) = (1920, 1080);
    let started = std::time::Instant::now();
    let pixels = render::warning(width, height, 1.0, &render::load_font());
    println!("drawn in {:?}", started.elapsed());
    let over_game = pixels.iter().enumerate().map(|(i, p)| {
        let (x, y) = (i % width, i / width);
        let shade = if (x / 120 + y / 120) % 2 == 0 { 70 } else { 95 };
        let [a, r, g, b] = p.to_be_bytes();
        [(r, 60), (g, shade), (b, 80)]
            .map(|(over, under)| over.saturating_add((under as u32 * (255 - a as u32) / 255) as u8))
    });
    save(
        format!("{folder}/warning.bmp"),
        width as u32,
        height as u32,
        over_game,
    );

    let size = 128;
    let both = [icon::rgba(size, false), icon::rgba(size, true)].concat();
    let on_grey = both.chunks(4).map(|p| {
        [0, 1, 2].map(|c| ((p[c] as u32 * p[3] as u32 + 40 * (255 - p[3] as u32)) / 255) as u8)
    });
    save(format!("{folder}/icons.bmp"), size, size * 2, on_grey);
}
