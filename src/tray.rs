//! System tray icon — the app's only way to quit.
//!
//! The overlay is frameless and always-on-top, so it has no close button, and
//! the event loop deliberately outlives a hidden window (see
//! `OverlayWindow::run`). Without this, the only way out is Task Manager.

use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::lyrics::fetcher::ProviderOrder;
use crate::media::MediaSource;
use crate::playback::{OFFSET_STEP_MS, OffsetChange};
use crate::settings::{ColourMode, KaraokeMode, LinesOnScreen, MenuChoices, OverlayMode};

const SHOW_HIDE_ID: &str = "lyra.show-hide";
const MINI_PLAYER_ID: &str = "lyra.mini-player";
const STARTUP_ID: &str = "lyra.startup";
const LYRICS_LOAD_ID: &str = "lyra.lyrics-load";
const LYRICS_SEARCH_ID: &str = "lyra.lyrics-search";
/// Followed by the mode's index in `KaraokeMode::ALL`.
const KARAOKE_PREFIX: &str = "lyra.karaoke:";
/// Followed by the mode's index in `ColourMode::ALL`.
const COLOURS_PREFIX: &str = "lyra.colours:";
/// Followed by the mode's index in `OverlayMode::ALL`.
const MODE_PREFIX: &str = "lyra.mode:";
const SNAP_ID: &str = "lyra.snap";
const SETTINGS_ID: &str = "lyra.settings";
const CLICK_THROUGH_ID: &str = "lyra.click-through";
const LYRICS_EARLIER_ID: &str = "lyra.lyrics-earlier";
const LYRICS_LATER_ID: &str = "lyra.lyrics-later";
const LYRICS_RESET_ID: &str = "lyra.lyrics-reset";
/// Followed by the choice's index in `LinesOnScreen::ALL`.
const LINES_PREFIX: &str = "lyra.lines:";
/// Followed by the order's index in `ProviderOrder::ALL`.
const LYRICS_ORDER_PREFIX: &str = "lyra.lyrics-order:";
const QUIT_ID: &str = "lyra.quit";
const SOURCE_AUTO_ID: &str = "lyra.source-auto";
/// Followed by the source's id. A prefix rather than a lookup table, so a
/// click on a stale menu (rebuilt between open and click) still names the
/// source it showed.
const SOURCE_PREFIX: &str = "lyra.source:";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayCommand {
    ToggleVisibility,
    ToggleMiniPlayer,
    /// Only offered where `Tray::new` got a startup state (Windows).
    ToggleRunOnStartup,
    LyricsTiming(OffsetChange),
    LyricsOrder(ProviderOrder),
    LinesOnScreen(LinesOnScreen),
    LoadLyricsFile,
    SearchLyrics,
    Karaoke(KaraokeMode),
    Colours(ColourMode),
    Mode(OverlayMode),
    ToggleSnapping,
    OpenSettings,
    ToggleClickThrough,
    Quit,
    /// `None` = follow the platform's current session.
    SelectSource(Option<String>),
}

pub struct Tray {
    /// Dropping the `TrayIcon` removes it from the notification area, so it
    /// has to outlive the event loop even though nothing reads it again.
    _icon: TrayIcon,
    sources_menu: Submenu,
    /// "Reset timing", which also shows the playing song's current offset.
    lyrics_reset: MenuItem,
    /// One check item per `ProviderOrder::ALL` entry, in that order.
    order_items: Vec<CheckMenuItem>,
    /// One check item per `LinesOnScreen::ALL` entry.
    lines_items: Vec<CheckMenuItem>,
    /// One check item per `KaraokeMode::ALL` entry.
    karaoke_items: Vec<CheckMenuItem>,
    /// One check item per `ColourMode::ALL` entry.
    colour_items: Vec<CheckMenuItem>,
    /// One check item per `OverlayMode::ALL` entry.
    mode_items: Vec<CheckMenuItem>,
    snap_item: CheckMenuItem,
    click_through_item: CheckMenuItem,
    /// "Run on startup", present only where the platform supports it.
    startup_item: Option<CheckMenuItem>,
}

