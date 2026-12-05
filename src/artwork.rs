//! Album artwork: decoding a cover and deriving the card's colours from it
//! (Phase 3, direction C "Sleeve").
//!
//! Runs on the media thread, never the UI thread: decoding a large JPEG takes
//! tens of milliseconds. What comes out is plain data (`SharedPixelBuffer` is
//! `Send`); the UI thread turns it into a `slint::Image`.

use image::imageops::FilterType;
use image::{GenericImageView, RgbaImage};
use slint::{Rgba8Pixel, SharedPixelBuffer};

/// Largest side kept. The card shows the cover at 22-56 px and the artwork
/// mode at ~170 px, so this leaves headroom for HiDPI without holding a
/// full-size image in memory.
const MAX_SIDE: u32 = 256;
/// Side of the copy the colours are read from: plenty for a palette, cheap.
const SAMPLE_SIDE: u32 = 48;
/// Lyra's own ice blue, for covers with no colour to take.
pub const DEFAULT_ACCENT: [u8; 3] = [0x8a, 0xb4, 0xff];
/// Lyra's own card colour.
pub const DEFAULT_CARD: [u8; 3] = [0x11, 0x12, 0x16];

/// A decoded cover and the colours taken from it.
#[derive(Clone)]
pub struct Artwork {
    pub pixels: SharedPixelBuffer<Rgba8Pixel>,
    pub palette: Palette,
}

impl std::fmt::Debug for Artwork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Artwork")
            .field("width", &self.pixels.width())
            .field("height", &self.pixels.height())
            .field("palette", &self.palette)
            .finish()
    }
}

/// Same image and colours. Compares the pixel buffer by identity, not by
/// content: `PlaybackState` is compared every frame, and a cover only ever
/// changes by being replaced.
impl PartialEq for Artwork {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.pixels.as_bytes().as_ptr(), other.pixels.as_bytes().as_ptr()) && self.palette == other.palette
    }
}

/// The two colours the card takes from a cover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    /// The card's background: a dark shade, so white lyrics stay readable.
    pub card: [u8; 3],
    /// Progress bar, playing dot, buttons: a bright tint of the same hue.
    pub accent: [u8; 3],
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            card: DEFAULT_CARD,
            accent: DEFAULT_ACCENT,
        }
    }
}

/// Decodes encoded image bytes (JPEG or PNG) into a cover with its palette.
pub fn decode(bytes: &[u8]) -> anyhow::Result<Artwork> {
    let image = image::load_from_memory(bytes)?;
    let (width, height) = image.dimensions();
    let image = if width > MAX_SIDE || height > MAX_SIDE {
        image.thumbnail(MAX_SIDE, MAX_SIDE)
    } else {
        image
    };
    let rgba = image.to_rgba8();
    let palette = palette_of(&rgba);
    let pixels = SharedPixelBuffer::clone_from_slice(rgba.as_raw(), rgba.width(), rgba.height());
    Ok(Artwork { pixels, palette })
}

/// The card and accent colours for a cover.
///
/// Pixels are grouped by hue (12 buckets of 30°), each weighted by its
/// saturation; the heaviest bucket's average colour sets the hue. Near-grey,
/// near-black and near-white pixels don't vote, so a dark cover with a
/// splash of colour takes the splash. A cover with no colour at all keeps
/// Lyra's own palette.
pub fn palette_of(image: &RgbaImage) -> Palette {
    let sample = image::imageops::resize(image, SAMPLE_SIDE, SAMPLE_SIDE, FilterType::Triangle);
    let mut buckets = [(0.0f64, [0.0f64; 3]); 12];
    let mut counted = 0usize;
    for pixel in sample.pixels() {
        let [r, g, b, a] = pixel.0;
        if a < 128 {
            continue;
        }
        counted += 1;
        let (h, s, l) = rgb_to_hsl([r, g, b]);
        if s < 0.25 || !(0.12..=0.9).contains(&l) {
            continue;
        }
        let bucket = &mut buckets[((h / 30.0) as usize).min(11)];
        bucket.0 += s;
        for (sum, c) in bucket.1.iter_mut().zip([r, g, b]) {
            *sum += s * f64::from(c);
        }
    }
    let (weight, sums) = buckets
        .iter()
        .copied()
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap_or_default();
    // Fewer than ~1% of pixels' worth of colour: treat the cover as grey.
    if counted == 0 || weight < counted as f64 * 0.01 {
        return Palette::default();
    }
    let mean = sums.map(|sum| (sum / weight).round().clamp(0.0, 255.0) as u8);
    let (h, s, _) = rgb_to_hsl(mean);
    Palette {
        card: hsl_to_rgb(h, (s * 0.55).min(0.45), 0.16),
        accent: hsl_to_rgb(h, s.clamp(0.45, 0.85), 0.74),
    }
}

