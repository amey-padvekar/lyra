//! User settings, persisted as JSON in the platform config directory.
//!
//! One file for everything the user (or the app on their behalf) chooses, as
//! opposed to `cache/`, which only holds data that is safe to throw away.
//! Later phases add their options here — display modes, fonts, preferred media
//! source — so every field must default sensibly when missing: an older
//! settings file has to keep loading after an upgrade.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::cache::AppCache;
use crate::lyrics::fetcher::ProviderOrder;

const SETTINGS_FILE: &str = "settings.json";
/// Where window geometry lived before settings existed. Read once to migrate,
/// never written again.
const LEGACY_GEOMETRY_KEY: &str = "window_geometry.json";

pub const DEFAULT_TOGGLE_HOTKEY: &str = "Ctrl+Shift+L";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Window position and size; `None` until the user first moves or
    /// resizes the overlay.
    pub window: Option<WindowGeometry>,
    /// The mini-player's own position and size.
    pub mini_player_window: Option<WindowGeometry>,
    /// The card's geometry in compact and artwork modes (`window` is the
    /// expanded card's, as it always was).
    pub compact_window: Option<WindowGeometry>,
    pub artwork_window: Option<WindowGeometry>,
    pub hotkeys: HotkeySettings,
    pub media: MediaSettings,
    pub lyrics: LyricsSettings,
    pub appearance: AppearanceSettings,
    pub behaviour: BehaviourSettings,
}

/// What Lyra does by itself when the song changes. Both off by default.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BehaviourSettings {
    /// A system notification with the song and whether lyrics were found.
    pub notify_on_new_song: bool,
    /// A hidden card comes up for the song's first seconds, then hides.
    pub show_on_new_song: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LyricsSettings {
    /// Per-song timing nudges in ms (positive = lyrics earlier), keyed by
    /// `playback::offset_key`. A song that was never nudged, or was reset, has
    /// no entry.
    pub offsets: BTreeMap<String, i64>,
    /// Which lyrics providers are asked, in what order.
    pub provider_order: ProviderOrder,
    /// Lyric lines on the card: 3, 5 or 7.
    pub lines_on_screen: LinesOnScreen,
    /// Word-by-word highlighting: every song, only word-timed lyrics, or off.
    pub karaoke: KaraokeMode,
}

/// Which songs get word-by-word highlighting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KaraokeMode {
    /// Every synced song: real word timings when the lyrics have them,
    /// estimated ones otherwise.
    #[default]
    AllSongs,
    /// Only lyrics that come with real word timings.
    WordTimedOnly,
    /// No word highlighting: the current line is plain white.
    Off,
}

impl KaraokeMode {
    pub const ALL: [KaraokeMode; 3] = [KaraokeMode::AllSongs, KaraokeMode::WordTimedOnly, KaraokeMode::Off];

    pub fn label(self) -> &'static str {
        match self {
            KaraokeMode::AllSongs => "On for every song",
            KaraokeMode::WordTimedOnly => "Only songs with word timings",
            KaraokeMode::Off => "Off",
        }
    }
}

/// The settings the tray shows as check marks, for building its menus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MenuChoices {
    pub provider_order: ProviderOrder,
    pub lines_on_screen: LinesOnScreen,
    pub karaoke: KaraokeMode,
    pub colours: ColourMode,
    pub mode: OverlayMode,
    pub snap_to_edges: bool,
    pub click_through: bool,
}

impl Settings {
    pub fn menu_choices(&self) -> MenuChoices {
        MenuChoices {
            provider_order: self.lyrics.provider_order,
            lines_on_screen: self.lyrics.lines_on_screen,
            karaoke: self.lyrics.karaoke,
            colours: self.appearance.colours,
            mode: self.appearance.mode,
            snap_to_edges: self.appearance.snap_to_edges,
            click_through: self.appearance.click_through,
        }
    }
}

