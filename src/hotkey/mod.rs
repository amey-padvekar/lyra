use std::str::FromStr;

use anyhow::Context;
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::media::MediaCommand;
use crate::playback::OffsetChange;
use crate::settings::{DEFAULT_TOGGLE_HOTKEY, HotkeySettings};

/// Percentage points per volume hotkey press.
pub const VOLUME_STEP: i8 = 5;

/// What a registered global hotkey asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyAction {
    ToggleOverlay,
    ToggleMiniPlayer,
    Media(MediaCommand),
    LyricsTiming(OffsetChange),
    CycleMode,
    ToggleClickThrough,
}

/// Must be constructed on the same thread that runs the UI event loop, and
/// kept alive for the app's lifetime: `GlobalHotKeyManager` creates a hidden
/// window that only receives `WM_HOTKEY` messages while that thread's message
/// loop is being pumped, and dropping it destroys that window (unregistering
/// the hotkeys).
pub struct HotkeyManager {
    _manager: GlobalHotKeyManager,
    bindings: Vec<(u32, HotkeyAction)>,
    /// Bindings that are set but couldn't be registered (bad syntax, or
    /// already owned by another app).
    failed: Vec<String>,
}

impl HotkeyManager {
    /// The overlay toggle is always registered — an unparseable binding falls
    /// back to the default rather than leaving the user with no way to bring
    /// the card back. Transport bindings are optional: empty means disabled,
    /// and one that fails (bad syntax, or already owned by another app) is
    /// logged and skipped without affecting the others.
    pub fn new(settings: &HotkeySettings) -> anyhow::Result<Self> {
        let manager = GlobalHotKeyManager::new()?;
        let mut failed = Vec::new();

        let toggle = parse_or_default(&settings.toggle_overlay)?;
        manager.register(toggle)?;
        let mut bindings = vec![(toggle.id, HotkeyAction::ToggleOverlay)];

        let toggle_mini = settings.toggle_mini_player.trim();
        if !toggle_mini.is_empty() {
            match HotKey::from_str(toggle_mini)
                .map_err(anyhow::Error::from)
                .and_then(|hotkey| {
                    manager.register(hotkey)?;
                    Ok(hotkey)
                }) {
                Ok(hotkey) => bindings.push((hotkey.id, HotkeyAction::ToggleMiniPlayer)),
                Err(e) => {
                    crate::log!("hotkey {toggle_mini:?} for mini-player not registered: {e}");
                    failed.push(toggle_mini.to_string());
                }
            }
        }

        let optional = [
            (&settings.play_pause, HotkeyAction::Media(MediaCommand::TogglePlayPause)),
            (&settings.next, HotkeyAction::Media(MediaCommand::Next)),
            (&settings.previous, HotkeyAction::Media(MediaCommand::Previous)),
            (
                &settings.volume_up,
                HotkeyAction::Media(MediaCommand::AdjustVolume { delta_percent: VOLUME_STEP }),
            ),
            (
                &settings.volume_down,
                HotkeyAction::Media(MediaCommand::AdjustVolume { delta_percent: -VOLUME_STEP }),
            ),
            (&settings.lyrics_earlier, HotkeyAction::LyricsTiming(OffsetChange::Earlier)),
            (&settings.lyrics_later, HotkeyAction::LyricsTiming(OffsetChange::Later)),
            (&settings.cycle_mode, HotkeyAction::CycleMode),
            (&settings.toggle_click_through, HotkeyAction::ToggleClickThrough),
        ];
        for (accelerator, action) in optional {
            let accelerator = accelerator.trim();
            if accelerator.is_empty() {
                continue;
            }
            let registered = HotKey::from_str(accelerator)
                .map_err(anyhow::Error::from)
                .and_then(|hotkey| {
                    manager.register(hotkey)?;
                    Ok(hotkey)
                });
            match registered {
                Ok(hotkey) => bindings.push((hotkey.id, action)),
                Err(e) => {
                    crate::log!("hotkey {accelerator:?} for {action:?} not registered: {e}");
                    failed.push(accelerator.to_string());
                }
            }
        }

        Ok(Self {
            _manager: manager,
            bindings,
            failed,
        })
    }

    /// Non-blocking. Every action whose hotkey was pressed since the last
    /// call, in press order.
    pub fn poll(&self) -> Vec<HotkeyAction> {
        let mut actions = Vec::new();
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if event.state != HotKeyState::Pressed {
                continue;
            }
            if let Some(&(_, action)) = self.bindings.iter().find(|(id, _)| *id == event.id) {
                actions.push(action);
            }
        }
        actions
    }
}

impl HotkeyManager {
    /// Bindings that are set but couldn't be registered.
    pub fn failed(&self) -> &[String] {
        &self.failed
    }
}

