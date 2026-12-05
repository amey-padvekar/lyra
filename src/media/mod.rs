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

    /// The cover of the track the last `poll` showed, as encoded image bytes
    /// (JPEG or PNG). Called once per new track, not every poll, since it can
    /// mean a process spawn or a download. `None` when there is none.
    fn artwork(&mut self) -> anyhow::Result<Option<Vec<u8>>> {
        Ok(None)
    }
}

/// Covers larger than this are ignored rather than downloaded or decoded.
pub const MAX_ARTWORK_BYTES: u64 = 8 * 1024 * 1024;

/// Downloads a cover from an `http(s)` URL, as players that only name a URL
/// require (Spotify on macOS, many MPRIS players).
#[allow(dead_code)] // Not every platform has a player that needs it.
pub(crate) fn download_artwork(url: &str) -> anyhow::Result<Option<Vec<u8>>> {
    use std::io::Read;
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Ok(None);
    }
    let response = ureq::get(url).timeout(std::time::Duration::from_secs(5)).call()?;
    let mut bytes = Vec::new();
    response.into_reader().take(MAX_ARTWORK_BYTES).read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

#[cfg(target_os = "linux")]
pub use linux::MprisReader as PlatformReader;
#[cfg(target_os = "macos")]
pub use macos::HybridReader as PlatformReader;
#[cfg(target_os = "windows")]
pub use windows::GsmtcReader as PlatformReader;
