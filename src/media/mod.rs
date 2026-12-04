#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "macos")]
mod mediaremote;
#[cfg(target_os = "windows")]
pub mod windows;

/// A transport command sent *to* the active media session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCommand {
    TogglePlayPause,
    Next,
    Previous,
    /// Jump to an absolute position in the current track. Only sent when the
    /// source reports `NowPlaying::can_seek`.
    Seek { position_ms: u64 },
    /// Nudge the player's volume by this many percentage points (clamped to
    /// 0–100). Only honoured where `NowPlaying::volume` is `Some`.
    AdjustVolume { delta_percent: i8 },
}

/// One app exposing a media session — e.g. Spotify and a browser tab playing
/// at the same time are two sources.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaSource {
    /// Stable platform identifier (on Windows, the app's AUMID). This is what
    /// gets persisted as the user's preference.
    pub id: String,
    /// Human-readable name for menus.
    pub name: String,
}

pub trait MediaReader: Send {
    fn poll(&mut self) -> anyhow::Result<Option<crate::domain::NowPlaying>>;

    /// Best-effort: a source may legitimately refuse a command, which is not
    /// an error here. `Err` is reserved for actually failing to talk to the
    /// platform's media API.
    fn execute(&mut self, command: MediaCommand) -> anyhow::Result<()>;

    /// Every session the platform currently exposes. Platforms that only offer
    /// a single system-wide "now playing" return an empty list, which hides
    /// source selection.
    fn sources(&mut self) -> anyhow::Result<Vec<MediaSource>> {
        Ok(Vec::new())
    }

    /// Follow this source's session in `poll`/`execute`; `None` follows
    /// whatever the platform considers current. A preferred source that isn't
    /// running falls back to the current session rather than showing nothing.
    fn set_preferred_source(&mut self, _id: Option<String>) {}
}

#[cfg(target_os = "linux")]
pub use linux::MprisReader as PlatformReader;
#[cfg(target_os = "macos")]
pub use macos::HybridReader as PlatformReader;
#[cfg(target_os = "windows")]
pub use windows::GsmtcReader as PlatformReader;
