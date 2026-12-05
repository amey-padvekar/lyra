//! Album colours: turns a cover's palette into the `Theme` global's colours
//! and the cover into a `slint::Image`. Shared by the card and the
//! mini-player, which each hold their own copy of the global.

use slint::{Color, ComponentHandle, Image};

use super::Theme;
use crate::artwork::{Artwork, Palette};
use crate::settings::ColourMode;

/// The colours to show: the cover's in album-colours mode, Lyra's own
/// otherwise or when there is no cover.
pub fn palette_for(artwork: Option<&Artwork>, mode: ColourMode) -> Palette {
    match (mode, artwork) {
        (ColourMode::AlbumColours, Some(artwork)) => artwork.palette,
        _ => Palette::default(),
    }
}

/// Writes `palette` into a window's `Theme` global. The card keeps its
/// slight transparency; the hover state is a touch more opaque, as before.
pub fn apply<C: ComponentHandle>(ui: &C, palette: Palette)
where
    for<'a> Theme<'a>: slint::Global<'a, C>,
{
    let theme = ui.global::<Theme>();
    let [r, g, b] = palette.card;
    theme.set_card(Color::from_argb_u8(0xf2, r, g, b));
    theme.set_card_active(Color::from_argb_u8(0xf5, r, g, b));
    let [r, g, b] = palette.accent;
    theme.set_accent(Color::from_rgb_u8(r, g, b));
    theme.set_accent_soft(Color::from_argb_u8(0x29, r, g, b));
}

/// The cover as a Slint image, or an empty one.
pub fn image_of(artwork: Option<&Artwork>) -> Image {
    artwork.map(|a| Image::from_rgba8(a.pixels.clone())).unwrap_or_default()
}
