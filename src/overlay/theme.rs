//! Album colours: turns a cover's palette into the `Theme` global's colours
//! and the cover into a `slint::Image`. Shared by the card and the
//! mini-player, which each hold their own copy of the global.

use slint::{Color, ComponentHandle, Image};

use super::Theme;
use crate::artwork::{Artwork, LIGHT_CARD, Palette, darkened_for_light};
use crate::settings::{AppearanceSettings, ColourMode};

/// The colours to show: the cover's in album-colours mode, Lyra's own
/// otherwise or when there is no cover; then a fixed highlight colour, if
/// one is chosen, over the accent.
pub fn palette_for(artwork: Option<&Artwork>, look: &AppearanceSettings) -> Palette {
    let mut palette = match (look.colours, artwork) {
        (ColourMode::AlbumColours, Some(artwork)) => artwork.palette,
        // Light keeps the cover's hue for the accent, on a pale card.
        (ColourMode::Light, Some(artwork)) => Palette {
            card: LIGHT_CARD,
            accent: artwork.palette.accent,
        },
        (ColourMode::Light, None) => Palette {
            card: LIGHT_CARD,
            ..Palette::default()
        },
        _ => Palette::default(),
    };
    if let Some(rgb) = look.highlight.rgb() {
        palette.accent = rgb;
    }
    if look.colours == ColourMode::Light {
        palette.accent = darkened_for_light(palette.accent);
    }
    palette
}

/// Text and chrome colours for a theme: `(ink, strong, muted, icon,
/// track, border, border-active, on-accent)`.
fn ink_colours(light: bool) -> [Color; 8] {
    if light {
        [
            Color::from_rgb_u8(0x14, 0x16, 0x1c),
            Color::from_rgb_u8(0x2a, 0x2c, 0x33),
            Color::from_rgb_u8(0x5a, 0x5d, 0x66),
            Color::from_rgb_u8(0x2a, 0x2c, 0x33),
            Color::from_argb_u8(0x24, 0x14, 0x16, 0x1c),
            Color::from_argb_u8(0x1a, 0x00, 0x00, 0x00),
            Color::from_argb_u8(0x2a, 0x00, 0x00, 0x00),
            Color::from_rgb_u8(0xff, 0xff, 0xff),
        ]
    } else {
        [
            Color::from_rgb_u8(0xff, 0xff, 0xff),
            Color::from_rgb_u8(0xdc, 0xdd, 0xe2),
            Color::from_rgb_u8(0x9c, 0x9d, 0xa6),
            Color::from_rgb_u8(0xe4, 0xe5, 0xea),
            Color::from_argb_u8(0x1f, 0xff, 0xff, 0xff),
            Color::from_argb_u8(0x14, 0xff, 0xff, 0xff),
            Color::from_argb_u8(0x24, 0xff, 0xff, 0xff),
            Color::from_rgb_u8(0x0d, 0x0f, 0x14),
        ]
    }
}

/// The karaoke markup's colours for a theme: (sung, not yet sung).
pub fn karaoke_colours(light: bool) -> (&'static str, &'static str) {
    if light { ("#14161c", "#14161c70") } else { ("#ffffff", "#ffffff70") }
}

/// Writes `palette` into a window's `Theme` global, the card at `opacity`
/// percent; the hover state is a touch more opaque.
pub fn apply<C: ComponentHandle>(ui: &C, palette: Palette, opacity: u8, light: bool)
where
    for<'a> Theme<'a>: slint::Global<'a, C>,
{
    let theme = ui.global::<Theme>();
    // A see-through pale card turns muddy over whatever is behind it (the
    // compositor makes partial alpha read much more transparent than its
    // number), so Light is always opaque.
    let opacity = if light { 100 } else { opacity };
    let [ink, strong, muted, icon, track, border, border_active, on_accent] = ink_colours(light);
    theme.set_ink(ink);
    theme.set_text_strong(strong);
    theme.set_text_muted(muted);
    theme.set_icon(icon);
    theme.set_track(track);
    theme.set_border(border);
    theme.set_border_active(border_active);
    theme.set_on_accent(on_accent);
    let alpha = |percent: u8| (f32::from(percent.clamp(50, 100)) * 2.55).round() as u8;
    let [r, g, b] = palette.card;
    theme.set_card(Color::from_argb_u8(alpha(opacity), r, g, b));
    theme.set_card_active(Color::from_argb_u8(alpha(opacity.saturating_add(2)), r, g, b));
    let [r, g, b] = palette.accent;
    theme.set_accent(Color::from_rgb_u8(r, g, b));
    theme.set_accent_soft(Color::from_argb_u8(0x29, r, g, b));
}

/// The cover as a Slint image, or an empty one.
pub fn image_of(artwork: Option<&Artwork>) -> Image {
    artwork.map(|a| Image::from_rgba8(a.pixels.clone())).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Highlight;

    #[test]
    fn a_fixed_highlight_overrides_only_the_accent() {
        let cover = Artwork {
            pixels: slint::SharedPixelBuffer::new(1, 1),
            palette: Palette { card: [1, 2, 3], accent: [4, 5, 6] },
        };
        let mut look = AppearanceSettings::default();
        assert_eq!(palette_for(Some(&cover), &look), cover.palette);
        look.highlight = Highlight::Amber;
        let palette = palette_for(Some(&cover), &look);
        assert_eq!(palette.card, [1, 2, 3]);
        assert_eq!(Some(palette.accent), Highlight::Amber.rgb());
        look.colours = ColourMode::LyraDark;
        assert_eq!(palette_for(Some(&cover), &look).card, Palette::default().card);
    }
}
