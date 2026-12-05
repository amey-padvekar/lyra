use std::thread;
use std::time::{Duration, Instant};

use anyhow::bail;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as SessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows_future::{AsyncStatus, IAsyncOperation};

use crate::domain::NowPlaying;
use crate::media::{MediaCommand, MediaReader, MediaSource};

/// The GSMTC COM handles it touches are `!Send` (no explicit `Send`/`Sync`
/// impl for the generated interface wrapper types), so nothing from a `poll()`
/// call may be stored on `self` across calls — every handle is requested fresh
/// and dropped before returning. Only plain data (the preferred source's AUMID)
/// lives on `self`.
#[derive(Default)]
pub struct GsmtcReader {
    preferred: Option<String>,
}

impl GsmtcReader {
    pub fn new() -> Self {
        Self::default()
    }

    /// The preferred source's session if it is running, otherwise whatever
    /// Windows considers current.
    fn session(&self, manager: &SessionManager) -> Option<Session> {
        if let Some(preferred) = &self.preferred
            && let Ok(sessions) = manager.GetSessions()
        {
            let found = sessions.into_iter().find(|session| {
                session
                    .SourceAppUserModelId()
                    .is_ok_and(|id| id == preferred.as_str())
            });
            if found.is_some() {
                return found;
            }
        }
        manager.GetCurrentSession().ok()
    }
}

impl MediaReader for GsmtcReader {
    /// The session's thumbnail stream, read whole.
    fn artwork(&mut self) -> anyhow::Result<Option<Vec<u8>>> {
        use windows::Storage::Streams::DataReader;
        use windows::core::Interface;

        let manager = wait(SessionManager::RequestAsync()?)?;
        let Some(session) = self.session(&manager) else {
            return Ok(None);
        };
        let props = wait(session.TryGetMediaPropertiesAsync()?)?;
        let Ok(thumbnail) = props.Thumbnail() else {
            return Ok(None);
        };
        let stream = wait(thumbnail.OpenReadAsync()?)?;
        let size = stream.Size()?;
        if size == 0 || size > crate::media::MAX_ARTWORK_BYTES {
            return Ok(None);
        }
        let reader = DataReader::CreateDataReader(&stream)?;
        let load: IAsyncOperation<u32> = reader.LoadAsync(size as u32)?.cast()?;
        let loaded = wait(load)? as usize;
        let mut bytes = vec![0u8; loaded];
        reader.ReadBytes(&mut bytes)?;
        Ok(Some(bytes))
    }

    fn poll(&mut self) -> anyhow::Result<Option<NowPlaying>> {
        let manager = wait(SessionManager::RequestAsync()?)?;

        let Some(session) = self.session(&manager) else {
            return Ok(None);
        };

        let props = wait(session.TryGetMediaPropertiesAsync()?)?;
        let timeline = session.GetTimelineProperties()?;
        let playback_info = session.GetPlaybackInfo()?;

        let position_ms = (timeline.Position()?.Duration / 10_000).max(0) as u64;
        let duration_ms = (timeline.EndTime()?.Duration / 10_000).max(0) as u64;
        let is_playing = playback_info.PlaybackStatus()? == PlaybackStatus::Playing;
        let received_at = filetime_to_instant(timeline.LastUpdatedTime()?.UniversalTime);

        let controls = playback_info.Controls()?;

        Ok(Some(NowPlaying {
            title: props.Title()?.to_string(),
            artist: props.Artist()?.to_string(),
            duration_ms,
            is_playing,
            position_ms,
            received_at,
            // Either flag is enough: which one the source reports depends on
            // its current state, but both map to the same toggle button.
            can_play_pause: controls.IsPlayEnabled()? || controls.IsPauseEnabled()?,
            can_next: controls.IsNextEnabled()?,
            can_previous: controls.IsPreviousEnabled()?,
            can_seek: controls.IsPlaybackPositionEnabled()?,
            source: session
                .SourceAppUserModelId()
                .ok()
                .map(|id| display_name(&id.to_string())),
            // GSMTC exposes no per-session volume.
            volume: None,
        }))
    }

    fn execute(&mut self, command: MediaCommand) -> anyhow::Result<()> {
        let manager = wait(SessionManager::RequestAsync()?)?;

        let Some(session) = self.session(&manager) else {
            return Ok(());
        };

        let accepted = match command {
            MediaCommand::AdjustVolume { .. } => return Ok(()),
            MediaCommand::TogglePlayPause => wait(session.TryTogglePlayPauseAsync()?)?,
            MediaCommand::Next => wait(session.TrySkipNextAsync()?)?,
            MediaCommand::Previous => wait(session.TrySkipPreviousAsync()?)?,
            // GSMTC wants the target in 100ns ticks — the same unit
            // `GetTimelineProperties` reports positions in, hence the same
            // 10_000 factor `poll` divides by.
            MediaCommand::Seek { position_ms } => {
                let ticks = (position_ms as i64).saturating_mul(10_000);
                wait(session.TryChangePlaybackPositionAsync(ticks)?)?
            }
        };
        if !accepted {
            crate::log!("media: source declined {command:?}");
        }
        Ok(())
    }

