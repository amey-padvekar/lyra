//! Keeps the overlay reachable when the display layout changes.
//!
//! Window position is persisted across runs, so a card last left on a second
//! monitor restores to coordinates that no longer exist once that monitor is
//! unplugged. Combined with a frameless window there is no titlebar to grab,
//! which would leave the card invisible and unrecoverable.

use slint::winit_030::WinitWindowAccessor;

use crate::settings::WindowGeometry;

/// Gap kept between the card and a screen's edge.
const EDGE_MARGIN: f32 = 16.0;
/// Space the OS keeps for itself on a screen (winit reports whole monitors,
/// not their work areas): the macOS menu bar at the top, the Windows taskbar
/// at the bottom. Generous rather than exact.
#[cfg(target_os = "macos")]
const RESERVED: (f32, f32) = (32.0, 0.0);
#[cfg(target_os = "windows")]
const RESERVED: (f32, f32) = (0.0, 48.0);
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const RESERVED: (f32, f32) = (0.0, 0.0);
/// A drop this close to an edge or the centre line snaps to it.
const SNAP_DISTANCE: f32 = 24.0;

/// One screen's usable area, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Area {
    fn right(&self) -> f32 {
        self.x + self.width
    }
    fn bottom(&self) -> f32 {
        self.y + self.height
    }
}

