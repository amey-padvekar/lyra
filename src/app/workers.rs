//! Background threads. Neither may touch Slint state: results go back to the
//! UI thread over channels, drained by the frame timer in `app::run`.

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use crate::domain::NowPlaying;
use crate::lyrics::LyricLine;
use crate::lyrics::cache::LyricsCache;
use crate::lyrics::fetcher::LyricsFetcher;
use crate::media::{MediaCommand, MediaReader, MediaSource, PlatformReader};
use crate::playback::TrackId;

const POLL_INTERVAL: Duration = Duration::from_secs(1);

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
    req_rx: Receiver<MediaRequest>,
) {
    thread::spawn(move || {
        let mut reader = PlatformReader::new();
        let mut last_sources: Option<Vec<MediaSource>> = None;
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
                    if np_tx.send(np).is_err() {
                        break;
                    }
                }
                Ok(None) => {}
                Err(e) => crate::log!("media poll error: {e}"),
            }

            // Doubles as the poll interval, but returns the instant a command
            // arrives — so a button press acts immediately instead of waiting
            // out the rest of the tick, and the poll right after it refreshes
            // the card with the result.
            match req_rx.recv_timeout(POLL_INTERVAL) {
                Ok(MediaRequest::Command(command)) => {
                    if let Err(e) = reader.execute(command) {
                        crate::log!("media command {command:?} failed: {e}");
                    }
                }
                Ok(MediaRequest::SelectSource(id)) => {
                    crate::log!("media: following source {id:?}");
                    reader.set_preferred_source(id);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
}

/// Serves lyrics requests from the disk cache, falling back to the network.
///
/// Fetches block on network I/O, so they run on their own thread — a Slint
/// `Timer` callback runs on the UI thread, and blocking it for an HTTP
/// round-trip would freeze the card on every track change.
pub fn spawn_lyrics(
    req_rx: Receiver<TrackId>,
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

        for (title, artist, duration_ms) in req_rx {
            let lines = load_lyrics(&cache, &title, &artist, duration_ms);
            if res_tx.send(((title, artist, duration_ms), lines)).is_err() {
                break;
            }
        }
    });
}

fn load_lyrics(cache: &LyricsCache, title: &str, artist: &str, duration_ms: u64) -> Vec<LyricLine> {
    if let Some(lines) = cache.get(title, artist, duration_ms)
        && !lines.is_empty()
    {
        crate::log!("lyrics: cache hit for {title} - {artist}: {} lines", lines.len());
        return lines;
    }

    match LyricsFetcher::fetch(title, artist, duration_ms) {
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
