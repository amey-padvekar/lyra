//! OS integration that lives on the UI thread: tray icon, global hotkey, and
//! (on Unix) the signal handler. Collapsed here into one `SystemEvents` poll
//! so the frame loop asks a single question per tick.

use crate::hotkey::{HotkeyAction, HotkeyManager};
use crate::lyrics::fetcher::ProviderOrder;
use crate::media::{MediaCommand, MediaSource};
use crate::playback::OffsetChange;
use crate::settings::{ColourMode, HotkeySettings, KaraokeMode, LinesOnScreen, MenuChoices, OverlayMode};
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
use crate::tray::{Tray, TrayCommand};

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
type TrayHandle = Tray;
#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
type TrayHandle = ();

#[derive(Default)]
pub struct SystemRequests {
    pub quit: bool,
    pub toggle_overlay: bool,
    pub toggle_mini_player: bool,
    /// Transport commands from global hotkeys, in press order.
    pub media_commands: Vec<MediaCommand>,
    /// A source picked from the tray: `Some(None)` = back to automatic.
    pub select_source: Option<Option<String>>,
    /// Lyrics timing changes from the tray or hotkeys, in order.
    pub lyrics_timing: Vec<OffsetChange>,
    /// A lyrics provider order picked from the tray.
    pub lyrics_order: Option<ProviderOrder>,
    /// "Load .lrc file…" was picked from the tray.
    pub load_lyrics_file: bool,
    /// "Search lyrics…" was picked from the tray.
    pub search_lyrics: bool,
    /// A karaoke mode picked from the tray.
    pub karaoke: Option<KaraokeMode>,
    /// A colour mode picked from the tray.
    pub colours: Option<ColourMode>,
    /// A card layout picked from the tray.
    pub mode: Option<OverlayMode>,
    /// The cycle-mode hotkey was pressed.
    pub cycle_mode: bool,
    /// "Snap to edges" was clicked in the tray.
    pub toggle_snapping: bool,
    /// Click-through was toggled from the tray or its hotkey.
    pub toggle_click_through: bool,
    /// "Settings…" was picked from the tray.
    pub open_settings: bool,
    /// A line count picked from the tray.
    pub lines_on_screen: Option<LinesOnScreen>,
}

/// Must be created on the UI event loop's thread, and kept alive for the
/// app's lifetime: both the tray icon and the hotkey manager are backed by
/// hidden windows pumped by that loop, and dropping them unregisters them.
pub struct SystemEvents {
    /// Replaced when the bindings change, hence the `RefCell`.
    hotkeys: std::cell::RefCell<Option<HotkeyManager>>,
    tray: Option<TrayHandle>,
}

impl SystemEvents {
    pub fn new(
        hotkey_settings: &HotkeySettings,
        choices: MenuChoices,
    ) -> Self {
        let hotkeys = match HotkeyManager::new(hotkey_settings) {
            Ok(hotkeys) => Some(hotkeys),
            Err(e) => {
                crate::log!("could not register global hotkey, toggle disabled: {e}");
                None
            }
        };
        Self {
            hotkeys: std::cell::RefCell::new(hotkeys),
            tray: create_tray(choices),
        }
    }

    /// Registers `settings` in place of the current bindings. Returns the
    /// bindings that couldn't be registered (taken by another app, say).
    pub fn rebind_hotkeys(&self, settings: &HotkeySettings) -> Vec<String> {
        // The old manager goes first, so its registrations are released
        // before the new ones claim the same keys.
        self.hotkeys.borrow_mut().take();
        match HotkeyManager::new(settings) {
            Ok(manager) => {
                let failed = manager.failed().to_vec();
                *self.hotkeys.borrow_mut() = Some(manager);
                failed
            }
            Err(e) => {
                crate::log!("could not re-register global hotkeys: {e}");
                vec![settings.toggle_overlay.clone()]
            }
        }
    }

    /// Bindings that are set but not registered.
    pub fn failed_hotkeys(&self) -> Vec<String> {
        self.hotkeys.borrow().as_ref().map(|m| m.failed().to_vec()).unwrap_or_default()
    }

