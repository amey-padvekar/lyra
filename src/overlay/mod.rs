use std::rc::Rc;
#[cfg(target_os = "macos")]
use std::time::Duration;

use crate::media::MediaCommand;
use crate::settings::{SettingsStore, WindowGeometry};

slint::include_modules!();

mod geometry;
mod mini;
mod presenter;
mod screen;
mod search;
mod theme;

pub use mini::{
    MiniPlayerPresenter, MiniPlayerWindow, is_visible as mini_player_is_visible,
    set_visible as set_mini_player_visible,
};
pub use presenter::OverlayPresenter;
pub use search::LyricsSearchWindow;

/// Grows (or, negative, shrinks) the card's height, e.g. when the number of
/// lyric lines on screen changes. The geometry watcher saves the new size.
pub fn grow_overlay_height(weak: &slint::Weak<MainWindow>, dy: f32) {
    if let Some(ui) = weak.upgrade() {
        geometry::grow_height(ui.window(), dy);
    }
}

pub struct OverlayWindow {
    window: MainWindow,
    /// Held purely to keep it alive — a dropped `Timer` stops firing.
    _geometry_watcher: slint::Timer,
}

impl OverlayWindow {
    /// `restored` is the last saved geometry (from settings); `store` is where
    /// geometry changes get written back. Without a store the window still
    /// works, it just won't remember where it was.
    pub fn new(
        restored: Option<WindowGeometry>,
        store: Option<SettingsStore>,
    ) -> Result<Self, slint::PlatformError> {
        let window = MainWindow::new()?;
        geometry::restore(window.window(), restored);

        let weak = window.as_weak();
        window.on_drag_window(move |dx, dy| {
            if let Some(window) = weak.upgrade() {
                geometry::drag_by(window.window(), dx, dy);
            }
        });

        // Close hides the overlay so the tray/menu-bar icon can bring it back.
        let weak = window.as_weak();
        window.on_hide_overlay(move || {
            let Some(window) = weak.upgrade() else {
                return;
            };
            if let Err(e) = window.window().hide() {
                crate::log!("could not hide overlay from close button: {e}");
            }
        });

        let watcher = geometry::watch(window.as_weak(), restored, store, |s| &mut s.window);

        Ok(Self {
            window,
            _geometry_watcher: watcher,
        })
    }

    /// The "Load .lrc file" button under a lyrics notice.
    pub fn on_load_lyrics_file(&self, handler: impl Fn() + 'static) {
        self.window.on_load_lyrics_file(handler);
    }

    /// The "Search lyrics" button under a lyrics notice.
    pub fn on_search_lyrics(&self, handler: impl Fn() + 'static) {
        self.window.on_search_lyrics(handler);
    }

    /// The card's "switch to mini-player" button: the caller decides what
    /// that means (show the mini-player, hide this).
    pub fn on_show_mini_player(&self, handler: impl Fn() + 'static) {
        self.window.on_show_mini_player(handler);
    }

    pub fn as_weak(&self) -> slint::Weak<MainWindow> {
        self.window.as_weak()
    }

    /// Routes all three transport buttons through one handler. `Rc` rather
    /// than cloning the closure: Slint callbacks each need their own owner,
    /// and these all run on the UI thread so no synchronisation is needed.
    pub fn on_media_command(&self, handler: impl Fn(MediaCommand) + 'static) {
        let handler = Rc::new(handler);

        let toggle = handler.clone();
        self.window
            .on_toggle_play_pause(move || toggle(MediaCommand::TogglePlayPause));

        let next = handler.clone();
        self.window.on_skip_next(move || next(MediaCommand::Next));

        let previous = handler.clone();
        self.window
            .on_skip_previous(move || previous(MediaCommand::Previous));
    }

    /// The progress bar reports a 0.0-1.0 fraction of the track rather than a
    /// position: turning it into milliseconds needs the duration, which lives
    /// with the playback controller.
    pub fn on_seek(&self, handler: impl Fn(f32) + 'static) {
        self.window.on_seek(handler);
    }

    /// Not `self.window.run()` — that convenience method is `show()` +
    /// `run_event_loop()` + `hide()`, and `run_event_loop()` quits the whole
    /// event loop the moment the last window becomes invisible. Since the
    /// hotkey toggle hides this window (and the mini-player may be closed
    /// too), that would silently end the loop — and the process.
    /// `run_event_loop_until_quit()` keeps running regardless of visibility,
    /// until something calls `slint::quit_event_loop()`.
    pub fn run(&self) -> Result<(), slint::PlatformError> {
        self.window.show()?;
        // After `show()`, not before: the window has to be realised for its
        // reported position to mean anything.
        screen::ensure_on_screen(self.window.window());
        #[cfg(target_os = "macos")]
        {
            // On macOS the NSWindow list can still be empty right after `show`;
            // retry once from the event loop after realization. `orderFrontRegardless`
            // is called only here — not on the initial pass — so it fires exactly once.
            slint::Timer::single_shot(Duration::from_millis(150), move || {
                screen::finalize_macos_window();
            });
        }
        slint::run_event_loop_until_quit()
    }
}
