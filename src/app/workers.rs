//! Background threads. Neither may touch Slint state: results go back to the
//! UI thread over channels, drained by the frame timer in `app::run`.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use crate::artwork::{self, Artwork};
use crate::domain::NowPlaying;
use crate::lyrics::LyricLine;
use crate::lyrics::cache::LyricsCache;
use crate::lyrics::fetcher::{LyricsFetcher, ProviderOrder};
use crate::lyrics::user::UserLyrics;
use crate::media::{MediaCommand, MediaReader, MediaSource, PlatformReader};
use crate::playback::TrackId;

const POLL_INTERVAL: Duration = Duration::from_secs(1);
/// Polls to keep asking for a new track's cover: players often publish the
/// title first and the artwork a moment later.
const ARTWORK_ATTEMPTS: u32 = 3;

/// A track's cover, decoded, or `None` once it's clear there isn't one.
#[derive(Clone, Debug)]
pub struct ArtworkUpdate {
    pub title: String,
    pub artist: String,
    pub artwork: Option<Arc<Artwork>>,
}

/// Sent from the UI thread to the media thread.
#[derive(Clone, Debug)]
pub enum MediaRequest {
    Command(MediaCommand),
    /// Follow this source (`None` = the platform's current session).
    SelectSource(Option<String>),
}