/// A key press, as the settings window's recorder saw it: Slint's key text
/// and which modifiers were held. On macOS Slint reports Command as
/// `control` and Control as `meta`.
#[derive(Clone, Debug, Default)]
pub struct KeyPress {
    pub text: String,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

/// A key press as a `global-hotkey` accelerator ("Ctrl+Shift+L"), or why it
/// can't be one. Needs at least one modifier, except for F-keys.
pub fn accelerator(press: &KeyPress) -> Result<String, &'static str> {
    let key = key_name(&press.text).ok_or(
        "That key can't be a shortcut here. Try a letter, digit, arrow or F-key (on a Mac, without Option changing the letter).",
    )?;
    let (command, control) = if cfg!(target_os = "macos") {
        (press.control, press.meta)
    } else {
        (false, press.control)
    };
    let mut parts: Vec<&str> = Vec::new();
    if command {
        parts.push("Cmd");
    }
    if control {
        parts.push("Ctrl");
    }
    if press.alt {
        parts.push("Alt");
    }
    if press.shift {
        parts.push("Shift");
    }
    if press.meta && !cfg!(target_os = "macos") {
        parts.push("Super");
    }
    let function_key = key.len() > 1 && key.starts_with('F') && key[1..].chars().all(|c| c.is_ascii_digit());
    if parts.is_empty() && !function_key {
        return Err("Hold Ctrl, Alt, Shift (or Cmd on a Mac) with the key, so it doesn't fire while you type.");
    }
    parts.push(&key);
    let joined = parts.join("+");
    HotKey::from_str(&joined).map_err(|_| "That combination isn't one Lyra can register.")?;
    Ok(joined)
}

/// `global-hotkey`'s name for the key Slint reported as `text`.
fn key_name(text: &str) -> Option<String> {
    let mut chars = text.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    Some(match c {
        'a'..='z' | 'A'..='Z' | '0'..='9' => c.to_ascii_uppercase().to_string(),
        // Ctrl+letter can arrive as the control character.
        '\u{1}'..='\u{1a}' if c != '\t' && c != '\n' && c != '\r' && c != '\u{8}' => {
            char::from(b'A' + (c as u8 - 1)).to_string()
        }
        ' ' => "Space".into(),
        '\u{f700}' => "Up".into(),
        '\u{f701}' => "Down".into(),
        '\u{f702}' => "Left".into(),
        '\u{f703}' => "Right".into(),
        '\u{f704}'..='\u{f70f}' => format!("F{}", c as u32 - 0xf704 + 1),
        '\u{f729}' => "Home".into(),
        '\u{f72b}' => "End".into(),
        '\u{f72c}' => "PageUp".into(),
        '\u{f72d}' => "PageDown".into(),
        ',' => "Comma".into(),
        '.' => "Period".into(),
        '/' => "Slash".into(),
        ';' => "Semicolon".into(),
        '-' => "Minus".into(),
        '=' => "Equal".into(),
        '[' => "BracketLeft".into(),
        ']' => "BracketRight".into(),
        _ => return None,
    })
}

fn parse_or_default(accelerator: &str) -> anyhow::Result<HotKey> {
    match HotKey::from_str(accelerator) {
        Ok(hotkey) => Ok(hotkey),
        Err(e) => {
            crate::log!(
                "invalid hotkey {accelerator:?} ({e}), falling back to {DEFAULT_TOGGLE_HOTKEY}"
            );
            HotKey::from_str(DEFAULT_TOGGLE_HOTKEY)
                .context("default toggle hotkey failed to parse")
        }
    }
}

#[cfg(test)]
mod tests {
    use global_hotkey::hotkey::{Code, Modifiers};

    use super::*;

    fn press(text: &str, control: bool, alt: bool, shift: bool, meta: bool) -> KeyPress {
        KeyPress { text: text.into(), control, alt, shift, meta }
    }

    #[test]
    fn key_presses_become_accelerators() {
        let ctrl = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
        assert_eq!(accelerator(&press("l", true, false, true, false)), Ok(format!("{ctrl}+Shift+L")));
        assert_eq!(accelerator(&press("\u{c}", true, false, false, false)), Ok(format!("{ctrl}+L")));
        assert_eq!(accelerator(&press("\u{f702}", false, true, false, false)), Ok("Alt+Left".into()));
        assert_eq!(accelerator(&press("\u{f70b}", false, false, false, false)), Ok("F8".into()));
        assert_eq!(accelerator(&press(" ", true, false, true, false)), Ok(format!("{ctrl}+Shift+Space")));
    }

    #[test]
    fn unusable_presses_are_refused() {
        // No modifier.
        assert!(accelerator(&press("k", false, false, false, false)).is_err());
        // Option changed the letter on a Mac.
        assert!(accelerator(&press("¬", false, true, false, false)).is_err());
        assert!(accelerator(&press("", true, false, false, false)).is_err());
    }

    #[test]
    fn default_matches_previous_hardcoded_binding() {
        let expected = HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyL);
        assert_eq!(parse_or_default(DEFAULT_TOGGLE_HOTKEY).unwrap(), expected);
    }

    #[test]
    fn invalid_binding_falls_back_to_default() {
        let expected = HotKey::from_str(DEFAULT_TOGGLE_HOTKEY).unwrap();
        assert_eq!(parse_or_default("Ctrl+Nonsense").unwrap(), expected);
    }
}
