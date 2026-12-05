//! The mini-player: a compact always-on-top bar with track info, the current
//! lyric, transport, progress and (where the player supports it) scroll-to-change volume. Hidden until toggled
//! from the tray or a hotkey; remembers its own position separately from the
//! lyrics card.

use std::cell::Cell;
use std::rc::Rc;

use slint::ComponentHandle;

use super::presenter::format_mmss;
use super::{MiniPlayer, geometry, screen, theme};
use crate::hotkey::VOLUME_STEP;
use crate::media::MediaCommand;
use crate::playback::PlaybackState;
use crate::settings::{AppearanceSettings, ColourMode, SettingsStore, WindowGeometry};

/// First-run geometry (logical px), matching `preferred-width`/`-height` in
/// `main.slint`. `ensure_on_screen` corrects the position if it's off-screen.
const DEFAULT_GEOMETRY: WindowGeometry = WindowGeometry {
    x: 120.0,
    y: 120.0,
    width: 400.0,
    height: 76.0,
};

pub struct MiniPlayerWindow {
    window: MiniPlayer,
    _geometry_watcher: geometry::GeometryWatch,
    snapping: Rc<Cell<bool>>,
    _screen_watcher: slint::Timer,
}

impl MiniPlayerWindow {
    pub fn new(
        restored: Option<WindowGeometry>,
        store: Option<SettingsStore>,
    ) -> Result<Self, slint::PlatformError> {
        let window = MiniPlayer::new()?;
        // With nothing saved the backend opens the window at its *minimum*
        // size, which squeezes the title column; start from the intended one.
        geometry::restore(window.window(), Some(restored.unwrap_or(DEFAULT_GEOMETRY)));

        let weak = window.as_weak();
        window.on_drag_window(move |dx, dy| {
            if let Some(window) = weak.upgrade() {
                geometry::drag_by(window.window(), dx, dy);
            }
        });

        let weak = window.as_weak();
        window.on_dismiss(move || {
            if let Some(window) = weak.upgrade()
                && let Err(e) = window.window().hide()
            {
                crate::log!("could not hide mini-player: {e}");
            }
        });

        let watcher = geometry::watch(window.as_weak(), restored, store, |s| {
            &mut s.mini_player_window
        });

        let morph_timer = Rc::new(slint::Timer::default());
        let snapping = Rc::new(Cell::new(true));
        {
            let weak = window.as_weak();
            let timer = morph_timer.clone();
            let snapping = snapping.clone();
            window.on_drag_ended(move || geometry::snap_after_drag(&weak, snapping.get(), &timer));
        }
        let screen_watcher = geometry::watch_screens(window.as_weak(), morph_timer);

        Ok(Self {
            window,
            _geometry_watcher: watcher,
            snapping,
            _screen_watcher: screen_watcher,
        })
    }

    /// The switch for snapping to screen edges, to flip from the frame loop.
    pub fn snapping(&self) -> Rc<Cell<bool>> {
        self.snapping.clone()
    }

    pub fn as_weak(&self) -> slint::Weak<MiniPlayer> {
        self.window.as_weak()
    }

    /// Transport and volume buttons, routed through one handler.
    pub fn on_media_command(&self, handler: impl Fn(MediaCommand) + 'static) {
        let handler = Rc::new(handler);
        let bind = |command: MediaCommand| {
            let handler = handler.clone();
            move || handler(command)
        };
        self.window
            .on_toggle_play_pause(bind(MediaCommand::TogglePlayPause));
        self.window.on_skip_next(bind(MediaCommand::Next));
        self.window.on_skip_previous(bind(MediaCommand::Previous));
        self.window.on_volume_up(bind(MediaCommand::AdjustVolume {
            delta_percent: VOLUME_STEP,
        }));
        self.window.on_volume_down(bind(MediaCommand::AdjustVolume {
            delta_percent: -VOLUME_STEP,
        }));
    }

    /// Same contract as the overlay's: a 0.0–1.0 fraction of the track.
    pub fn on_seek(&self, handler: impl Fn(f32) + 'static) {
        self.window.on_seek(handler);
    }

    /// The expand button: the caller decides what "expand" means (show the
    /// lyrics card, hide this).
    pub fn on_expand(&self, handler: impl Fn() + 'static) {
        self.window.on_expand(handler);
    }
}

/// Shows or hides a mini-player by weak handle, so callers on the frame loop
/// don't need to hold the window itself.
pub fn set_visible(weak: &slint::Weak<MiniPlayer>, visible: bool) {
    let Some(window) = weak.upgrade() else {
        return;
    };
    let result = if visible {
        window.window().show()
    } else {
        window.window().hide()
    };
    match result {
        // As for the card: after `show()`, so the position is real. On macOS
        // this also applies the Spaces/level setup to the newly shown window.
        Ok(()) if visible => screen::ensure_on_screen(window.window()),
        Ok(()) => {}
        Err(e) => crate::log!("could not toggle mini-player: {e}"),
    }
}

