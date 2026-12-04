//! Keeps the overlay reachable when the display layout changes.
//!
//! Window position is persisted across runs, so a card last left on a second
//! monitor restores to coordinates that no longer exist once that monitor is
//! unplugged. Combined with a frameless window there is no titlebar to grab,
//! which would leave the card invisible and unrecoverable.

#[cfg(target_os = "windows")]
pub fn ensure_on_screen(window: &slint::Window) {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONULL,
        MONITOR_DEFAULTTOPRIMARY,
    };

    // Slint reports both of these in physical screen coordinates, which is
    // exactly the space the monitor APIs work in — no scale-factor conversion
    // needed, and none of the logical/physical confusion that bit the geometry
    // round-trip.
    let position = window.position();
    let size = window.size();
    let rect = RECT {
        left: position.x,
        top: position.y,
        right: position.x + size.width as i32,
        bottom: position.y + size.height as i32,
    };

    // MONITOR_DEFAULTTONULL: null means the rect overlaps no display at all.
    let visible = unsafe { !MonitorFromRect(&rect, MONITOR_DEFAULTTONULL).is_invalid() };
    if visible {
        return;
    }

    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let primary = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    if unsafe { !GetMonitorInfoW(primary, &mut info).as_bool() } {
        crate::log!("could not query primary monitor; leaving window where it is");
        return;
    }

    // Bottom-right of the primary work area, matching the card's intended
    // resting place. `rcWork` excludes the taskbar.
    const MARGIN: i32 = 24;
    let x = (info.rcWork.right - size.width as i32 - MARGIN).max(info.rcWork.left);
    let y = (info.rcWork.bottom - size.height as i32 - MARGIN).max(info.rcWork.top);

    crate::log!(
        "saved position {},{} is off-screen; moving to {x},{y}",
        position.x,
        position.y
    );
    window.set_position(slint::PhysicalPosition::new(x, y));
}

#[cfg(target_os = "macos")]
pub fn ensure_on_screen(_window: &slint::Window) {
    configure_macos_window(false);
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

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub fn ensure_on_screen(_window: &slint::Window) {}

/// Brings an ordinary (not always-on-top) window of ours to the front with
/// keyboard focus. Lyra is an accessory app on macOS, so a newly shown window
/// would otherwise open behind whatever app is active.
#[cfg(target_os = "macos")]
pub fn focus_window(title: &str) {
    use objc2::MainThreadMarker;
    use objc2::rc::autoreleasepool;
    use objc2_app_kit::NSApplication;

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