impl Tray {
    /// Must be called on the thread that runs the UI event loop: the tray icon
    /// is backed by a window that only receives its messages while that
    /// thread's message loop is pumped.
    ///
    /// `run_on_startup` is the current state of the "Run on startup" check, or
    /// `None` to leave the item out (platforms without it).
    pub fn new(run_on_startup: Option<bool>, choices: MenuChoices) -> anyhow::Result<Self> {
        let MenuChoices {
            provider_order: order,
            lines_on_screen: lines,
            karaoke,
            colours,
            mode,
            snap_to_edges,
            click_through,
        } = choices;
        let click_through_item =
            CheckMenuItem::with_id(CLICK_THROUGH_ID, "Click-through (lock the card)", true, click_through, None);
        // Disabled until a platform reports more than nothing to choose from.
        let sources_menu = Submenu::new("Source", false);
        let startup_item = run_on_startup
            .map(|checked| CheckMenuItem::with_id(STARTUP_ID, "Run on startup", true, checked, None));

        let step = format_step();
        let lyrics_reset = MenuItem::with_id(LYRICS_RESET_ID, reset_label(0), false, None);
        let order_items: Vec<CheckMenuItem> = ProviderOrder::ALL
            .iter()
            .enumerate()
            .map(|(i, o)| {
                CheckMenuItem::with_id(format!("{LYRICS_ORDER_PREFIX}{i}"), o.label(), true, *o == order, None)
            })
            .collect();
        let order_menu = Submenu::new("Lyrics sources", true);
        for item in &order_items {
            order_menu.append(item)?;
        }
        let lines_items: Vec<CheckMenuItem> = LinesOnScreen::ALL
            .iter()
            .enumerate()
            .map(|(i, l)| {
                CheckMenuItem::with_id(format!("{LINES_PREFIX}{i}"), format!("{} lines", l.count()), true, *l == lines, None)
            })
            .collect();
        let lines_menu = Submenu::new("Lines on screen", true);
        for item in &lines_items {
            lines_menu.append(item)?;
        }
        let karaoke_items: Vec<CheckMenuItem> = KaraokeMode::ALL
            .iter()
            .enumerate()
            .map(|(i, m)| CheckMenuItem::with_id(format!("{KARAOKE_PREFIX}{i}"), m.label(), true, *m == karaoke, None))
            .collect();
        let karaoke_menu = Submenu::new("Karaoke", true);
        for item in &karaoke_items {
            karaoke_menu.append(item)?;
        }
        let lyrics_menu = Submenu::new("Lyrics", true);
        lyrics_menu.append_items(&[
            &MenuItem::with_id(LYRICS_SEARCH_ID, "Search lyrics…", true, None),
            &MenuItem::with_id(LYRICS_LOAD_ID, "Load .lrc file…", true, None),
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id(LYRICS_EARLIER_ID, format!("Earlier by {step} s"), true, None),
            &MenuItem::with_id(LYRICS_LATER_ID, format!("Later by {step} s"), true, None),
            &lyrics_reset,
            &PredefinedMenuItem::separator(),
            &karaoke_menu,
            &lines_menu,
            &order_menu,
        ])?;

        let colour_items: Vec<CheckMenuItem> = ColourMode::ALL
            .iter()
            .enumerate()
            .map(|(i, m)| CheckMenuItem::with_id(format!("{COLOURS_PREFIX}{i}"), m.label(), true, *m == colours, None))
            .collect();
        let colours_menu = Submenu::new("Colours", true);
        for item in &colour_items {
            colours_menu.append(item)?;
        }

        let mode_items: Vec<CheckMenuItem> = OverlayMode::ALL
            .iter()
            .enumerate()
            .map(|(i, m)| CheckMenuItem::with_id(format!("{MODE_PREFIX}{i}"), m.label(), true, *m == mode, None))
            .collect();
        let mode_menu = Submenu::new("Mode", true);
        for item in &mode_items {
            mode_menu.append(item)?;
        }
        let snap_item = CheckMenuItem::with_id(SNAP_ID, "Snap to edges", true, snap_to_edges, None);
        mode_menu.append_items(&[&PredefinedMenuItem::separator(), &snap_item])?;

        let menu = Menu::new();
        menu.append_items(&[
            &MenuItem::with_id(SHOW_HIDE_ID, "Show / hide lyrics", true, None),
            &MenuItem::with_id(MINI_PLAYER_ID, "Mini player", true, None),
            &mode_menu,
            &click_through_item,
            &sources_menu,
            &lyrics_menu,
            &colours_menu,
            &MenuItem::with_id(SETTINGS_ID, "Settings…", true, None),
            &PredefinedMenuItem::separator(),
        ])?;
        if let Some(item) = &startup_item {
            menu.append(item)?;
        }
        menu.append(&MenuItem::with_id(QUIT_ID, "Quit Lyra", true, None))?;

        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_icon(app_icon()?)
            .with_tooltip("Lyra")
            .build()?;

        Ok(Self {
            _icon: icon,
            sources_menu,
            lyrics_reset,
            order_items,
            lines_items,
            karaoke_items,
            colour_items,
            mode_items,
            snap_item,
            click_through_item,
            startup_item,
        })
    }