/// Polls the platform media session and executes transport commands. The
/// list of available sources goes out on `sources_tx`, only when it changes.
///
/// Commands run on this same thread rather than the UI thread: platform
/// readers may rely on thread-affine APIs and some commands can block briefly,
/// so this keeps the card responsive.
pub fn spawn_media(
    np_tx: Sender<NowPlaying>,
    sources_tx: Sender<Vec<MediaSource>>,
    art_tx: Sender<ArtworkUpdate>,
    req_rx: Receiver<MediaRequest>,
) {
    thread::spawn(move || {
        let mut reader = PlatformReader::new();
        let mut last_sources: Option<Vec<MediaSource>> = None;
        // The track whose cover was last looked for, and how many more polls
        // to keep asking.
        let mut art_track: Option<(String, String)> = None;
        let mut art_attempts_left = 0;
        // `app` queues the saved source before spawning this thread. Apply it
        // before the first poll, or startup briefly shows (and fetches lyrics
        // for) the automatic session instead.
        while let Ok(request) = req_rx.try_recv() {
            handle_request(&mut reader, request);
        }
        loop {
            match reader.sources() {
                Ok(sources) if last_sources.as_ref() != Some(&sources) => {
                    if sources_tx.send(sources.clone()).is_err() {
                        break;
                    }
                    last_sources = Some(sources);
                }
                Ok(_) => {}
                Err(e) => crate::log!("media sources error: {e}"),
            }

            match reader.poll() {
                Ok(Some(np)) => {
                    let key = (np.title.clone(), np.artist.clone());
                    if np_tx.send(np).is_err() {
                        break;
                    }
                    if art_track.as_ref() != Some(&key) {
                        art_track = Some(key);
                        art_attempts_left = ARTWORK_ATTEMPTS;
                    }
                    if art_attempts_left > 0
                        && let Some((title, artist)) = &art_track
                    {
                        art_attempts_left -= 1;
                        let found = fetch_artwork(&mut reader);
                        if found.is_some() || art_attempts_left == 0 {
                            art_attempts_left = 0;
                            let update = ArtworkUpdate {
                                title: title.clone(),
                                artist: artist.clone(),
                                artwork: found.map(Arc::new),
                            };
                            if art_tx.send(update).is_err() {
                                break;
                            }
                        }
                    }
                }
                Ok(None) => {}
                Err(e) => crate::log!("media poll error: {e}"),
            }

            // Doubles as the poll interval, but returns the instant a command
            // arrives — so a button press acts immediately instead of waiting
            // out the rest of the tick, and the poll right after it refreshes
            // the card with the result.
            //
            // Everything else already queued is taken in the same go: a scroll
            // sends a burst of volume steps, and running one per poll cycle
            // kept the volume moving for seconds after the scroll stopped.
            match req_rx.recv_timeout(POLL_INTERVAL) {
                Ok(first) => {
                    let pending = std::iter::once(first).chain(req_rx.try_iter()).collect();
                    for request in coalesce(pending) {
                        handle_request(&mut reader, request);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
}

/// The playing track's cover, decoded. Failures are logged and read as "no
/// cover": artwork is decoration, never worth an error on screen.
fn fetch_artwork(reader: &mut PlatformReader) -> Option<Artwork> {
    let bytes = match reader.artwork() {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return None,
        Err(e) => {
            crate::log!("artwork: could not read the cover: {e}");
            return None;
        }
    };
    match artwork::decode(&bytes) {
        Ok(artwork) => Some(artwork),
        Err(e) => {
            crate::log!("artwork: could not decode the cover ({} bytes): {e}", bytes.len());
            None
        }
    }
}

/// Merges back-to-back volume steps into one, keeping everything else in
/// order: ten queued "+5" steps become a single "+50".
fn coalesce(requests: Vec<MediaRequest>) -> Vec<MediaRequest> {
    let mut merged: Vec<MediaRequest> = Vec::with_capacity(requests.len());
    for request in requests {
        if let (
            Some(MediaRequest::Command(MediaCommand::AdjustVolume { delta_percent: total })),
            MediaRequest::Command(MediaCommand::AdjustVolume { delta_percent }),
        ) = (merged.last_mut(), &request)
        {
            *total = total.saturating_add(*delta_percent).clamp(-100, 100);
            continue;
        }
        merged.push(request);
    }
    merged
}

fn handle_request(reader: &mut PlatformReader, request: MediaRequest) {
    match request {
        MediaRequest::Command(command) => {
            if let Err(e) = reader.execute(command) {
                crate::log!("media command {command:?} failed: {e}");
            }
        }
        MediaRequest::SelectSource(id) => {
            crate::log!("media: following source {id:?}");
            reader.set_preferred_source(id);
        }
    }
}

/// Sent from the UI thread to the lyrics thread.
#[derive(Clone, Debug)]
pub struct LyricsRequest {
    pub track: TrackId,
    pub order: ProviderOrder,
    /// Skip the disk cache, e.g. after the provider order changed: a cached
    /// answer would come from the old order.
    pub refresh: bool,
}

/// Serves lyrics requests from the disk cache, falling back to the network.
///
/// Fetches block on network I/O, so they run on their own thread — a Slint
/// `Timer` callback runs on the UI thread, and blocking it for an HTTP
/// round-trip would freeze the card on every track change.
pub fn spawn_lyrics(
    req_rx: Receiver<LyricsRequest>,
    res_tx: Sender<(TrackId, Vec<LyricLine>)>,
) {
    thread::spawn(move || {
        let cache = match LyricsCache::new() {
            Ok(cache) => cache,
            Err(e) => {
                crate::log!("could not open lyrics cache: {e}");
                return;
            }
        };

        let user = UserLyrics::new()
            .inspect_err(|e| crate::log!("could not open user lyrics, skipping them: {e}"))
            .ok();
        for request in req_rx {
            let lines = load_lyrics(&cache, user.as_ref(), &request);
            if res_tx.send((request.track, lines)).is_err() {
                break;
            }
        }
    });
}

fn load_lyrics(cache: &LyricsCache, user: Option<&UserLyrics>, request: &LyricsRequest) -> Vec<LyricLine> {
    let (title, artist, duration_ms) = (&request.track.0, &request.track.1, request.track.2);
    if let Some(lines) = user.and_then(|user| user.get(title, artist)) {
        crate::log!("lyrics: using your lyrics for {title} - {artist}: {} lines", lines.len());
        return lines;
    }
    if !request.refresh
        && let Some(lines) = cache.get(title, artist, duration_ms)
        && !lines.is_empty()
    {
        crate::log!("lyrics: cache hit for {title} - {artist}: {} lines", lines.len());
        return lines;
    }

    match LyricsFetcher::fetch(title, artist, duration_ms, request.order) {
        Ok(lines) => {
            crate::log!(
                "lyrics: fetched {title} - {artist} ({duration_ms}ms): {} lines",
                lines.len()
            );
            if !lines.is_empty()
                && let Err(e) = cache.set(title, artist, duration_ms, &lines)
            {
                crate::log!("could not cache lyrics: {e}");
            }
            lines
        }
        Err(e) => {
            crate::log!("lyrics: fetch failed for {title} - {artist}: {e}");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(delta_percent: i8) -> MediaRequest {
        MediaRequest::Command(MediaCommand::AdjustVolume { delta_percent })
    }

    fn deltas(requests: &[MediaRequest]) -> Vec<Option<i8>> {
        requests
            .iter()
            .map(|r| match r {
                MediaRequest::Command(MediaCommand::AdjustVolume { delta_percent }) => {
                    Some(*delta_percent)
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_burst_of_volume_steps_becomes_one() {
        let merged = coalesce(vec![volume(5), volume(5), volume(5), volume(-5)]);
        assert_eq!(deltas(&merged), vec![Some(10)]);
    }

    #[test]
    fn other_requests_keep_their_place() {
        let merged = coalesce(vec![
            volume(5),
            MediaRequest::Command(MediaCommand::TogglePlayPause),
            volume(5),
            volume(5),
        ]);
        assert_eq!(deltas(&merged), vec![Some(5), None, Some(10)]);
    }

    #[test]
    fn a_merged_step_stays_in_range() {
        let merged = coalesce(vec![volume(100), volume(100)]);
        assert_eq!(deltas(&merged), vec![Some(100)]);
    }
}
