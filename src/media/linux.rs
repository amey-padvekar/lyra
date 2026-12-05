//! Linux media backend: MPRIS over D-Bus, via the `mpris` crate.
//!
//! `mpris::Player` and `PlayerFinder` hold an `Rc` to their D-Bus connection,
//! so neither is `Send`. Like the GSMTC reader, nothing from a call is kept on
//! `self` — each `poll`/`execute` opens its own finder and drops it before
//! returning. Only plain data (the preferred source) lives on `self`.
//!
//! Source ids are MPRIS `Identity` values ("Spotify", "Firefox") rather than bus
//! names: bus names can carry a per-instance suffix (`...firefox.instance1234`),
//! which would make a saved preference stop matching after the player restarts.

use std::time::{Duration, Instant};

use mpris::{PlaybackStatus, Player, PlayerFinder};

use crate::domain::NowPlaying;
use crate::media::{MediaCommand, MediaReader, MediaSource};

#[derive(Default)]
pub struct MprisReader {
    preferred: Option<String>,
}

impl MprisReader {
    pub fn new() -> Self {
        Self::default()
    }

    /// The preferred source's player if it is running, otherwise whichever
    /// player `mpris` considers active (playing, then paused, then any).
    fn player(&self, finder: &PlayerFinder) -> Option<Player> {
        if let Some(preferred) = &self.preferred
            && let Ok(players) = finder.find_all()
            && let Some(player) = players
                .into_iter()
                .find(|player| player.identity() == preferred.as_str())
        {
            return Some(player);
        }
        finder.find_active().ok()
    }
}

impl MediaReader for MprisReader {
    /// From the track's `mpris:artUrl`: a local file (most players cache
    /// covers on disk) or an http(s) address.
    fn artwork(&mut self) -> anyhow::Result<Option<Vec<u8>>> {
        let finder = PlayerFinder::new()?;
        let Some(player) = self.player(&finder) else {
            return Ok(None);
        };
        let metadata = player.get_metadata()?;
        let Some(url) = metadata.art_url() else {
            return Ok(None);
        };
        match file_path(url) {
            Some(path) => {
                let size = std::fs::metadata(&path)?.len();
                if size > super::MAX_ARTWORK_BYTES {
                    return Ok(None);
                }
                Ok(Some(std::fs::read(path)?))
            }
            None => super::download_artwork(url),
        }
    }

    fn poll(&mut self) -> anyhow::Result<Option<NowPlaying>> {
        let finder = PlayerFinder::new()?;
        let Some(player) = self.player(&finder) else {
            return Ok(None);
        };

        let metadata = player.get_metadata()?;
        let title = metadata.title().unwrap_or_default().to_string();
        if title.is_empty() {
            // A player that is open but has nothing loaded.
            return Ok(None);
        }
        let artist = metadata.artists().unwrap_or_default().join(", ");
        let duration_ms = metadata
            .length()
            .map_or(0, |length| length.as_millis() as u64);

        // MPRIS computes Position at query time, unlike GSMTC's stale
        // timestamp, so "now" is the right reference point for interpolation.
        let received_at = Instant::now();
        let position_ms = player
            .get_position()
            .map_or(0, |position| position.as_millis() as u64);

        let is_playing = player.get_playback_status()? == PlaybackStatus::Playing;

        Ok(Some(NowPlaying {
            title,
            artist,
            duration_ms,
            is_playing,
            position_ms,
            received_at,
            can_play_pause: player.can_pause().unwrap_or(false)
                || player.can_play().unwrap_or(false),
            can_next: player.can_go_next().unwrap_or(false),
            can_previous: player.can_go_previous().unwrap_or(false),
            // SetPosition needs the current track id; without one a seek can't
            // be addressed, whatever CanSeek says.
            can_seek: player.can_seek().unwrap_or(false) && metadata.track_id().is_some(),
            source: Some(player.identity().to_string()),
            volume: player
                .checked_get_volume()
                .ok()
                .flatten()
                .map(|volume| volume.clamp(0.0, 1.0) as f32),
        }))
    }

    fn execute(&mut self, command: MediaCommand) -> anyhow::Result<()> {
        let finder = PlayerFinder::new()?;
        let Some(player) = self.player(&finder) else {
            return Ok(());
        };

        match command {
            MediaCommand::TogglePlayPause => player.play_pause()?,
            MediaCommand::Next => player.next()?,
            MediaCommand::Previous => player.previous()?,
            MediaCommand::Seek { position_ms } => {
                let Some(track_id) = player.get_metadata()?.track_id() else {
                    crate::log!("media: cannot seek, player reports no track id");
                    return Ok(());
                };
                player.set_position(track_id, &Duration::from_millis(position_ms))?;
            }
            MediaCommand::AdjustVolume { delta_percent } => {
                let Some(current) = player.checked_get_volume()? else {
                    crate::log!("media: player has no volume control");
                    return Ok(());
                };
                player.set_volume(adjusted_volume(current, delta_percent))?;
            }
        }
        Ok(())
    }

    fn sources(&mut self) -> anyhow::Result<Vec<MediaSource>> {
        let finder = PlayerFinder::new()?;
        let mut sources: Vec<MediaSource> = Vec::new();
        for player in finder.find_all().unwrap_or_default() {
            let identity = player.identity().to_string();
            if !sources.iter().any(|source| source.id == identity) {
                sources.push(MediaSource {
                    name: identity.clone(),
                    id: identity,
                });
            }
        }
        Ok(sources)
    }

    fn set_preferred_source(&mut self, id: Option<String>) {
        self.preferred = id;
    }
}

fn adjusted_volume(current: f64, delta_percent: i8) -> f64 {
    (current + f64::from(delta_percent) / 100.0).clamp(0.0, 1.0)
}

/// The local path in a `file://` URL, with `%XX` escapes decoded.
fn file_path(url: &str) -> Option<std::path::PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = rest.get(i + 1..i + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    use std::os::unix::ffi::OsStringExt;
    Some(std::ffi::OsString::from_vec(out).into())
}

#[cfg(test)]
mod tests {
    use super::adjusted_volume;

    #[test]
    fn volume_adjustment_clamps() {
        assert!((adjusted_volume(0.5, 5) - 0.55).abs() < 1e-9);
        assert_eq!(adjusted_volume(0.98, 5), 1.0);
        assert_eq!(adjusted_volume(0.02, -5), 0.0);
    }
}