/// The Light theme's card.
pub const LIGHT_CARD: [u8; 3] = [0xf4, 0xf5, 0xf8];

/// `accent` darkened to read on the Light theme's pale card (at least
/// 4.5:1), keeping its hue.
pub fn darkened_for_light(accent: [u8; 3]) -> [u8; 3] {
    let (h, s, l) = rgb_to_hsl(accent);
    let mut l = l.min(0.45);
    let mut rgb = hsl_to_rgb(h, s.min(0.85), l);
    while contrast(rgb, LIGHT_CARD) < 4.5 && l > 0.05 {
        l -= 0.03;
        rgb = hsl_to_rgb(h, s.min(0.85), l);
    }
    rgb
}

/// WCAG contrast ratio between two colours, 1.0–21.0.
pub fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn luminance(rgb: [u8; 3]) -> f64 {
    let channel = |c: u8| {
        let c = f64::from(c) / 255.0;
        if c <= 0.039_28 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(rgb[0]) + 0.7152 * channel(rgb[1]) + 0.0722 * channel(rgb[2])
}

/// Hue in degrees (0–360), saturation and lightness in 0–1.
fn rgb_to_hsl(rgb: [u8; 3]) -> (f64, f64, f64) {
    let [r, g, b] = rgb.map(|c| f64::from(c) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, s.min(1.0), l)
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r, g, b].map(|v| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: [u8; 3] = [255, 255, 255];

    fn solid(rgb: [u8; 3]) -> RgbaImage {
        RgbaImage::from_pixel(64, 64, image::Rgba([rgb[0], rgb[1], rgb[2], 255]))
    }

    #[test]
    fn hsl_round_trips() {
        for rgb in [[63, 143, 138], [201, 104, 63], [59, 63, 143], [240, 217, 138]] {
            let (h, s, l) = rgb_to_hsl(rgb);
            let back = hsl_to_rgb(h, s, l);
            for (a, b) in rgb.iter().zip(back) {
                assert!(a.abs_diff(b) <= 1, "{rgb:?} -> {back:?}");
            }
        }
    }

    #[test]
    fn a_coloured_cover_gives_a_readable_tint_of_its_hue() {
        // The teal "Coastline" cover from the design board.
        let palette = palette_of(&solid([63, 143, 138]));
        let (card_hue, _, _) = rgb_to_hsl(palette.card);
        assert!((card_hue - 176.0).abs() < 8.0, "hue {card_hue}");
        assert!(contrast(WHITE, palette.card) >= 7.0);
        assert!(contrast(palette.accent, palette.card) >= 4.5);
    }

    #[test]
    fn every_hue_stays_readable() {
        for hue in (0..360).step_by(15) {
            let palette = palette_of(&solid(hsl_to_rgb(f64::from(hue), 0.7, 0.5)));
            assert!(contrast(WHITE, palette.card) >= 7.0, "hue {hue}: {palette:?}");
            assert!(contrast(palette.accent, palette.card) >= 4.5, "hue {hue}: {palette:?}");
        }
    }

    #[test]
    fn light_accents_read_on_the_pale_card() {
        for hue in (0..360).step_by(20) {
            let accent = hsl_to_rgb(f64::from(hue), 0.7, 0.74);
            let dark = darkened_for_light(accent);
            assert!(contrast(dark, LIGHT_CARD) >= 4.5, "hue {hue}: {dark:?}");
        }
        assert!(contrast(darkened_for_light(DEFAULT_ACCENT), LIGHT_CARD) >= 4.5);
    }

    #[test]
    fn a_grey_cover_keeps_lyras_colours() {
        assert_eq!(palette_of(&solid([120, 120, 120])), Palette::default());
        assert_eq!(palette_of(&solid([5, 5, 5])), Palette::default());
    }

    #[test]
    fn a_dark_cover_borrows_its_splash_of_colour() {
        let mut image = solid([8, 8, 10]);
        for y in 20..36 {
            for x in 20..36 {
                image.put_pixel(x, y, image::Rgba([230, 111, 168, 255]));
            }
        }
        let (hue, _, _) = rgb_to_hsl(palette_of(&image).accent);
        assert!((300.0..=345.0).contains(&hue), "hue {hue}");
    }

    #[test]
    fn decodes_and_shrinks_a_png() {
        let mut bytes = Vec::new();
        RgbaImage::from_pixel(600, 300, image::Rgba([201, 104, 63, 255]))
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        let artwork = decode(&bytes).unwrap();
        assert_eq!((artwork.pixels.width(), artwork.pixels.height()), (256, 128));
        assert_ne!(artwork.palette, Palette::default());
        assert!(decode(b"not an image").is_err());
    }
}
