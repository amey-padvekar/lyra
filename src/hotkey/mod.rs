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
}

/// Must be constructed on the same thread that runs the UI event loop, and
/// kept alive for the app's lifetime: `GlobalHotKeyManager` creates a hidden
/// window that only receives `WM_HOTKEY` messages while that thread's message
/// loop is being pumped, and dropping it destroys that window (unregistering
/// the hotkeys).
pub struct HotkeyManager {
    _manager: GlobalHotKeyManager,
    bindings: Vec<(u32, HotkeyAction)>,
}

impl HotkeyManager {
    /// The overlay toggle is always registered — an unparseable binding falls
    /// back to the default rather than leaving the user with no way to bring
    /// the card back. Transport bindings are optional: empty means disabled,
    /// and one that fails (bad syntax, or already owned by another app) is
    /// logged and skipped without affecting the others.
    pub fn new(settings: &HotkeySettings) -> anyhow::Result<Self> {
        let manager = GlobalHotKeyManager::new()?;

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
                Err(e) => crate::log!("hotkey {toggle_mini:?} for mini-player not registered: {e}"),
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
                Err(e) => crate::log!("hotkey {accelerator:?} for {action:?} not registered: {e}"),
            }
        }

        Ok(Self {
            _manager: manager,
            bindings,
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