    /// Non-blocking.
    pub fn poll(&self) -> SystemRequests {
        let mut requests = tray_requests(self.tray.as_ref());
        let actions = self.hotkeys.borrow().as_ref().map(HotkeyManager::poll).unwrap_or_default();
        for action in actions {
            match action {
                HotkeyAction::ToggleOverlay => requests.toggle_overlay = true,
                HotkeyAction::ToggleMiniPlayer => {
                    requests.toggle_mini_player = !requests.toggle_mini_player;
                }
                HotkeyAction::Media(command) => requests.media_commands.push(command),
                HotkeyAction::LyricsTiming(change) => requests.lyrics_timing.push(change),
                HotkeyAction::CycleMode => requests.cycle_mode = true,
                HotkeyAction::ToggleClickThrough => requests.toggle_click_through = true,
            }
        }
        requests
    }

    /// Moves the tray's "Karaoke" check to `mode`.
    pub fn show_karaoke(&self, mode: KaraokeMode) {
        #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
        if let Some(tray) = &self.tray {
            tray.set_karaoke(mode);
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        let _ = mode;
    }

    /// Whether Lyra starts at login; `None` where there's no such setting.
    pub fn run_on_startup(&self) -> Option<bool> {
        run_on_startup()
    }

    /// Turns starting at login on or off (from the settings window), and
    /// updates the tray's check to match.
    pub fn set_run_on_startup(&self, on: bool) {
        #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
        if run_on_startup().is_some_and(|now| now != on)
            && let Some(tray) = &self.tray
        {
            toggle_run_on_startup(tray);
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        let _ = on;
    }

    /// Sets the tray's "Click-through" check.
    pub fn show_click_through(&self, on: bool) {
        #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
        if let Some(tray) = &self.tray {
            tray.set_click_through(on);
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        let _ = on;
    }

    /// Sets the tray's "Snap to edges" check.
    pub fn show_snapping(&self, on: bool) {
        #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
        if let Some(tray) = &self.tray {
            tray.set_snapping(on);
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        let _ = on;
    }

    /// Moves the tray's "Mode" check to `mode`.
    pub fn show_mode(&self, mode: OverlayMode) {
        #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
        if let Some(tray) = &self.tray {
            tray.set_mode(mode);
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        let _ = mode;
    }

    /// Moves the tray's "Colours" check to `mode`.
    pub fn show_colours(&self, mode: ColourMode) {
        #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
        if let Some(tray) = &self.tray {
            tray.set_colours(mode);
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        let _ = mode;
    }

    /// Moves the tray's "Lines on screen" check to `lines`.
    pub fn show_lines_on_screen(&self, lines: LinesOnScreen) {
        #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
        if let Some(tray) = &self.tray {
            tray.set_lines_on_screen(lines);
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        let _ = lines;
    }

    /// Moves the tray's "Lyrics sources" check to `order`.
    pub fn show_provider_order(&self, order: ProviderOrder) {
        #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
        if let Some(tray) = &self.tray {
            tray.set_provider_order(order);
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        let _ = order;
    }

    /// Shows the playing song's timing offset in the tray.
    pub fn show_lyrics_offset(&self, offset_ms: i64) {
        #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
        if let Some(tray) = &self.tray {
            tray.set_lyrics_offset(offset_ms);
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        let _ = offset_ms;
    }

    /// Refreshes the tray's source list and check mark.
    pub fn show_sources(&self, sources: &[MediaSource], selected: Option<&str>) {
        show_sources(self.tray.as_ref(), sources, selected);
    }
}

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
fn create_tray(choices: MenuChoices) -> Option<TrayHandle> {
    // This is the only way to quit, so failing to create it is worth shouting
    // about.
    match Tray::new(run_on_startup(), choices) {
        Ok(tray) => Some(tray),
        Err(e) => {
            crate::log!("could not create tray icon — no way to quit from the UI: {e}");
            None
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn create_tray(_choices: MenuChoices) -> Option<TrayHandle> {
    None
}

/// Whether Lyra starts at login, for the tray's check; `None` where the
/// tray doesn't offer the setting.
#[cfg(target_os = "windows")]
fn run_on_startup() -> Option<bool> {
    match crate::startup::is_enabled() {
        Ok(enabled) => Some(enabled),
        Err(e) => {
            crate::log!("could not read run-on-startup state, showing it as off: {e}");
            Some(false)
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run_on_startup() -> Option<bool> {
    None
}

/// Flips "Run on startup" and updates the tray's check to match.
#[cfg(target_os = "windows")]
fn toggle_run_on_startup(tray: &Tray) {
    match crate::startup::toggle() {
        Ok(enabled) => {
            tray.set_startup_checked(enabled);
            crate::log!("run on startup {}", if enabled { "enabled" } else { "disabled" });
        }
        Err(e) => crate::log!("could not toggle run on startup: {e}"),
    }
}

/// Never called: the item only exists on Windows.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn toggle_run_on_startup(_tray: &Tray) {}

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
fn tray_requests(tray: Option<&TrayHandle>) -> SystemRequests {
    let mut requests = SystemRequests::default();
    for command in tray.map(Tray::poll).unwrap_or_default() {
        match command {
            TrayCommand::ToggleRunOnStartup => {
                if let Some(tray) = tray {
                    toggle_run_on_startup(tray);
                }
            }
            TrayCommand::Quit => requests.quit = true,
            TrayCommand::ToggleVisibility => requests.toggle_overlay = !requests.toggle_overlay,
            TrayCommand::ToggleMiniPlayer => {
                requests.toggle_mini_player = !requests.toggle_mini_player;
            }
            TrayCommand::SelectSource(id) => requests.select_source = Some(id),
            TrayCommand::LyricsTiming(change) => requests.lyrics_timing.push(change),
            TrayCommand::LyricsOrder(order) => requests.lyrics_order = Some(order),
            TrayCommand::LoadLyricsFile => requests.load_lyrics_file = true,
            TrayCommand::SearchLyrics => requests.search_lyrics = true,
            TrayCommand::Karaoke(mode) => requests.karaoke = Some(mode),
            TrayCommand::Colours(mode) => requests.colours = Some(mode),
            TrayCommand::Mode(mode) => requests.mode = Some(mode),
            TrayCommand::ToggleSnapping => requests.toggle_snapping = true,
            TrayCommand::ToggleClickThrough => requests.toggle_click_through = true,
            TrayCommand::OpenSettings => requests.open_settings = true,
            TrayCommand::LinesOnScreen(lines) => requests.lines_on_screen = Some(lines),
        }
    }
    requests
}

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
fn show_sources(tray: Option<&TrayHandle>, sources: &[MediaSource], selected: Option<&str>) {
    if let Some(tray) = tray {
        tray.set_sources(sources, selected);
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn show_sources(_tray: Option<&TrayHandle>, _sources: &[MediaSource], _selected: Option<&str>) {}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn tray_requests(_tray: Option<&TrayHandle>) -> SystemRequests {
    SystemRequests::default()
}

/// Ctrl-Z (SIGTSTP) merely suspends the process — normal job-control
/// behaviour, not a hang, and `fg`/SIGCONT resumes it fine. But nothing
/// otherwise installs a SIGINT/SIGTERM handler, so Ctrl-C or a bare `kill`
/// hard-kills the process mid-event-loop instead of going through the same
/// quit path as the tray's "Quit Lyra". `quit_event_loop()` is documented as
/// callable from any thread, so this runs straight from the watcher thread
/// rather than bouncing through `invoke_from_event_loop`.
#[cfg(unix)]
pub fn install_signal_handler() {
    use signal_hook::consts::{SIGINT, SIGTERM};
    use signal_hook::iterator::Signals;

    let mut signals = match Signals::new([SIGINT, SIGTERM]) {
        Ok(signals) => signals,
        Err(e) => {
            crate::log!("could not install signal handler: {e}");
            return;
        }
    };
    std::thread::spawn(move || {
        if let Some(signal) = signals.forever().next() {
            crate::log!("received signal {signal}, quitting");
            slint::quit_event_loop().ok();
        }
    });
}

#[cfg(not(unix))]
pub fn install_signal_handler() {}
