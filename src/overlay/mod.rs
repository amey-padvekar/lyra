use std::cell::Cell;
use std::rc::Rc;
#[cfg(target_os = "macos")]
use std::time::Duration;

use crate::media::MediaCommand;
use crate::settings::{OverlayMode, SettingsStore, WindowGeometry};

slint::include_modules!();

mod geometry;
mod mini;
mod presenter;
mod screen;
mod search;
mod settings_window;
mod theme;

pub use mini::{
    MiniPlayerPresenter, MiniPlayerWindow, is_visible as mini_player_is_visible,
    set_visible as set_mini_player_visible,
};
pub use presenter::OverlayPresenter;
pub use screen::BLUR_SUPPORTED;

/// Turns background blur on or off for any of our windows.
pub fn set_window_blur(window: &slint::Window, on: bool) {
    screen::set_blur(window, on);
}
pub use search::LyricsSearchWindow;
pub use settings_window::{SettingChange, SettingsView, SettingsWindowHandle};

/// Grows (or, negative, shrinks) the card's height, e.g. when the number of
/// lyric lines on screen changes. The geometry watcher saves the new size.
pub fn grow_overlay_height(weak: &slint::Weak<MainWindow>, dy: f32) {
    if let Some(ui) = weak.upgrade() {
        geometry::grow_height(ui.window(), dy);
    }
}

/// `mode` in `MainWindow` (main.slint).
fn mode_index(mode: OverlayMode) -> i32 {
    match mode {
        OverlayMode::Compact => 0,
        OverlayMode::Expanded => 1,
        OverlayMode::Artwork => 2,
    }
}

fn slot_for(mode: OverlayMode) -> geometry::GeometrySlot {
    match mode {
        OverlayMode::Compact => |s| &mut s.compact_window,
        OverlayMode::Expanded => |s| &mut s.window,
        OverlayMode::Artwork => |s| &mut s.artwork_window,
    }
}

pub struct OverlayWindow {
    window: MainWindow,
    /// Saves the card's geometry into the current mode's slot.
    geometry_watcher: geometry::GeometryWatch,
    /// Steps the window through a mode change's resize, or a snap.
    morph_timer: Rc<slint::Timer>,
    /// Whether a drag that ends near a screen edge snaps to it.
    snapping: Rc<Cell<bool>>,
    /// Moves the card back on screen when monitors change.
    _screen_watcher: slint::Timer,
}

impl OverlayWindow {
    /// `restored` is the last saved geometry (from settings); `store` is where
    /// geometry changes get written back. Without a store the window still
    /// works, it just won't remember where it was.
    pub fn new(
        mode: OverlayMode,
        restored: Option<WindowGeometry>,
        store: Option<SettingsStore>,
    ) -> Result<Self, slint::PlatformError> {
        let window = MainWindow::new()?;
        window.set_mode(mode_index(mode));
        match restored {
            Some(_) => geometry::restore(window.window(), restored),
            // The expanded card has always opened at its preferred size;
            // the other modes need theirs set.
            None if mode != OverlayMode::Expanded => {
                let (width, height) = mode.default_size();
                window.window().set_size(slint::LogicalSize::new(width, height));
            }
            None => {}
        }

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

        let watcher = geometry::watch(window.as_weak(), restored, store, slot_for(mode));

        let morph_timer = Rc::new(slint::Timer::default());
        let snapping = Rc::new(Cell::new(true));
        {
            let weak = window.as_weak();
            let timer = morph_timer.clone();
            let snapping = snapping.clone();
            window.on_drag_ended(move || geometry::snap_after_drag(&weak, snapping.get(), &timer));
        }
        let screen_watcher = geometry::watch_screens(window.as_weak(), morph_timer.clone());

        Ok(Self {
            window,
            geometry_watcher: watcher,
            morph_timer,
            snapping,
            _screen_watcher: screen_watcher,
        })
    }

    /// Click-through: the window stops taking the mouse (it all goes to the
    /// window behind), and the card shows it's locked. `unlock_hint` says
    /// how to undo it.
    pub fn set_click_through(&self, on: bool, unlock_hint: &str) {
        use slint::winit_030::WinitWindowAccessor;
        let applied = self
            .window
            .window()
            .with_winit_window(|winit| winit.set_cursor_hittest(!on))
            .map(|result| result.map_err(|e| e.to_string()));
        match applied {
            Some(Ok(())) => {}
            Some(Err(e)) => crate::log!("click-through not available here: {e}"),
            None => crate::log!("click-through: the window isn't ready yet"),
        }
        self.window.set_unlock_hint(unlock_hint.into());
        self.window.set_locked(on);
    }

    /// The switch for snapping to screen edges, to flip from the frame loop.
    pub fn snapping(&self) -> Rc<Cell<bool>> {
        self.snapping.clone()
    }

    /// Switches the card's layout, morphing the window to the new mode's
    /// remembered geometry (`saved`), or to its default size centred on the
    /// card. The layouts cross-fade in `main.slint` meanwhile.
    pub fn set_mode(&self, mode: OverlayMode, saved: Option<WindowGeometry>) {
        let target = saved.unwrap_or_else(|| {
            let (width, height) = mode.default_size();
            geometry::centred_on(geometry::current(self.window.window()), width, height)
        });
        let target = screen::keep_inside(target, &screen::screens(self.window.window()));
        self.window.set_mode(mode_index(mode));
        geometry::morph(self.window.as_weak(), target, &self.morph_timer);
        self.geometry_watcher.retarget(slot_for(mode), saved);
    }

    /// The "Load .lrc file" button under a lyrics notice.
    pub fn on_load_lyrics_file(&self, handler: impl Fn() + 'static) {
        self.window.on_load_lyrics_file(handler);
    }

    /// A mode picked on the card itself (compact mode's expand button).
    pub fn on_switch_mode(&self, handler: impl Fn(OverlayMode) + 'static) {
        self.window.on_switch_mode(move |index| {
            if let Some(mode) = usize::try_from(index).ok().and_then(|i| OverlayMode::ALL.get(i)) {
                handler(*mode);
            }
        });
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
