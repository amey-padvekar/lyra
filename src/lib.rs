pub mod app;
pub mod artwork;
pub mod cache;
pub mod domain;
pub mod hotkey;
pub mod logging;
pub mod lyrics;
pub mod media;
pub mod notify;
pub mod overlay;
pub mod playback;
pub mod settings;
#[cfg(target_os = "windows")]
pub mod startup;
pub mod sync;
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
pub mod tray;
