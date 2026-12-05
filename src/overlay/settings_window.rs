//! The settings window: every setting in one place, applied as it changes.
//!
//! It holds no settings of its own. `sync` writes the app's current values
//! in (so the tray and this window always agree), and each change comes back
//! as a `SettingChange` for the frame loop to apply and save, exactly as the
//! tray's own requests are.

use std::time::Duration;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{HotkeyRow, SettingsWindow, screen, theme};
use crate::artwork::Artwork;
use crate::hotkey::{KeyPress, accelerator};
use crate::lyrics::fetcher::ProviderOrder;
use crate::playback::PlaybackState;
use crate::settings::{
    AppearanceSettings, BehaviourSettings, CARD_OPACITIES, ColourMode, DEFAULT_TOGGLE_HOTKEY, FontChoice, Highlight, HotkeySettings, KaraokeMode, LinesOnScreen, LyricAlign,
    LyricsSize, OverlayMode,
};

/// Matches `title` in `SettingsWindow` (main.slint).
const WINDOW_TITLE: &str = "Lyra settings";

/// One change made in the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingChange {
    /// A hotkey row (as `HotkeySettings::slot` numbers them) and its new
    /// accelerator; empty unbinds it.
    Hotkey(usize, String),
    Colours(ColourMode),
    Highlight(Highlight),
    LyricsSize(LyricsSize),
    Alignment(LyricAlign),
    CardOpacity(u8),
    Mode(OverlayMode),
    Lines(LinesOnScreen),
    Karaoke(KaraokeMode),
    Sources(ProviderOrder),
    Snap(bool),
    ClickThrough(bool),
    Font(FontChoice),
    Blur(bool),
    NotifyOnNewSong(bool),
    ShowOnNewSong(bool),
    RunOnStartup(bool),
}

/// The app's current settings, as the window shows them.
pub struct SettingsView<'a> {
    pub look: &'a AppearanceSettings,
    pub lines: LinesOnScreen,
    pub karaoke: KaraokeMode,
    pub sources: ProviderOrder,
    /// `None` where the platform has no run-on-startup setting.
    pub run_on_startup: Option<bool>,
    pub hotkeys: &'a HotkeySettings,
    /// Bindings that are set but couldn't be registered.
    pub failed_hotkeys: &'a [String],
    pub behaviour: &'a BehaviourSettings,
}

pub struct SettingsWindowHandle {
    window: SettingsWindow,
}

impl SettingsWindowHandle {
    pub fn new() -> Result<Self, slint::PlatformError> {
        let window = SettingsWindow::new()?;
        // Without this the backend opens the window at its minimum size.
        window.window().set_size(slint::LogicalSize::new(900.0, 600.0));
        Ok(Self { window })
    }

    /// Every change the user makes, already decoded. A recorded key press
    /// that can't be a shortcut is explained in the window instead.
    pub fn on_change(&self, handler: impl Fn(SettingChange) + 'static) {
        let handler = std::rc::Rc::new(handler);
        let on_pick = handler.clone();
        self.window.on_changed(move |key, value| {
            if let Some(change) = decode(&key, value) {
                on_pick(change);
            }
        });
        let weak = self.window.as_weak();
        let on_key = handler.clone();
        self.window.on_key_recorded(move |row, text, control, alt, shift, meta| {
            let press = KeyPress {
                text: text.to_string(),
                control,
                alt,
                shift,
                meta,
            };
            match (usize::try_from(row), accelerator(&press)) {
                (Ok(row), Ok(keys)) => on_key(SettingChange::Hotkey(row, keys)),
                (_, Err(why)) => {
                    if let Some(window) = weak.upgrade() {
                        window.set_hotkey_message(why.into());
                    }
                }
                _ => {}
            }
        });
        self.window.on_hotkey_cleared(move |row| {
            // The show/hide shortcut is the way back to a hidden card, so
            // "removing" it puts back the default instead.
            let keys = if row == 0 { DEFAULT_TOGGLE_HOTKEY.to_string() } else { String::new() };
            if let Ok(row) = usize::try_from(row) {
                handler(SettingChange::Hotkey(row, keys));
            }
        });
    }

