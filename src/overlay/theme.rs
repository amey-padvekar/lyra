//! Album colours: turns a cover's palette into the `Theme` global's colours
//! and the cover into a `slint::Image`. Shared by the card and the
//! mini-player, which each hold their own copy of the global.

use slint::{Color, ComponentHandle, Image};

use super::Theme;
use crate::artwork::{Artwork, Palette};
use crate::settings::{AppearanceSettings, ColourMode};

/// The colours to show: the cover's in album-colours mode, Lyra's own
/// otherwise or when there is no cover; then a fixed highlight colour, if
/// one is chosen, over the accent.
pub fn palette_for(artwork: Option<&Artwork>, look: &AppearanceSettings) -> Palette {
    let mut palette = match (look.colours, artwork) {
        (ColourMode::AlbumColours, Some(artwork)) => artwork.palette,
        _ => Palette::default(),
    };
    if let Some(rgb) = look.highlight.rgb() {
        palette.accent = rgb;
    }
    palette
}

/// Writes `palette` into a window's `Theme` global, the card at `opacity`
/// percent; the hover state is a touch more opaque.
pub fn apply<C: ComponentHandle>(ui: &C, palette: Palette, opacity: u8)
where
    for<'a> Theme<'a>: slint::Global<'a, C>,
{
    let theme = ui.global::<Theme>();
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