    /// Sets the "Click-through" check.
    pub fn set_click_through(&self, on: bool) {
        self.click_through_item.set_checked(on);
    }

    /// Sets the "Snap to edges" check.
    pub fn set_snapping(&self, on: bool) {
        self.snap_item.set_checked(on);
    }

    /// Moves the check mark in "Mode" to `mode`.
    pub fn set_mode(&self, mode: OverlayMode) {
        for (item, m) in self.mode_items.iter().zip(OverlayMode::ALL) {
            item.set_checked(m == mode);
        }
    }

    /// Moves the check mark in "Colours" to `mode`.
    pub fn set_colours(&self, mode: ColourMode) {
        for (item, m) in self.colour_items.iter().zip(ColourMode::ALL) {
            item.set_checked(m == mode);
        }
    }

    /// Moves the check mark in "Karaoke" to `mode`.
    pub fn set_karaoke(&self, mode: KaraokeMode) {
        for (item, m) in self.karaoke_items.iter().zip(KaraokeMode::ALL) {
            item.set_checked(m == mode);
        }
    }

    /// Moves the check mark in "Lines on screen" to `lines`.
    pub fn set_lines_on_screen(&self, lines: LinesOnScreen) {
        for (item, l) in self.lines_items.iter().zip(LinesOnScreen::ALL) {
            item.set_checked(l == lines);
        }
    }

    /// Moves the check mark in "Lyrics sources" to `order`.
    pub fn set_provider_order(&self, order: ProviderOrder) {
        for (item, o) in self.order_items.iter().zip(ProviderOrder::ALL) {
            item.set_checked(o == order);
        }
    }

    /// Shows the playing song's timing offset on "Reset timing", greyed out
    /// when there is nothing to reset.
    pub fn set_lyrics_offset(&self, offset_ms: i64) {
        self.lyrics_reset.set_text(reset_label(offset_ms));
        self.lyrics_reset.set_enabled(offset_ms != 0);
    }

    /// Updates the "Run on startup" check after a toggle.
    pub fn set_startup_checked(&self, checked: bool) {
        if let Some(item) = &self.startup_item {
            item.set_checked(checked);
        }
    }