/// Window colours.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceSettings {
    pub colours: ColourMode,
    /// Which layout the card uses.
    pub mode: OverlayMode,
    /// Whether a window dropped near a screen edge snaps to it.
    #[serde(default = "yes")]
    pub snap_to_edges: bool,
    /// The card lets clicks through to the window behind it.
    pub click_through: bool,
    /// Progress bar, playing dot and buttons.
    pub highlight: Highlight,
    pub lyrics_size: LyricsSize,
    /// Of the lyrics in compact and expanded modes; artwork mode is always
    /// left-aligned beside the cover.
    pub alignment: LyricAlign,
    /// The card's opacity in percent, 50–100.
    pub card_opacity: u8,
    /// The lyrics' typeface.
    pub font: FontChoice,
    /// Blur what's behind the card, where the OS can (macOS, KDE).
    pub blur: bool,
}

/// Typeface for the card and mini-player: a few families every OS ships,
/// rather than a list of installed fonts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontChoice {
    #[default]
    System,
    Serif,
    Monospace,
}

impl FontChoice {
    pub const ALL: [FontChoice; 3] = [FontChoice::System, FontChoice::Serif, FontChoice::Monospace];

    /// The family name to give Slint; empty means its default. Concrete
    /// names per OS: Slint doesn't resolve generic ones like "serif".
    pub fn family(self) -> &'static str {
        match self {
            FontChoice::System => "",
            FontChoice::Serif if cfg!(target_os = "linux") => "DejaVu Serif",
            FontChoice::Serif => "Georgia",
            FontChoice::Monospace if cfg!(target_os = "macos") => "Menlo",
            FontChoice::Monospace if cfg!(target_os = "windows") => "Consolas",
            FontChoice::Monospace => "DejaVu Sans Mono",
        }
    }
}

/// The highlight colour: the cover's, or a fixed one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Highlight {
    /// The cover's bright colour in album-colours mode; ice blue otherwise.
    #[default]
    Album,
    IceBlue,
    Amber,
    Mint,
    Coral,
}

impl Highlight {
    pub const ALL: [Highlight; 5] = [Highlight::Album, Highlight::IceBlue, Highlight::Amber, Highlight::Mint, Highlight::Coral];

    /// The fixed colour, or `None` to follow the cover.
    pub fn rgb(self) -> Option<[u8; 3]> {
        match self {
            Highlight::Album => None,
            Highlight::IceBlue => Some([0x8a, 0xb4, 0xff]),
            Highlight::Amber => Some([0xf2, 0xb0, 0x5e]),
            Highlight::Mint => Some([0x6f, 0xd3, 0xb8]),
            Highlight::Coral => Some([0xff, 0x8f, 0x70]),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Highlight::Album => "From the album",
            Highlight::IceBlue => "Ice blue",
            Highlight::Amber => "Amber",
            Highlight::Mint => "Mint",
            Highlight::Coral => "Coral",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LyricsSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl LyricsSize {
    pub const ALL: [LyricsSize; 3] = [LyricsSize::Small, LyricsSize::Medium, LyricsSize::Large];

    /// Current, previous and next line sizes in logical px.
    pub fn sizes(self) -> (f32, f32, f32) {
        match self {
            LyricsSize::Small => (20.0, 13.0, 14.0),
            LyricsSize::Medium => (24.0, 15.0, 16.0),
            LyricsSize::Large => (28.0, 17.0, 19.0),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LyricAlign {
    Left,
    #[default]
    Centre,
    Right,
}

impl LyricAlign {
    pub const ALL: [LyricAlign; 3] = [LyricAlign::Left, LyricAlign::Centre, LyricAlign::Right];
}

/// Card opacities offered in the settings window.
pub const CARD_OPACITIES: [u8; 4] = [70, 85, 95, 100];

fn yes() -> bool {
    true
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            colours: ColourMode::default(),
            mode: OverlayMode::default(),
            snap_to_edges: true,
            click_through: false,
            highlight: Highlight::default(),
            lyrics_size: LyricsSize::default(),
            alignment: LyricAlign::default(),
            card_opacity: 95,
            font: FontChoice::default(),
            blur: false,
        }
    }
}

/// The card's layouts. Each keeps its own size and position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayMode {
    /// The current line only, like a subtitle strip.
    Compact,
    /// The full card: previous / current / next, track info, transport.
    #[default]
    Expanded,
    /// The cover beside left-aligned lyrics.
    Artwork,
}

impl OverlayMode {
    pub const ALL: [OverlayMode; 3] = [OverlayMode::Compact, OverlayMode::Expanded, OverlayMode::Artwork];

    pub fn label(self) -> &'static str {
        match self {
            OverlayMode::Compact => "Compact",
            OverlayMode::Expanded => "Expanded",
            OverlayMode::Artwork => "Artwork",
        }
    }

    /// The mode after this one, for the cycle hotkey.
    pub fn next(self) -> Self {
        match self {
            OverlayMode::Compact => OverlayMode::Expanded,
            OverlayMode::Expanded => OverlayMode::Artwork,
            OverlayMode::Artwork => OverlayMode::Compact,
        }
    }

    /// Size (logical px) the first time a mode is used.
    pub fn default_size(self) -> (f32, f32) {
        match self {
            OverlayMode::Compact => (520.0, 64.0),
            OverlayMode::Expanded => (440.0, 280.0),
            OverlayMode::Artwork => (520.0, 200.0),
        }
    }

    /// This mode's saved geometry in `settings`.
    pub fn geometry(self, settings: &mut Settings) -> &mut Option<WindowGeometry> {
        match self {
            OverlayMode::Compact => &mut settings.compact_window,
            OverlayMode::Expanded => &mut settings.window,
            OverlayMode::Artwork => &mut settings.artwork_window,
        }
    }
}

/// Where the card's colours come from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColourMode {
    /// Tinted from the playing song's cover (Lyra's own when there is none).
    #[default]
    AlbumColours,
    /// Always Lyra's own dark card and ice-blue accent.
    LyraDark,
    /// A pale card with dark lyrics, for bright desktops.
    Light,
}

impl ColourMode {
    pub const ALL: [ColourMode; 3] = [ColourMode::AlbumColours, ColourMode::LyraDark, ColourMode::Light];

