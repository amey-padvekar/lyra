use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use crate::media::MediaCommand;
use crate::settings::{SettingsStore, WindowGeometry};

slint::include_modules!();

mod presenter;
mod screen;

pub use presenter::OverlayPresenter;

/// How often the geometry watcher samples the window.
const GEOMETRY_POLL: Duration = Duration::from_millis(250);
/// Consecutive unchanged samples before a write. Dragging and resizing both
/// emit a continuous stream of geometry changes, so waiting for it to settle
/// turns a whole gesture into one write instead of one per frame.
const SETTLE_SAMPLES: u32 = 2;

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

        if let Some(geometry) = restored {
            window
                .window()
                .set_position(slint::LogicalPosition::new(geometry.x, geometry.y));
            window
                .window()
                .set_size(slint::LogicalSize::new(geometry.width, geometry.height));
        }

        let weak = window.as_weak();
        window.on_drag_window(move |dx, dy| {
            let Some(window) = weak.upgrade() else {
                return;
            };
            // `dx`/`dy` arrive as Slint `length`, i.e. already logical, so
            // staying in logical space avoids a round-trip through physical.
            let current = logical_position(&window);
            window
                .window()
                .set_position(slint::LogicalPosition::new(current.x + dx, current.y + dy));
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

        // Position and size are persisted by this watcher rather than from the
        // drag handler, so resizing is covered too — the drag handler only ever
        // saw moves.
        let watcher = slint::Timer::default();
        let weak = window.as_weak();
        let tracker = Rc::new(RefCell::new(GeometryTracker {
            last_seen: None,
            stable_samples: 0,
            saved: restored,
            store,
        }));
        watcher.start(slint::TimerMode::Repeated, GEOMETRY_POLL, move || {
            let Some(window) = weak.upgrade() else {
                return;
            };
            tracker.borrow_mut().sample(&window);
        });

        Ok(Self {
            window,
            _geometry_watcher: watcher,
        })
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
    /// with the sync engine in `app.rs`.
    pub fn on_seek(&self, handler: impl Fn(f32) + 'static) {
        self.window.on_seek(handler);
    }

    /// Not `self.window.run()` — that convenience method is `show()` +
    /// `run_event_loop()` + `hide()`, and `run_event_loop()` quits the whole
    /// event loop the moment the last window becomes invisible. Since the
    /// hotkey toggle hides this (our only) window, that would silently end
    /// the loop — and the process — on the first toggle-off.
    /// `run_event_loop_until_quit()` keeps running regardless of visibility,
    /// until something calls `slint::quit_event_loop()` (which nothing here
    /// does yet, so the window can be hidden and shown indefinitely).
    pub fn run(&self) -> Result<(), slint::PlatformError> {
        self.window.show()?;
        // After `show()`, not before: the window has to be realised for its
        // reported position to mean anything.
        screen::ensure_on_screen(&self.window);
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

struct GeometryTracker {
    last_seen: Option<WindowGeometry>,
    stable_samples: u32,
    saved: Option<WindowGeometry>,
    store: Option<SettingsStore>,
}

impl GeometryTracker {
    fn sample(&mut self, window: &MainWindow) {
        // Skip while hidden: the hotkey toggle can leave a hidden window
        // reporting a stale or zeroed rect, which isn't worth persisting.
        if !window.window().is_visible() {
            return;
        }

        let scale = window.window().scale_factor();
        let position = logical_position(window);
        let size = slint::LogicalSize::from_physical(window.window().size(), scale);
        // Rounded so equality is stable: the physical->logical divide yields
        // fractional values that would otherwise jitter between samples and
        // never settle.
        let current = WindowGeometry {
            x: position.x.round(),
            y: position.y.round(),
            width: size.width.round(),
            height: size.height.round(),
        };

        if self.last_seen != Some(current) {
            self.last_seen = Some(current);
            self.stable_samples = 0;
            return;
        }
        if self.stable_samples >= SETTLE_SAMPLES {
            return;
        }

        self.stable_samples += 1;
        if self.stable_samples == SETTLE_SAMPLES && self.saved != Some(current) {
            self.saved = Some(current);
            if let Some(store) = &self.store
                && let Err(e) = store.update(|s| s.window = Some(current))
            {
                crate::log!("could not save window geometry: {e}");
            }
        }
    }
}

fn logical_position(window: &MainWindow) -> slint::LogicalPosition {
    let scale = window.window().scale_factor();
    slint::LogicalPosition::from_physical(window.window().position(), scale)
}