    /// Rebuilds the "Source" submenu: "Automatic" plus one entry per source,
    /// with a check on `selected`. A preferred source that isn't running is
    /// still listed (greyed out), so the user can see what Lyra is waiting for.
    pub fn set_sources(&self, sources: &[MediaSource], selected: Option<&str>) {
        while self.sources_menu.remove_at(0).is_some() {}

        let auto = CheckMenuItem::with_id(
            SOURCE_AUTO_ID,
            "Automatic (system current)",
            true,
            selected.is_none(),
            None,
        );
        let _ = self.sources_menu.append(&auto);
        if !sources.is_empty() || selected.is_some() {
            let _ = self.sources_menu.append(&PredefinedMenuItem::separator());
        }

        for source in sources {
            let item = CheckMenuItem::with_id(
                format!("{SOURCE_PREFIX}{}", source.id),
                &source.name,
                true,
                selected == Some(source.id.as_str()),
                None,
            );
            let _ = self.sources_menu.append(&item);
        }

        if let Some(selected) = selected
            && !sources.iter().any(|source| source.id == selected)
        {
            let item = CheckMenuItem::with_id(
                format!("{SOURCE_PREFIX}{selected}"),
                format!("{selected} (not running)"),
                false,
                true,
                None,
            );
            let _ = self.sources_menu.append(&item);
        }

        self.sources_menu
            .set_enabled(!sources.is_empty() || selected.is_some());
    }

    /// Non-blocking; returns every command seen since the last call.
    pub fn poll(&self) -> Vec<TrayCommand> {
        let mut commands = Vec::new();
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if let Some(command) = command_for(event.id.as_ref()) {
                commands.push(command);
            }
        }
        commands
    }
}

fn command_for(id: &str) -> Option<TrayCommand> {
    match id {
        QUIT_ID => Some(TrayCommand::Quit),
        SHOW_HIDE_ID => Some(TrayCommand::ToggleVisibility),
        MINI_PLAYER_ID => Some(TrayCommand::ToggleMiniPlayer),
        STARTUP_ID => Some(TrayCommand::ToggleRunOnStartup),
        LYRICS_LOAD_ID => Some(TrayCommand::LoadLyricsFile),
        LYRICS_SEARCH_ID => Some(TrayCommand::SearchLyrics),
        SNAP_ID => Some(TrayCommand::ToggleSnapping),
        SETTINGS_ID => Some(TrayCommand::OpenSettings),
        CLICK_THROUGH_ID => Some(TrayCommand::ToggleClickThrough),
        LYRICS_EARLIER_ID => Some(TrayCommand::LyricsTiming(OffsetChange::Earlier)),
        LYRICS_LATER_ID => Some(TrayCommand::LyricsTiming(OffsetChange::Later)),
        LYRICS_RESET_ID => Some(TrayCommand::LyricsTiming(OffsetChange::Reset)),
        SOURCE_AUTO_ID => Some(TrayCommand::SelectSource(None)),
        _ => {
            if let Some(index) = id.strip_prefix(MODE_PREFIX) {
                let mode = index.parse::<usize>().ok().and_then(|i| OverlayMode::ALL.get(i));
                return mode.map(|m| TrayCommand::Mode(*m));
            }
            if let Some(index) = id.strip_prefix(COLOURS_PREFIX) {
                let mode = index.parse::<usize>().ok().and_then(|i| ColourMode::ALL.get(i));
                return mode.map(|m| TrayCommand::Colours(*m));
            }
            if let Some(index) = id.strip_prefix(KARAOKE_PREFIX) {
                let mode = index.parse::<usize>().ok().and_then(|i| KaraokeMode::ALL.get(i));
                return mode.map(|m| TrayCommand::Karaoke(*m));
            }
            if let Some(index) = id.strip_prefix(LINES_PREFIX) {
                let lines = index.parse::<usize>().ok().and_then(|i| LinesOnScreen::ALL.get(i));
                return lines.map(|l| TrayCommand::LinesOnScreen(*l));
            }
            if let Some(index) = id.strip_prefix(LYRICS_ORDER_PREFIX) {
                let order = index.parse::<usize>().ok().and_then(|i| ProviderOrder::ALL.get(i));
                return order.map(|o| TrayCommand::LyricsOrder(*o));
            }
            id.strip_prefix(SOURCE_PREFIX)
                .map(|source| TrayCommand::SelectSource(Some(source.to_string())))
        }
    }
}