    pub fn label(self) -> &'static str {
        match self {
            ColourMode::AlbumColours => "Album colours",
            ColourMode::LyraDark => "Lyra dark",
            ColourMode::Light => "Light",
        }
    }
}

/// How many lyric lines the card shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinesOnScreen {
    #[default]
    Three,
    Five,
    Seven,
}

impl LinesOnScreen {
    pub const ALL: [LinesOnScreen; 3] = [LinesOnScreen::Three, LinesOnScreen::Five, LinesOnScreen::Seven];

    pub fn count(self) -> i32 {
        match self {
            LinesOnScreen::Three => 3,
            LinesOnScreen::Five => 5,
            LinesOnScreen::Seven => 7,
        }
    }

    /// Lines shown beyond previous and next, on each side.
    pub fn extra_per_side(self) -> i32 {
        (self.count() - 3) / 2
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaSettings {
    /// The `MediaSource::id` to follow; `None` follows the platform's current
    /// session.
    pub preferred_source: Option<String>,
}

/// Stored in *logical* pixels, not physical. Slint reports geometry in
/// physical pixels but `set_size` reinterprets what it's given, so a
/// physical-in/physical-out round-trip multiplies by the scale factor on every
/// restart — at 125% scaling the window grew 396x260 -> 495x325 -> ... each
/// launch. Logical units are also the right thing to persist anyway: they keep
/// the card the same apparent size if it moves to a monitor with different DPI.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl WindowGeometry {
    /// A zero/negative or non-finite dimension would leave the window
    /// unrecoverable by dragging alone.
    pub fn is_sane(&self) -> bool {
        [self.x, self.y, self.width, self.height]
            .iter()
            .all(|v| v.is_finite())
            && self.width > 0.0
            && self.height > 0.0
    }
}

/// Accelerators use `global-hotkey`'s string syntax, e.g. `"Ctrl+Shift+L"`.
///
/// The transport bindings default to `""` (disabled): a global hotkey takes
/// its key combination away from *every* other app, so these are opt-in
/// rather than silently stealing something like Ctrl+Shift+P from an editor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeySettings {
    pub toggle_overlay: String,
    /// Show/hide the mini-player; disabled by default like the transports.
    pub toggle_mini_player: String,
    pub play_pause: String,
    pub next: String,
    pub previous: String,
    /// Player volume ±5 points; only does anything where the player exposes
    /// volume (MPRIS on Linux).
    pub volume_up: String,
    pub volume_down: String,
    /// Lyrics timing for the playing song, ±0.5 s per press.
    pub lyrics_earlier: String,
    pub lyrics_later: String,
    /// Compact → expanded → artwork. Opt-in: the obvious Ctrl+Shift+M is
    /// already Chrome's profile switcher on Windows and Slack's.
    pub cycle_mode: String,
    /// Lock / unlock the card (click-through). Opt-in; the tray always can.
    pub toggle_click_through: String,
}