/// Every connected screen's usable area: the monitor minus what the OS
/// reserves, minus `EDGE_MARGIN`. Empty if the platform won't say.
pub fn screens(window: &slint::Window) -> Vec<Area> {
    window
        .with_winit_window(|winit| {
            winit
                .available_monitors()
                .map(|monitor| {
                    let scale = monitor.scale_factor() as f32;
                    let position = monitor.position();
                    let size = monitor.size();
                    let (top, bottom) = RESERVED;
                    Area {
                        x: position.x as f32 / scale + EDGE_MARGIN,
                        y: position.y as f32 / scale + top + EDGE_MARGIN,
                        width: size.width as f32 / scale - 2.0 * EDGE_MARGIN,
                        height: size.height as f32 / scale - top - bottom - 2.0 * EDGE_MARGIN,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Where `card` should be so it is fully on a screen: on the screen it
/// overlaps most, or the nearest one when it's on none, moved the least
/// distance to fit. A card larger than the screen keeps its top-left inside.
pub fn keep_inside(card: WindowGeometry, screens: &[Area]) -> WindowGeometry {
    let overlap = |a: &Area| {
        let w = (card.x + card.width).min(a.right()) - card.x.max(a.x);
        let h = (card.y + card.height).min(a.bottom()) - card.y.max(a.y);
        w.max(0.0) * h.max(0.0)
    };
    let distance = |a: &Area| {
        let (cx, cy) = (card.x + card.width / 2.0, card.y + card.height / 2.0);
        let dx = cx - cx.clamp(a.x, a.right());
        let dy = cy - cy.clamp(a.y, a.bottom());
        dx * dx + dy * dy
    };
    let best = screens.iter().max_by(|a, b| {
        overlap(a)
            .total_cmp(&overlap(b))
            .then(distance(b).total_cmp(&distance(a)))
    });
    let Some(area) = best else {
        return card;
    };
    let x = card.x.min(area.right() - card.width).max(area.x);
    let y = card.y.min(area.bottom() - card.height).max(area.y);
    WindowGeometry { x, y, ..card }
}

/// `card` pulled to any edge or the horizontal centre line of its screen
/// that it was dropped within `SNAP_DISTANCE` of; `None` if none is near.
pub fn snap(card: WindowGeometry, screens: &[Area]) -> Option<WindowGeometry> {
    let inside = keep_inside(card, screens);
    let area = screens.iter().find(|a| {
        inside.x >= a.x - 0.5 && inside.right_edge() <= a.right() + 0.5 && inside.y >= a.y - 0.5
    })?;
    let near = |a: f32, b: f32| (a - b).abs() <= SNAP_DISTANCE;
    let mut snapped = inside;
    let centre = area.x + (area.width - card.width) / 2.0;
    if near(inside.x, area.x) {
        snapped.x = area.x;
    } else if near(inside.right_edge(), area.right()) {
        snapped.x = area.right() - card.width;
    } else if near(inside.x, centre) {
        snapped.x = centre;
    }
    if near(inside.y, area.y) {
        snapped.y = area.y;
    } else if near(inside.y + card.height, area.bottom()) {
        snapped.y = area.bottom() - card.height;
    }
    let snapped = WindowGeometry {
        x: snapped.x.round(),
        y: snapped.y.round(),
        ..snapped
    };
    (snapped != card).then_some(snapped)
}

trait RightEdge {
    fn right_edge(&self) -> f32;
}

impl RightEdge for WindowGeometry {
    fn right_edge(&self) -> f32 {
        self.x + self.width
    }
}

/// Whether this platform can blur what's behind a window (macOS, and
/// Wayland compositors with KDE's blur protocol).
pub const BLUR_SUPPORTED: bool = cfg!(any(target_os = "macos", target_os = "linux"));

/// Blurs (or stops blurring) what shows through the window's transparent
/// parts. Does nothing before the window exists or where unsupported.
pub fn set_blur(window: &slint::Window, on: bool) {
    if BLUR_SUPPORTED {
        window.with_winit_window(|winit| winit.set_blur(on));
    }
}

/// Moves a window that is wholly or partly off-screen back on. On macOS
/// this also applies the window level and Spaces setup to it.
pub fn ensure_on_screen(window: &slint::Window) {
    #[cfg(target_os = "macos")]
    configure_macos_window(false);
    let screens = screens(window);
    let now = super::geometry::current(window);
    let fixed = keep_inside(now, &screens);
    if fixed != now {
        crate::log!("window at {},{} is off-screen; moving to {},{}", now.x, now.y, fixed.x, fixed.y);
        window.set_position(slint::LogicalPosition::new(fixed.x, fixed.y));
    }
}

/// Called once after the window has been fully realized on the event loop so
/// `NSApplication.windows` is populated. Applies collection behaviour, level,
/// and — only on this single deferred call — `orderFrontRegardless` to push
/// the window into the current Space without stealing keyboard focus on every
/// subsequent poll tick.
#[cfg(target_os = "macos")]
pub fn finalize_macos_window() {
    configure_macos_window(true);
}

#[cfg(target_os = "macos")]
fn configure_macos_window(order_front: bool) {
    use objc2::MainThreadMarker;
    use objc2::rc::autoreleasepool;
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSScreenSaverWindowLevel,
        NSWindowCollectionBehavior,
    };

    autoreleasepool(|_| {
        let Some(mtm) = MainThreadMarker::new() else {
            crate::log!("could not get main-thread marker for macOS window configuration");
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        let _ = app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        let windows = app.windows();
        let count = windows.count();
        for index in 0..count {
            let window = windows.objectAtIndex(index);
            let title = window.title().to_string();
            if title != "Lyra" {
                continue;
            }
            let behavior = window.collectionBehavior()
                | NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::CanJoinAllApplications
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::FullScreenAuxiliary;
            window.setCollectionBehavior(behavior);
            // Screen-saver level keeps the lyric card visible in fullscreen
            // app Spaces which sit above normal floating/status levels.
            window.setLevel(NSScreenSaverWindowLevel);
            window.setCanHide(false);
            window.setHidesOnDeactivate(false);
            if order_front {
                // Only called once after realization — repeated calls would
                // steal focus / trigger the macOS spinning-wait cursor.
                window.orderFrontRegardless();
            }
        }
    });
}



/// Brings an ordinary (not always-on-top) window of ours to the front with
/// keyboard focus. Lyra is an accessory app on macOS, so a newly shown window
/// would otherwise open behind whatever app is active.
///
/// It also makes the window opaque, with a dark title bar. Slint creates
/// every window transparent (the lyrics card needs that for its rounded
/// corners), and on macOS a transparent window's title bar shows what's
/// behind it and lets clicks fall through, so it can't be dragged.
#[cfg(target_os = "macos")]
pub fn focus_window(title: &str) {
    use objc2::MainThreadMarker;
    use objc2::rc::autoreleasepool;
    use objc2_app_kit::{NSAppearance, NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSApplication, NSColor};

    autoreleasepool(|_| {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
        let windows = app.windows();
        for index in 0..windows.count() {
            let window = windows.objectAtIndex(index);
            if window.title().to_string() == title {
                window.setOpaque(true);
                // #111216, the windows' own background.
                let background = NSColor::colorWithSRGBRed_green_blue_alpha(0.067, 0.071, 0.086, 1.0);
                window.setBackgroundColor(Some(&background));
                window.setTitlebarAppearsTransparent(false);
                window.setMovable(true);
                // SAFETY: a constant AppKit name, read on the main thread.
                let dark = NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua });
                window.setAppearance(dark.as_deref());
                // `activate…` alone isn't enough for an accessory app on
                // recent macOS: order the window up regardless, then make it
                // key so typing goes to it.
                window.orderFrontRegardless();
                window.makeKeyAndOrderFront(None);
            }
        }
    });
}

#[cfg(not(target_os = "macos"))]
pub fn focus_window(_title: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = Area { x: 16.0, y: 48.0, width: 1678.0, height: 1020.0 };
    const SECOND: Area = Area { x: 1726.0, y: 16.0, width: 1888.0, height: 1048.0 };

    fn card(x: f32, y: f32) -> WindowGeometry {
        WindowGeometry { x, y, width: 520.0, height: 64.0 }
    }

    #[test]
    fn a_card_partly_off_the_edge_is_pulled_back() {
        let fixed = keep_inside(card(1600.0, 500.0), &[SCREEN]);
        assert_eq!((fixed.x, fixed.y), (SCREEN.right() - 520.0, 500.0));
    }

    #[test]
    fn a_card_on_an_unplugged_monitor_moves_to_the_nearest_screen() {
        let fixed = keep_inside(card(4000.0, 300.0), &[SCREEN]);
        assert_eq!(fixed.x, SCREEN.right() - 520.0);
        // With the second screen back, the same card goes there instead.
        let fixed = keep_inside(card(4000.0, 300.0), &[SCREEN, SECOND]);
        assert_eq!(fixed.x, SECOND.right() - 520.0);
    }

    #[test]
    fn a_card_on_screen_stays_put() {
        assert_eq!(keep_inside(card(400.0, 400.0), &[SCREEN]), card(400.0, 400.0));
        assert_eq!(keep_inside(card(400.0, 400.0), &[]), card(400.0, 400.0));
    }

    #[test]
    fn drops_near_an_edge_or_the_centre_snap() {
        // Near the bottom and the centre line.
        let centre = SCREEN.x + (SCREEN.width - 520.0) / 2.0;
        let snapped = snap(card(centre + 15.0, SCREEN.bottom() - 64.0 - 20.0), &[SCREEN]).unwrap();
        assert_eq!((snapped.x, snapped.y), (centre.round(), SCREEN.bottom() - 64.0));
        // Near the left edge only.
        let snapped = snap(card(SCREEN.x + 10.0, 400.0), &[SCREEN]).unwrap();
        assert_eq!((snapped.x, snapped.y), (SCREEN.x, 400.0));
        // Nowhere near anything.
        assert_eq!(snap(card(300.0, 400.0), &[SCREEN]), None);
    }
}