fn format_step() -> String {
    format!("{:.1}", OFFSET_STEP_MS as f64 / 1_000.0)
}

/// "Reset timing", plus the current offset when there is one:
/// "Reset timing (now 0.5 s earlier)".
fn reset_label(offset_ms: i64) -> String {
    let seconds = format!("{:.1}", offset_ms.abs() as f64 / 1_000.0);
    match offset_ms.signum() {
        1 => format!("Reset timing (now {seconds} s earlier)"),
        -1 => format!("Reset timing (now {seconds} s later)"),
        _ => "Reset timing".to_string(),
    }
}

/// Drawn in code rather than shipped as an asset — a placeholder green disc
/// matching the progress bar, so the beta isn't stuck with a blank tray slot.
/// Replace with a real `.ico` before a wider release.
fn app_icon() -> Result<Icon, tray_icon::BadIcon> {
    const SIZE: u32 = 32;
    let centre = (SIZE as f32 - 1.0) / 2.0;
    let radius = SIZE as f32 / 2.0 - 1.0;

    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 - centre;
            let dy = y as f32 - centre;
            let distance = (dx * dx + dy * dy).sqrt();
            // Fade across the outermost pixel so the edge isn't visibly jagged.
            let alpha = ((radius - distance).clamp(0.0, 1.0) * 255.0) as u8;
            rgba.extend_from_slice(&[0x1e, 0xd7, 0x60, alpha]);
        }
    }

    Icon::from_rgba(rgba, SIZE, SIZE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_menu_ids_to_commands() {
        assert_eq!(command_for(QUIT_ID), Some(TrayCommand::Quit));
        assert_eq!(command_for(SHOW_HIDE_ID), Some(TrayCommand::ToggleVisibility));
        assert_eq!(command_for(MINI_PLAYER_ID), Some(TrayCommand::ToggleMiniPlayer));
        assert_eq!(command_for(STARTUP_ID), Some(TrayCommand::ToggleRunOnStartup));
        assert_eq!(command_for("lyra.karaoke:2"), Some(TrayCommand::Karaoke(KaraokeMode::Off)));
        assert_eq!(command_for("lyra.colours:1"), Some(TrayCommand::Colours(ColourMode::LyraDark)));
        assert_eq!(command_for("lyra.mode:2"), Some(TrayCommand::Mode(OverlayMode::Artwork)));
        assert_eq!(command_for(SNAP_ID), Some(TrayCommand::ToggleSnapping));
        assert_eq!(command_for(SETTINGS_ID), Some(TrayCommand::OpenSettings));
        assert_eq!(command_for(CLICK_THROUGH_ID), Some(TrayCommand::ToggleClickThrough));
        assert_eq!(
            command_for(LYRICS_RESET_ID),
            Some(TrayCommand::LyricsTiming(OffsetChange::Reset))
        );
        assert_eq!(reset_label(-1_500), "Reset timing (now 1.5 s later)");
        assert_eq!(
            command_for("lyra.lyrics-order:2"),
            Some(TrayCommand::LyricsOrder(ProviderOrder::LrclibOnly))
        );
        assert_eq!(command_for("lyra.lyrics-order:9"), None);
        assert_eq!(
            command_for("lyra.lines:1"),
            Some(TrayCommand::LinesOnScreen(LinesOnScreen::Five))
        );
        assert_eq!(command_for(SOURCE_AUTO_ID), Some(TrayCommand::SelectSource(None)));
        assert_eq!(
            command_for("lyra.source:Spotify.exe"),
            Some(TrayCommand::SelectSource(Some("Spotify.exe".into())))
        );
        assert_eq!(command_for("something.else"), None);
    }
}
