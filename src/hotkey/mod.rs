use std::str::FromStr;

use anyhow::Context;
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::settings::DEFAULT_TOGGLE_HOTKEY;

/// Must be constructed on the same thread that runs the UI event loop, and
/// kept alive for the app's lifetime: `GlobalHotKeyManager` creates a hidden
/// window that only receives `WM_HOTKEY` messages while that thread's message
/// loop is being pumped, and dropping it destroys that window (unregistering
/// the hotkey).
pub struct HotkeyManager {
    _manager: GlobalHotKeyManager,
    toggle_id: u32,
}

impl HotkeyManager {
    /// `toggle` is an accelerator string such as `"Ctrl+Shift+L"` (see
    /// `global-hotkey`'s `HotKey::from_str`). An unparseable binding falls back
    /// to the default rather than leaving the user with no toggle at all.
    pub fn new(toggle: &str) -> anyhow::Result<Self> {
        let manager = GlobalHotKeyManager::new()?;
        let toggle = parse_or_default(toggle)?;
        manager.register(toggle)?;

        Ok(Self {
            _manager: manager,
            toggle_id: toggle.id,
        })
    }

    /// Non-blocking. Returns `true` if the toggle hotkey was pressed since the
    /// last call.
    pub fn poll_toggle(&self) -> bool {
        let mut toggled = false;
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if event.id == self.toggle_id && event.state == HotKeyState::Pressed {
                toggled = true;
            }
        }
        toggled
    }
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