pub fn is_visible(weak: &slint::Weak<MiniPlayer>) -> bool {
    weak.upgrade().is_some_and(|window| window.window().is_visible())
}

/// Draws a `PlaybackState` onto the mini-player. Skips all work while the
/// window is hidden — it is closed most of the time.
pub struct MiniPlayerPresenter {
    weak: slint::Weak<MiniPlayer>,
    shown: Option<PlaybackState>,
    look: AppearanceSettings,
}

impl MiniPlayerPresenter {
    pub fn new(weak: slint::Weak<MiniPlayer>) -> Self {
        Self {
            weak,
            shown: None,
            look: AppearanceSettings::default(),
        }
    }

    /// Colours, highlight and opacity; applied on the next frame.
    pub fn set_look(&mut self, look: &AppearanceSettings) {
        self.look = look.clone();
        // Forget what was drawn so the next frame rewrites everything.
        self.shown = None;
    }

    pub fn render(&mut self, state: &PlaybackState) {
        let Some(ui) = self.weak.upgrade() else {
            return;
        };
        if !ui.window().is_visible() {
            // Forget what was drawn so everything is rewritten on next show.
            self.shown = None;
            return;
        }

        // Freshly shown: write every field, whatever the UI held before.
        let first = self.shown.is_none();
        let shown = self.shown.get_or_insert_with(PlaybackState::default);
        if first || shown.title != state.title {
            ui.set_track_title(state.title.as_str().into());
            ui.set_track_initial(track_initial(&state.title).into());
        }
        if first || shown.artist != state.artist {
            ui.set_track_artist(state.artist.as_str().into());
        }
        if first || shown.artwork != state.artwork {
            let artwork = state.artwork.as_deref();
            ui.set_has_artwork(artwork.is_some());
            ui.set_artwork(theme::image_of(artwork));
            theme::apply(&ui, theme::palette_for(artwork, &self.look), self.look.card_opacity, self.look.colours == ColourMode::Light);
            ui.set_font_family(self.look.font.family().into());
        }
        if first || shown.source != state.source {
            ui.set_source_label(state.source.as_deref().unwrap_or_default().into());
        }
        if first || shown.volume != state.volume {
            ui.set_has_volume(state.volume.is_some());
            ui.set_volume_label(
                state
                    .volume
                    .map(|v| format!("{}%", (v * 100.0).round() as u32))
                    .unwrap_or_default()
                    .into(),
            );
        }
        if first || shown.notice != state.notice {
            ui.set_status(state.notice.as_str().into());
        }
        if first || shown.line != state.line {
            // Unsynced lyrics are the whole song in one line; show the note.
            let line = if super::presenter::is_unsynced(&state.line) { "" } else { &state.line };
            ui.set_current_line(line.into());
        }
        ui.set_is_playing(state.is_playing);
        ui.set_can_play_pause(state.can_play_pause);
        ui.set_can_next(state.can_next);
        ui.set_can_previous(state.can_previous);
        ui.set_can_seek(state.can_seek);

        let progress = if state.duration_ms > 0 {
            (state.position_ms as f32 / state.duration_ms as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        ui.set_progress(progress);
        ui.set_elapsed_label(format_mmss(state.position_ms).into());
        ui.set_total_label(format_mmss(state.duration_ms).into());

        shown.clone_from(state);
    }
}

/// The artwork tile's letter: first alphanumeric character of the title,
/// upper-cased, or a note when there is none. Skips the Hangul fillers, which
/// Unicode classes as letters but which render as nothing — some uploads use
/// one as a deliberately "blank" title.
fn track_initial(title: &str) -> String {
    const INVISIBLE_LETTERS: [char; 4] = ['\u{115F}', '\u{1160}', '\u{3164}', '\u{FFA0}'];
    title
        .chars()
        .find(|c| c.is_alphanumeric() && !INVISIBLE_LETTERS.contains(c))
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "♪".to_string())
}

#[cfg(test)]
mod tests {
    use super::track_initial;

    #[test]
    fn initials() {
        assert_eq!(track_initial("counting stars"), "C");
        assert_eq!(track_initial("(Untitled) 2"), "U");
        assert_eq!(track_initial("  "), "♪");
        assert_eq!(track_initial("ß"), "SS");
        assert_eq!(track_initial("\u{3164}"), "♪");
    }
}