    fn sources(&mut self) -> anyhow::Result<Vec<MediaSource>> {
        let manager = wait(SessionManager::RequestAsync()?)?;
        let mut sources: Vec<MediaSource> = Vec::new();
        for session in manager.GetSessions()? {
            let id = session.SourceAppUserModelId()?.to_string();
            // One app can expose several sessions (e.g. two browser tabs);
            // they share an AUMID, so they're one source here.
            if !sources.iter().any(|source| source.id == id) {
                sources.push(MediaSource {
                    name: display_name(&id),
                    id,
                });
            }
        }
        Ok(sources)
    }

    fn set_preferred_source(&mut self, id: Option<String>) {
        self.preferred = id;
    }
}

/// Turns an AUMID into something fit for a menu. Desktop apps report their
/// executable (`Spotify.exe`), packaged apps `Publisher.App_hash!AppId`, and a
/// few browsers an opaque ID that is only recognisable from a lookup table.
fn display_name(aumid: &str) -> String {
    let known = [
        ("308046B0AF4A39CB", "Firefox"),
        ("MSEdge", "Microsoft Edge"),
        ("Chrome", "Google Chrome"),
    ];
    if let Some((_, name)) = known.iter().find(|(id, _)| aumid.eq_ignore_ascii_case(id)) {
        return (*name).to_string();
    }

    let app = aumid.rsplit('!').next().unwrap_or(aumid);
    let app = app.rsplit(['\\', '/']).next().unwrap_or(app);
    let app = app
        .strip_suffix(".exe")
        .or_else(|| app.strip_suffix(".EXE"))
        .unwrap_or(app);
    if app.is_empty() {
        aumid.to_string()
    } else {
        app.to_string()
    }
}

/// Converts GSMTC's `LastUpdatedTime` — a Windows FILETIME (100ns ticks since
/// 1601-01-01 UTC) — into a monotonic `Instant`, by anchoring against a
/// same-moment `(Instant, SystemTime)` pair.
///
/// `Position()` is only accurate as of `LastUpdatedTime`, not as of whenever we
/// happen to poll it: many sources (notably browsers) don't push a fresh
/// position every frame. Stamping `NowPlaying::received_at` with our own poll
/// time instead of this value made `SyncEngine`'s interpolation extrapolate
/// from the wrong reference point, drifting out of sync with real playback by
/// however stale the source's last update was.
fn filetime_to_instant(universal_time_100ns: i64) -> Instant {
    const FILETIME_TO_UNIX_100NS: i64 = 116_444_736_000_000_000;
    let unix_100ns = (universal_time_100ns - FILETIME_TO_UNIX_100NS).max(0);
    let last_updated =
        std::time::SystemTime::UNIX_EPOCH + Duration::from_nanos(unix_100ns as u64 * 100);

    let system_now = std::time::SystemTime::now();
    let instant_now = Instant::now();

    match system_now.duration_since(last_updated) {
        Ok(age) => instant_now.checked_sub(age).unwrap_or(instant_now),
        Err(_) => instant_now,
    }
}

/// Busy-waits a WinRT `IAsyncOperation` to completion. Avoids the callback-based
/// `AsyncOperationCompletedHandler` machinery, at the cost of blocking the calling
/// thread with a poll loop — acceptable since `MediaReader::poll()` already runs
/// on its own dedicated worker thread.
fn wait<T: windows::core::RuntimeType + 'static>(op: IAsyncOperation<T>) -> anyhow::Result<T> {
    loop {
        match op.Status()? {
            AsyncStatus::Completed => return Ok(op.GetResults()?),
            AsyncStatus::Error | AsyncStatus::Canceled => {
                bail!("GSMTC async operation did not complete: {:?}", op.Status()?);
            }
            _ => thread::sleep(Duration::from_millis(10)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::display_name;

    #[test]
    fn display_names() {
        assert_eq!(display_name("Spotify.exe"), "Spotify");
        assert_eq!(display_name("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), "Spotify");
        assert_eq!(display_name("308046B0AF4A39CB"), "Firefox");
        assert_eq!(display_name("MSEdge"), "Microsoft Edge");
        assert_eq!(display_name(r"C:\Program Files\VLC\vlc.exe"), "vlc");
        assert_eq!(display_name("Chrome"), "Google Chrome");
    }
}