impl HotkeySettings {
    /// The bindings in the order the settings window lists them.
    pub fn slot(&mut self, index: usize) -> Option<&mut String> {
        Some(match index {
            0 => &mut self.toggle_overlay,
            1 => &mut self.toggle_mini_player,
            2 => &mut self.play_pause,
            3 => &mut self.next,
            4 => &mut self.previous,
            5 => &mut self.volume_up,
            6 => &mut self.volume_down,
            7 => &mut self.lyrics_earlier,
            8 => &mut self.lyrics_later,
            9 => &mut self.cycle_mode,
            10 => &mut self.toggle_click_through,
            _ => return None,
        })
    }
}

impl Default for HotkeySettings {
    fn default() -> Self {
        Self {
            toggle_overlay: DEFAULT_TOGGLE_HOTKEY.to_string(),
            toggle_mini_player: String::new(),
            play_pause: String::new(),
            next: String::new(),
            previous: String::new(),
            volume_up: String::new(),
            volume_down: String::new(),
            lyrics_earlier: String::new(),
            lyrics_later: String::new(),
            cycle_mode: String::new(),
            toggle_click_through: String::new(),
        }
    }
}

/// The platform config directory (created if missing): settings and
/// user-chosen lyrics live here.
pub fn config_dir() -> anyhow::Result<PathBuf> {
    let dirs = directories::ProjectDirs::from("dev", "lyra", "lyra")
        .context("could not determine a config directory for this platform")?;
    let dir = dirs.config_dir();
    std::fs::create_dir_all(dir)?;
    Ok(dir.to_path_buf())
}

/// Owns the settings file location. Cheap to construct; every `load`/`update`
/// goes to disk, which is fine for how rarely settings change.
pub struct SettingsStore {
    path: PathBuf,
    legacy_geometry_path: Option<PathBuf>,
}

impl SettingsStore {
    pub fn new() -> anyhow::Result<Self> {
        let dir = config_dir()?;
        let dir = dir.as_path();
        let legacy_geometry_path = AppCache::new()
            .ok()
            .map(|cache| cache.path_for(LEGACY_GEOMETRY_KEY));
        Ok(Self {
            path: dir.join(SETTINGS_FILE),
            legacy_geometry_path,
        })
    }