    /// A line under the hotkeys, e.g. that a shortcut is taken.
    pub fn hotkey_message(&self, message: &str) {
        self.window.set_hotkey_message(message.into());
    }

    pub fn is_visible(&self) -> bool {
        self.window.window().is_visible()
    }

    /// Shows the window in front with the current settings.
    pub fn open(&self, view: &SettingsView) {
        self.sync(view);
        match self.window.show() {
            Ok(()) => slint::Timer::single_shot(Duration::from_millis(50), || screen::focus_window(WINDOW_TITLE)),
            Err(e) => crate::log!("could not open settings: {e}"),
        }
    }

    /// Writes the app's current settings into the window. Cheap enough to
    /// call every frame while it is open: unchanged values cause no redraw.
    pub fn sync(&self, view: &SettingsView) {
        let w = &self.window;
        let look = view.look;
        w.set_colours(index_of(&ColourMode::ALL, look.colours));
        w.set_highlight(index_of(&Highlight::ALL, look.highlight));
        w.set_lyrics_size(index_of(&LyricsSize::ALL, look.lyrics_size));
        w.set_alignment(index_of(&LyricAlign::ALL, look.alignment));
        w.set_card_opacity(nearest_opacity(look.card_opacity));
        w.set_mode(index_of(&OverlayMode::ALL, look.mode));
        w.set_lines(index_of(&LinesOnScreen::ALL, view.lines));
        w.set_karaoke(index_of(&KaraokeMode::ALL, view.karaoke));
        w.set_sources(index_of(&ProviderOrder::ALL, view.sources));
        w.set_snap(look.snap_to_edges);
        w.set_click_through(look.click_through);
        w.set_font(index_of(&FontChoice::ALL, look.font));
        w.set_has_blur(super::BLUR_SUPPORTED);
        w.set_blur(look.blur);
        w.set_notify_on_new_song(view.behaviour.notify_on_new_song);
        w.set_show_on_new_song(view.behaviour.show_on_new_song);
        w.set_has_startup(view.run_on_startup.is_some());
        w.set_startup(view.run_on_startup.unwrap_or(false));
        let rows: Vec<HotkeyRow> = hotkey_rows(view.hotkeys)
            .into_iter()
            .map(|(label, keys)| HotkeyRow {
                label: label.into(),
                keys: keys.trim().into(),
                problem: !keys.trim().is_empty() && view.failed_hotkeys.iter().any(|f| f.trim() == keys.trim()),
            })
            .collect();
        w.set_hotkeys(ModelRc::new(VecModel::from(rows)));
    }

    /// The preview card: the playing song's lines in the current colours.
    pub fn show_preview(&self, state: &PlaybackState, look: &AppearanceSettings) {
        let w = &self.window;
        if !state.title.is_empty() {
            w.set_preview_title(SharedString::from(state.title.as_str()));
            w.set_preview_artist(SharedString::from(state.artist.as_str()));
        }
        // Lines only while there's a synced one; between lines (or with
        // unsynced lyrics) the last ones stay.
        if !state.line.is_empty() && !state.line.contains('\n') {
            w.set_preview_previous(SharedString::from(state.previous_line.as_str()));
            w.set_preview_current(SharedString::from(state.line.as_str()));
            w.set_preview_next(SharedString::from(state.next_line.as_str()));
        }
        let artwork: Option<&Artwork> = state.artwork.as_deref();
        theme::apply(w, theme::palette_for(artwork, look), look.card_opacity, look.colours == ColourMode::Light);
    }
}

