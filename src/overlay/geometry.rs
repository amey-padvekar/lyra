//! Window placement shared by the overlay card and the mini-player: restoring
//! saved geometry, dragging a frameless window, and persisting moves/resizes.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::ComponentHandle;

use crate::settings::{Settings, SettingsStore, WindowGeometry};

/// How often the geometry watcher samples the window.
const GEOMETRY_POLL: Duration = Duration::from_millis(250);
/// Consecutive unchanged samples before a write. Dragging and resizing both
/// emit a continuous stream of geometry changes, so waiting for it to settle
/// turns a whole gesture into one write instead of one per frame.
const SETTLE_SAMPLES: u32 = 2;

/// How long a mode change takes to reshape the window.
const MORPH_DURATION: Duration = Duration::from_millis(260);
/// About one frame at 60 Hz.
const MORPH_STEP: Duration = Duration::from_millis(16);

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

/// The window's current position and size in logical pixels.
pub fn current(window: &slint::Window) -> WindowGeometry {
    let position = logical_position(window);
    let size = slint::LogicalSize::from_physical(window.size(), window.scale_factor());
    WindowGeometry {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
    }
}

/// Moves and resizes the window to `target` over `MORPH_DURATION`, easing
/// out, one step per frame on `timer`. Starting again mid-way picks up from
/// wherever the window is.
pub fn morph<C: ComponentHandle + 'static>(component: slint::Weak<C>, target: WindowGeometry, timer: &Rc<slint::Timer>) {
    let Some(start) = component.upgrade().map(|c| current(c.window())) else {
        return;
    };
    let started = Instant::now();
    let this_timer = Rc::downgrade(timer);
    timer.start(slint::TimerMode::Repeated, MORPH_STEP, move || {
        let Some(component) = component.upgrade() else {
            return;
        };
        let t = (started.elapsed().as_secs_f32() / MORPH_DURATION.as_secs_f32()).min(1.0);
        let step = morph_step(start, target, t);
        let window = component.window();
        window.set_position(slint::LogicalPosition::new(step.x, step.y));
        window.set_size(slint::LogicalSize::new(step.width, step.height));
        if t >= 1.0
            && let Some(timer) = this_timer.upgrade()
        {
            timer.stop();
        }
    });
}

/// Where the window is at `t` (0–1) of a morph: cubic ease-out, rounded to
/// whole pixels so the edges don't shimmer.
fn morph_step(from: WindowGeometry, to: WindowGeometry, t: f32) -> WindowGeometry {
    let eased = 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3);
    let lerp = |a: f32, b: f32| (a + (b - a) * eased).round();
    WindowGeometry {
        x: lerp(from.x, to.x),
        y: lerp(from.y, to.y),
        width: lerp(from.width, to.width),
        height: lerp(from.height, to.height),
    }
}

/// After a drag: morphs the window to a nearby screen edge or centre line,
/// if it was dropped close to one and `snapping` is on.
pub fn snap_after_drag<C: ComponentHandle + 'static>(component: &slint::Weak<C>, snapping: bool, timer: &Rc<slint::Timer>) {
    if !snapping {
        return;
    }
    let Some(window) = component.upgrade() else {
        return;
    };
    let screens = super::screen::screens(window.window());
    if let Some(target) = super::screen::snap(current(window.window()), &screens) {
        morph(component.clone(), target, timer);
    }
}

/// Every two seconds, checks whether the monitor layout changed (or is
/// known for the first time), and if the window is now off-screen, morphs
/// it back on. Keep the timer.
pub fn watch_screens<C: ComponentHandle + 'static>(component: slint::Weak<C>, timer: Rc<slint::Timer>) -> slint::Timer {
    let last = RefCell::new(Vec::new());
    let watcher = slint::Timer::default();
    watcher.start(slint::TimerMode::Repeated, Duration::from_secs(2), move || {
        let Some(window) = component.upgrade() else {
            return;
        };
        if !window.window().is_visible() {
            return;
        }
        let screens = super::screen::screens(window.window());
        if screens.is_empty() || *last.borrow() == screens {
            return;
        }
        // The first reading counts too: right after launch the native
        // window may not exist yet, so `ensure_on_screen` can't see the
        // monitors, and this is the first chance to check.
        *last.borrow_mut() = screens.clone();
        let now = current(window.window());
        let fixed = super::screen::keep_inside(now, &screens);
        if fixed != now {
            crate::log!("screens changed; moving the window back on screen");
            morph(component.clone(), fixed, &timer);
        }
    });
    watcher
}

/// Keeps a resized window centred on where it was.
pub fn centred_on(around: WindowGeometry, width: f32, height: f32) -> WindowGeometry {
    WindowGeometry {
        x: (around.x + (around.width - width) / 2.0).round(),
        y: (around.y + (around.height - height) / 2.0).round(),
        width,
        height,
    }
}

fn logical_position(window: &slint::Window) -> slint::LogicalPosition {
    slint::LogicalPosition::from_physical(window.position(), window.scale_factor())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_morph_eases_out_and_lands_exactly() {
        let from = WindowGeometry { x: 100.0, y: 100.0, width: 440.0, height: 280.0 };
        let to = WindowGeometry { x: 60.0, y: 208.0, width: 520.0, height: 64.0 };
        assert_eq!(morph_step(from, to, 0.0), from);
        assert_eq!(morph_step(from, to, 1.0), to);
        // Ease-out: well past halfway at the midpoint.
        let mid = morph_step(from, to, 0.5);
        assert!(mid.width > 500.0 && mid.width < 520.0, "{mid:?}");
    }

    #[test]
    fn a_new_size_stays_centred() {
        let card = WindowGeometry { x: 100.0, y: 100.0, width: 440.0, height: 280.0 };
        let strip = centred_on(card, 520.0, 64.0);
        assert_eq!((strip.x, strip.y), (60.0, 208.0));
    }
}
