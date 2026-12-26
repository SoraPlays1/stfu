//! Draws the Warning as pixels. Knows nothing about windows or monitors.

use ab_glyph::{Font, FontArc, PxScale, ScaleFont, point};

const TEXT: &str = "You're too loud";

// Sizes at 100% display scaling.
const GLOW_DEPTH: f32 = 110.0;
const BANNER_TOP: f32 = 56.0;
const BANNER_HEIGHT: f32 = 68.0;
const BANNER_PADDING: f32 = 34.0;
const TEXT_SIZE: f32 = 42.0;

const GLOW: [f32; 3] = [255.0, 36.0, 36.0];
const GLOW_STRENGTH: f32 = 0.8;
const BANNER: [f32; 3] = [186.0, 14.0, 26.0];
const BANNER_STRENGTH: f32 = 0.95;

/// Pixels as 0xAARRGGBB with colour already multiplied by alpha, row by row from the top.
pub fn warning(width: usize, height: usize, scale: f32, font: &FontArc) -> Vec<u32> {
    let mut image = Image {
        width,
        height,
        pixels: vec![0; width * height],
    };
    image.glow(GLOW_DEPTH * scale);
    image.banner(scale, font);
    image.pixels
}

/// The bold font Windows uses, or the one built into the settings window if it's missing.
pub fn load_font() -> FontArc {
    let windows = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    ["segoeuib.ttf", "arialbd.ttf"]
        .iter()
        .filter_map(|file| std::fs::read(format!(r"{windows}\Fonts\{file}")).ok())
        .find_map(|data| FontArc::try_from_vec(data).ok())
        .unwrap_or_else(|| {
            FontArc::try_from_slice(epaint_default_fonts::UBUNTU_LIGHT)
                .expect("the built-in font is valid")
        })
}

struct Image {
    width: usize,
    height: usize,
    pixels: Vec<u32>,
}

impl Image {
    fn glow(&mut self, depth: f32) {
        let strength = |distance: usize| {
            let near = (1.0 - (distance as f32 + 0.5) / depth).max(0.0);
            near * near
        };
        let columns: Vec<f32> = (0..self.width)
            .map(|x| strength(x.min(self.width - 1 - x)))
            .collect();
        for y in 0..self.height {
            let row = strength(y.min(self.height - 1 - y));
            for (x, column) in columns.iter().enumerate() {
                // Blends the two edges smoothly where they meet in a corner.
                let alpha = 1.0 - (1.0 - row) * (1.0 - column);
                if alpha > 0.0 {
                    self.pixels[y * self.width + x] = premultiplied(GLOW, alpha * GLOW_STRENGTH);
                }
            }
        }
    }

    fn banner(&mut self, scale: f32, font: &FontArc) {
        let font = font.as_scaled(PxScale::from(TEXT_SIZE * scale));
        let mut text_width = 0.0;
        let mut glyphs = Vec::new();
        let mut previous = None;
        for c in TEXT.chars() {
            let id = font.glyph_id(c);
            if let Some(previous) = previous {
                text_width += font.kern(previous, id);
            }
            glyphs.push((id, text_width));
            text_width += font.h_advance(id);
            previous = Some(id);
        }

        let box_width = text_width + 2.0 * BANNER_PADDING * scale;
        let box_height = BANNER_HEIGHT * scale;
        let left = (self.width as f32 - box_width) / 2.0;
        let top = BANNER_TOP * scale;
        self.pill(left, top, box_width, box_height);

        let baseline = top + (box_height + font.ascent() + font.descent()) / 2.0;
        for (id, x) in glyphs {
            let at = point(left + BANNER_PADDING * scale + x, baseline);
            let Some(outline) = font.outline_glyph(id.with_scale_and_position(font.scale(), at))
            else {
                continue; // A space has no outline.
            };
            let bounds = outline.px_bounds();
            outline.draw(|x, y, coverage| {
                self.blend(
                    bounds.min.x as i32 + x as i32,
                    bounds.min.y as i32 + y as i32,
                    [255.0; 3],
                    coverage.min(1.0),
                );
            });
        }
    }

    /// A bar with fully rounded ends.
    fn pill(&mut self, left: f32, top: f32, width: f32, height: f32) {
        let radius = height / 2.0;
        let middle = top + radius;
        for y in top.floor() as i32..=(top + height).ceil() as i32 {
            for x in left.floor() as i32..=(left + width).ceil() as i32 {
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                let nearest = cx.clamp(left + radius, left + width - radius);
                let distance = (cx - nearest).hypot(cy - middle);
                let coverage = (radius - distance + 0.5).clamp(0.0, 1.0);
                self.blend(x, y, BANNER, coverage * BANNER_STRENGTH);
            }
        }
    }

    fn blend(&mut self, x: i32, y: i32, color: [f32; 3], alpha: f32) {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height || alpha <= 0.0 {
            return;
        }
        let pixel = &mut self.pixels[y as usize * self.width + x as usize];
        let below = pixel.to_be_bytes().map(|c| c as f32 * (1.0 - alpha));
        let above = premultiplied(color, alpha).to_be_bytes().map(f32::from);
        *pixel = u32::from_be_bytes(std::array::from_fn(|i| {
            (below[i] + above[i]).round().min(255.0) as u8
        }));
    }
}

fn premultiplied([r, g, b]: [f32; 3], alpha: f32) -> u32 {
    let channel = |c: f32| (c * alpha).round() as u8;
    u32::from_be_bytes([channel(255.0), channel(r), channel(g), channel(b)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(pixels: &[u32], width: usize, x: usize, y: usize) -> u32 {
        pixels[y * width + x] >> 24
    }

    #[test]
    fn glows_at_the_edges_and_leaves_the_game_visible() {
        let (w, h) = (1920, 1080);
        let pixels = warning(w, h, 1.0, &load_font());
        assert!(alpha(&pixels, w, 0, h / 2) > 150);
        assert!(alpha(&pixels, w, w - 1, h / 2) > 150);
        assert!(alpha(&pixels, w, w / 2, h - 1) > 150);
        assert_eq!(alpha(&pixels, w, w / 2, h / 2), 0);
        let clear = pixels.iter().filter(|&&p| p == 0).count();
        assert!(
            clear * 100 / pixels.len() > 65,
            "most of the screen stays clear"
        );
    }

    #[test]
    fn banner_is_centred_at_the_top_with_white_text() {
        for (w, h, scale) in [(1920, 1080, 1.0), (3840, 2160, 1.5), (1280, 720, 1.0)] {
            let pixels = warning(w, h, scale, &load_font());
            let y = ((BANNER_TOP + 8.0) * scale) as usize;
            let row: Vec<usize> = (w / 5..w * 4 / 5)
                .filter(|&x| alpha(&pixels, w, x, y) > 230)
                .collect();
            let (first, last) = (row[0], *row.last().unwrap());
            assert!((first + last).abs_diff(w) <= 2, "{first}..{last} of {w}");
            assert!(pixels.iter().any(|&p| p & 0xFF_FFFF == 0xFF_FFFF));
        }
    }

    #[test]
    fn colour_never_exceeds_alpha() {
        // Windows shows garbage for pixels that break this.
        for pixel in warning(1280, 720, 1.25, &load_font()) {
            let [a, r, g, b] = pixel.to_be_bytes();
            assert!(r <= a && g <= a && b <= a, "{pixel:08x}");
        }
    }

    #[test]
    fn tiny_screens_do_not_crash() {
        for (w, h) in [(1, 1), (100, 50), (200, 2000)] {
            assert_eq!(warning(w, h, 3.0, &load_font()).len(), w * h);
        }
    }
}