/// The hotkeys the window lists, in order, with their current bindings.
fn hotkey_rows(hotkeys: &HotkeySettings) -> Vec<(&'static str, &str)> {
    vec![
        ("Show / hide lyrics", hotkeys.toggle_overlay.as_str()),
        ("Mini-player", hotkeys.toggle_mini_player.as_str()),
        ("Play / pause", hotkeys.play_pause.as_str()),
        ("Next song", hotkeys.next.as_str()),
        ("Previous song", hotkeys.previous.as_str()),
        ("Volume up", hotkeys.volume_up.as_str()),
        ("Volume down", hotkeys.volume_down.as_str()),
        ("Lyrics earlier", hotkeys.lyrics_earlier.as_str()),
        ("Lyrics later", hotkeys.lyrics_later.as_str()),
        ("Cycle modes", hotkeys.cycle_mode.as_str()),
        ("Click-through on / off", hotkeys.toggle_click_through.as_str()),
    ]
}

fn index_of<T: PartialEq>(all: &[T], value: T) -> i32 {
    all.iter().position(|v| *v == value).unwrap_or(0) as i32
}

/// The offered opacity closest to `percent`, as an index.
fn nearest_opacity(percent: u8) -> i32 {
    CARD_OPACITIES
        .iter()
        .enumerate()
        .min_by_key(|(_, o)| o.abs_diff(percent))
        .map_or(0, |(i, _)| i as i32)
}

/// `all[index]`, if `index` is in range.
fn pick<T: Copy>(all: &[T], index: i32) -> Option<T> {
    usize::try_from(index).ok().and_then(|i| all.get(i).copied())
}

/// A `changed(key, value)` from the window, as a typed change.
fn decode(key: &str, value: i32) -> Option<SettingChange> {
    Some(match key {
        "colours" => SettingChange::Colours(pick(&ColourMode::ALL, value)?),
        "highlight" => SettingChange::Highlight(pick(&Highlight::ALL, value)?),
        "size" => SettingChange::LyricsSize(pick(&LyricsSize::ALL, value)?),
        "align" => SettingChange::Alignment(pick(&LyricAlign::ALL, value)?),
        "opacity" => SettingChange::CardOpacity(pick(&CARD_OPACITIES, value)?),
        "mode" => SettingChange::Mode(pick(&OverlayMode::ALL, value)?),
        "lines" => SettingChange::Lines(pick(&LinesOnScreen::ALL, value)?),
        "karaoke" => SettingChange::Karaoke(pick(&KaraokeMode::ALL, value)?),
        "sources" => SettingChange::Sources(pick(&ProviderOrder::ALL, value)?),
        "snap" => SettingChange::Snap(value != 0),
        "clickthrough" => SettingChange::ClickThrough(value != 0),
        "font" => SettingChange::Font(pick(&FontChoice::ALL, value)?),
        "blur" => SettingChange::Blur(value != 0),
        "notify" => SettingChange::NotifyOnNewSong(value != 0),
        "autoshow" => SettingChange::ShowOnNewSong(value != 0),
        "startup" => SettingChange::RunOnStartup(value != 0),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_values_decode_to_settings() {
        assert_eq!(decode("colours", 1), Some(SettingChange::Colours(ColourMode::LyraDark)));
        assert_eq!(decode("opacity", 0), Some(SettingChange::CardOpacity(70)));
        assert_eq!(decode("mode", 2), Some(SettingChange::Mode(OverlayMode::Artwork)));
        assert_eq!(decode("karaoke", 2), Some(SettingChange::Karaoke(KaraokeMode::Off)));
        assert_eq!(decode("snap", 0), Some(SettingChange::Snap(false)));
        assert_eq!(decode("mode", 9), None);
        assert_eq!(decode("mystery", 0), None);
    }

    #[test]
    fn an_opacity_from_the_file_shows_as_the_nearest_choice() {
        assert_eq!(nearest_opacity(95), 2);
        assert_eq!(nearest_opacity(90), 1);
        assert_eq!(nearest_opacity(50), 0);
    }
}