    /// For tests: a store rooted in an arbitrary directory.
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            path: dir.join(SETTINGS_FILE),
            legacy_geometry_path: Some(dir.join(LEGACY_GEOMETRY_KEY)),
        }
    }

    /// Never fails: a missing or corrupt file yields defaults (plus any legacy
    /// geometry), because a bad settings file must not stop the app starting.
    pub fn load(&self) -> Settings {
        let mut settings = match std::fs::read_to_string(&self.path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_else(|e| {
                crate::log!("settings file is unreadable, using defaults: {e}");
                Settings::default()
            }),
            Err(_) => Settings::default(),
        };

        if settings.window.is_none() {
            settings.window = self.legacy_geometry();
        }
        settings.window = settings.window.filter(WindowGeometry::is_sane);
        settings.mini_player_window = settings
            .mini_player_window
            .filter(WindowGeometry::is_sane);
        settings
    }

    /// Read-modify-write. Writes to a temporary file first and renames it into
    /// place, so a crash mid-write can't leave a truncated settings file.
    pub fn update(&self, change: impl FnOnce(&mut Settings)) -> anyhow::Result<()> {
        let mut settings = self.load();
        change(&mut settings);
        let raw = serde_json::to_string_pretty(&settings)?;
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, raw)?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    fn legacy_geometry(&self) -> Option<WindowGeometry> {
        let raw = std::fs::read_to_string(self.legacy_geometry_path.as_ref()?).ok()?;
        serde_json::from_str(&raw).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lyra-settings-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_file_yields_defaults() {
        let store = SettingsStore::in_dir(&temp_dir("missing"));
        assert_eq!(store.load(), Settings::default());
    }

    #[test]
    fn update_round_trips() {
        let store = SettingsStore::in_dir(&temp_dir("roundtrip"));
        let geometry = WindowGeometry { x: 10.0, y: 20.0, width: 400.0, height: 260.0 };
        store
            .update(|s| {
                s.window = Some(geometry);
                s.hotkeys.toggle_overlay = "Alt+L".into();
            })
            .unwrap();

        let loaded = store.load();
        assert_eq!(loaded.window, Some(geometry));
        assert_eq!(loaded.hotkeys.toggle_overlay, "Alt+L");
    }

    #[test]
    fn partial_file_fills_in_defaults() {
        let dir = temp_dir("partial");
        std::fs::write(dir.join(SETTINGS_FILE), "{}").unwrap();
        let loaded = SettingsStore::in_dir(&dir).load();
        assert_eq!(loaded.hotkeys.toggle_overlay, DEFAULT_TOGGLE_HOTKEY);
    }

    #[test]
    fn transport_hotkeys_are_disabled_by_default() {
        let hotkeys = HotkeySettings::default();
        assert!(hotkeys.play_pause.is_empty());
        assert!(hotkeys.next.is_empty());
        assert!(hotkeys.previous.is_empty());
    }

    #[test]
    fn older_file_without_transport_hotkeys_still_loads() {
        let dir = temp_dir("older");
        std::fs::write(dir.join(SETTINGS_FILE), r#"{"hotkeys":{"toggle_overlay":"Alt+L"}}"#).unwrap();
        let loaded = SettingsStore::in_dir(&dir).load();
        assert_eq!(loaded.hotkeys.toggle_overlay, "Alt+L");
        assert!(loaded.hotkeys.play_pause.is_empty());
    }

    #[test]
    fn corrupt_file_yields_defaults() {
        let dir = temp_dir("corrupt");
        std::fs::write(dir.join(SETTINGS_FILE), "not json").unwrap();
        assert_eq!(SettingsStore::in_dir(&dir).load(), Settings::default());
    }

    #[test]
    fn migrates_legacy_geometry() {
        let dir = temp_dir("legacy");
        std::fs::write(
            dir.join(LEGACY_GEOMETRY_KEY),
            r#"{"x":5.0,"y":6.0,"width":300.0,"height":200.0}"#,
        )
        .unwrap();
        let loaded = SettingsStore::in_dir(&dir).load();
        assert_eq!(
            loaded.window,
            Some(WindowGeometry { x: 5.0, y: 6.0, width: 300.0, height: 200.0 })
        );
    }

    #[test]
    fn rejects_insane_geometry() {
        let store = SettingsStore::in_dir(&temp_dir("insane"));
        store
            .update(|s| {
                s.window = Some(WindowGeometry { x: 0.0, y: 0.0, width: 0.0, height: 100.0 })
            })
            .unwrap();
        assert_eq!(store.load().window, None);
    }

    #[test]
    fn modes_cycle_and_each_keeps_its_own_geometry() {
        let mut mode = OverlayMode::default();
        let mut seen = Vec::new();
        for _ in 0..3 {
            seen.push(mode);
            mode = mode.next();
        }
        assert_eq!(mode, OverlayMode::default());
        assert_eq!(seen.len(), 3);
        assert!(OverlayMode::ALL.iter().all(|m| seen.contains(m)));

        let mut settings = Settings::default();
        let geometry = WindowGeometry { x: 1.0, y: 2.0, width: 520.0, height: 64.0 };
        *OverlayMode::Compact.geometry(&mut settings) = Some(geometry);
        assert_eq!(settings.compact_window, Some(geometry));
        assert_eq!(settings.window, None);
        let json = serde_json::to_string(&settings.appearance).unwrap();
        assert!(json.contains("\"mode\":\"expanded\""), "{json}");
    }


    #[test]
    fn snapping_defaults_on_for_older_settings_files() {
        let settings: Settings = serde_json::from_str(r#"{"appearance":{"colours":"lyra_dark"}}"#).unwrap();
        assert!(settings.appearance.snap_to_edges);
        assert_eq!(settings.appearance.colours, ColourMode::LyraDark);
        assert!(Settings::default().appearance.snap_to_edges);
    }

}
