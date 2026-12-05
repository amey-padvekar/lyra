//! Window placement shared by the overlay card and the mini-player: restoring
//! saved geometry, dragging a frameless window, and persisting moves/resizes.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use slint::ComponentHandle;

use crate::settings::{Settings, SettingsStore, WindowGeometry};

/// How often the geometry watcher samples the window.
const GEOMETRY_POLL: Duration = Duration::from_millis(250);
/// Consecutive unchanged samples before a write. Dragging and resizing both
/// emit a continuous stream of geometry changes, so waiting for it to settle
/// turns a whole gesture into one write instead of one per frame.
const SETTLE_SAMPLES: u32 = 2;

/// Which settings field a window's geometry is stored in.
pub type GeometrySlot = fn(&mut Settings) -> &mut Option<WindowGeometry>;

pub fn restore(window: &slint::Window, geometry: Option<WindowGeometry>) {
    if let Some(geometry) = geometry {
        window.set_position(slint::LogicalPosition::new(geometry.x, geometry.y));
        window.set_size(slint::LogicalSize::new(geometry.width, geometry.height));
    }
}

/// `dx`/`dy` arrive as Slint `length`, i.e. already logical, so staying in
/// logical space avoids a round-trip through physical.
pub fn drag_by(window: &slint::Window, dx: f32, dy: f32) {
    let current = logical_position(window);
    window.set_position(slint::LogicalPosition::new(current.x + dx, current.y + dy));
}

/// Changes the window's height by `dy` logical pixels, keeping its width.
pub fn grow_height(window: &slint::Window, dy: f32) {
    let size = slint::LogicalSize::from_physical(window.size(), window.scale_factor());
    window.set_size(slint::LogicalSize::new(size.width, (size.height + dy).max(1.0)));
}

/// Starts persisting `component`'s position and size into `slot`. Done by
/// sampling rather than from the drag handler, so resizing is covered too.
/// The returned timer must be kept alive — a dropped `Timer` stops firing.
pub fn watch<C: ComponentHandle + 'static>(
    component: slint::Weak<C>,
    restored: Option<WindowGeometry>,
    store: Option<SettingsStore>,
    slot: GeometrySlot,
) -> GeometryWatch {
    let tracker = Rc::new(RefCell::new(GeometryTracker {
        last_seen: None,
        stable_samples: 0,
        saved: restored,
        store,
        slot,
    }));
    let timer = slint::Timer::default();
    let sampled = tracker.clone();
    timer.start(slint::TimerMode::Repeated, GEOMETRY_POLL, move || {
        if let Some(component) = component.upgrade() {
            sampled.borrow_mut().sample(component.window());
        }
    });
    GeometryWatch {
        _timer: timer,
        tracker,
    }
}

/// A running `watch`. Keep it alive: a dropped `Timer` stops firing.
pub struct GeometryWatch {
    _timer: slint::Timer,
    tracker: Rc<RefCell<GeometryTracker>>,
}

impl GeometryWatch {
    /// Saves into `slot` from now on, e.g. when the card switches mode.
    /// `saved` is what that slot holds, so an unchanged window isn't
    /// written back.
    pub fn retarget(&self, slot: GeometrySlot, saved: Option<WindowGeometry>) {
        let mut tracker = self.tracker.borrow_mut();
        tracker.slot = slot;
        tracker.saved = saved;
        tracker.last_seen = None;
        tracker.stable_samples = 0;
    }
}

struct GeometryTracker {
    last_seen: Option<WindowGeometry>,
    stable_samples: u32,
    saved: Option<WindowGeometry>,
    store: Option<SettingsStore>,
    slot: GeometrySlot,
}

impl GeometryTracker {
    fn sample(&mut self, window: &slint::Window) {
        // Skip while hidden: a hidden window can report a stale or zeroed
        // rect, which isn't worth persisting.
        if !window.is_visible() {
            return;
        }

        let scale = window.scale_factor();
        let position = logical_position(window);
        let size = slint::LogicalSize::from_physical(window.size(), scale);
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
            let slot = self.slot;
            if let Some(store) = &self.store
                && let Err(e) = store.update(|s| *slot(s) = Some(current))
            {
                crate::log!("could not save window geometry: {e}");
            }
        }
    }
}

fn logical_position(window: &slint::Window) -> slint::LogicalPosition {
    slint::LogicalPosition::from_physical(window.position(), window.scale_factor())
}
