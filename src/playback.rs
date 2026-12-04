//! The playback hub: turns raw media polls, lyrics responses and seek requests
//! into one `PlaybackState` snapshot per frame.
//!
//! Pure — no threads, channels, or UI. Side effects the hub *wants* (fetch
//! lyrics for this track, send this seek to the player) come back as return
//! values for the caller to route. That keeps it unit-testable, and lets any
//! number of consumers (overlay today; mini-player, notifications, history
//! later) render from the same snapshot without each re-deriving it.

use std::time::Instant;

use crate::domain::NowPlaying;
use crate::lyrics::LyricLine;
use crate::media::MediaCommand;
use crate::sync::engine::SyncEngine;

/// `(title, artist, duration_ms)` — what lyrics are looked up by.
pub type TrackId = (String, String, u64);

/// Identity is (title, artist) only, not duration_ms: some GSMTC sources
/// (notably browser-based players) report a duration that jitters by a few ms
/// poll-to-poll, which would otherwise look like a new track on every poll —
/// clearing lyrics continuously and discarding every fetch response before it
/// ever lands, because by the time it arrives `current_track` has already
/// "changed" again.
pub fn same_track(a: &TrackId, b: &TrackId) -> bool {
    a.0 == b.0 && a.1 == b.1
}

/// Everything a view needs to draw the current moment. `Default` is the
/// "nothing playing yet" state and matches the Slint properties' defaults.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaybackState {
    pub title: String,
    pub artist: String,
    pub is_playing: bool,
    pub can_play_pause: bool,
    pub can_next: bool,
    pub can_previous: bool,
    /// Already folded with "has a real duration": a source with no duration
    /// has no position to seek *to*, whatever it claims about the capability.
    pub can_seek: bool,
    /// Display name of the app playing, when the platform says.
    pub source: Option<String>,
    /// Player volume 0.0–1.0, `None` where unsupported.
    pub volume: Option<f32>,
    pub previous_line: String,
    pub line: String,
    pub next_line: String,
    pub position_ms: u64,
    pub duration_ms: u64,
}

pub struct PlaybackController {
    engine: SyncEngine,
    current_track: Option<TrackId>,
    state: PlaybackState,
}

impl Default for PlaybackController {
    fn default() -> Self {
        Self::new()
    }
}

impl PlaybackController {
    pub fn new() -> Self {
        Self {
            engine: SyncEngine::new(),
            current_track: None,
            state: PlaybackState::default(),
        }
    }

    /// Feed one media poll. Returns the track to fetch lyrics for when this
    /// poll is a new track.
    pub fn on_now_playing(&mut self, np: NowPlaying) -> Option<TrackId> {
        let track_id = (np.title.clone(), np.artist.clone(), np.duration_ms);
        let changed = self
            .current_track
            .as_ref()
            .is_none_or(|current| !same_track(current, &track_id));

        let lyrics_request = if changed {
            crate::log!(
                "track changed: {} - {} ({}ms)",
                track_id.0,
                track_id.1,
                track_id.2
            );
            self.engine.set_lyrics(Vec::new());
            self.state.title = np.title.clone();
            self.state.artist = np.artist.clone();
            self.current_track = Some(track_id.clone());
            Some(track_id)
        } else {
            None
        };

        // Refreshed every poll, not just on track change: play state and which
        // transports the source honours can both change mid-track.
        self.state.is_playing = np.is_playing;
        self.state.can_play_pause = np.can_play_pause;
        self.state.can_next = np.can_next;
        self.state.can_previous = np.can_previous;
        self.state.can_seek = np.can_seek && np.duration_ms > 0;
        self.state.source.clone_from(&np.source);
        self.state.volume = np.volume;

        self.engine.on_poll(np);
        lyrics_request
    }

    /// Feed a lyrics response. Responses for a track that is no longer
    /// playing are dropped; returns whether these lines were applied.
    pub fn on_lyrics(&mut self, track_id: &TrackId, lines: Vec<LyricLine>) -> bool {
        match &self.current_track {
            Some(current) if same_track(current, track_id) => {
                crate::log!("lyrics: applying {} lines to engine", lines.len());
                self.engine.set_lyrics(lines);
                true
            }
            _ => {
                crate::log!(
                    "lyrics: discarding stale response for {} - {}",
                    track_id.0,
                    track_id.1
                );
                false
            }
        }
    }

    /// A click on the progress bar, as a 0.0–1.0 fraction of the track.
    /// Applied locally first so views move this frame rather than a poll
    /// interval later; the source's next report corrects it if the seek was
    /// refused. Returns the command to forward to the player, if any.
    pub fn seek_to_fraction(&mut self, fraction: f32, now: Instant) -> Option<MediaCommand> {
        let duration_ms = self.engine.duration_ms();
        if duration_ms == 0 {
            return None;
        }
        let position_ms = (f64::from(fraction).clamp(0.0, 1.0) * duration_ms as f64) as u64;
        crate::log!("seek requested: {position_ms}ms of {duration_ms}ms");
        self.engine.seek_to(position_ms, now);
        Some(MediaCommand::Seek { position_ms })
    }

    /// Advance to `now` and return the snapshot to render.
    pub fn state(&mut self, now: Instant) -> &PlaybackState {
        self.state.line = self.engine.tick(now).unwrap_or_default();
        self.state.next_line.clear();
        self.state.next_line.push_str(self.engine.next_line());
        self.state.previous_line.clear();
        self.state.previous_line.push_str(self.engine.previous_line());
        self.state.position_ms = self.engine.position_ms(now);
        self.state.duration_ms = self.engine.duration_ms();
        &self.state
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn np(title: &str, artist: &str, duration_ms: u64, position_ms: u64, now: Instant) -> NowPlaying {
        NowPlaying {
            title: title.into(),
            artist: artist.into(),
            duration_ms,
            is_playing: true,
            position_ms,
            received_at: now,
            can_play_pause: true,
            can_next: true,
            can_previous: false,
            can_seek: true,
            source: None,
            volume: None,
        }
    }

    fn lines() -> Vec<LyricLine> {
        vec![
            LyricLine { time_ms: 0, text: "one".into() },
            LyricLine { time_ms: 10_000, text: "two".into() },
            LyricLine { time_ms: 20_000, text: "three".into() },
        ]
    }

    #[test]
    fn first_poll_requests_lyrics_and_sets_metadata() {
        let now = Instant::now();
        let mut hub = PlaybackController::new();
        let request = hub.on_now_playing(np("Song", "Artist", 180_000, 0, now));
        assert_eq!(request, Some(("Song".into(), "Artist".into(), 180_000)));

        let state = hub.state(now);
        assert_eq!(state.title, "Song");
        assert_eq!(state.artist, "Artist");
        assert!(state.is_playing && state.can_next && !state.can_previous);
    }

    #[test]
    fn same_track_with_jittering_duration_does_not_refetch() {
        let now = Instant::now();
        let mut hub = PlaybackController::new();
        hub.on_now_playing(np("Song", "Artist", 180_000, 0, now));
        assert_eq!(hub.on_now_playing(np("Song", "Artist", 180_004, 1_000, now)), None);
    }

    #[test]
    fn new_track_clears_lyrics_and_refetches() {
        let now = Instant::now();
        let mut hub = PlaybackController::new();
        let first = hub.on_now_playing(np("A", "X", 180_000, 0, now)).unwrap();
        hub.on_lyrics(&first, lines());
        assert_eq!(hub.state(now).line, "one");

        assert!(hub.on_now_playing(np("B", "X", 200_000, 0, now)).is_some());
        assert_eq!(hub.state(now).line, "");
        assert_eq!(hub.state(now).title, "B");
    }

    #[test]
    fn stale_lyrics_are_discarded() {
        let now = Instant::now();
        let mut hub = PlaybackController::new();
        let old = hub.on_now_playing(np("A", "X", 180_000, 0, now)).unwrap();
        hub.on_now_playing(np("B", "X", 180_000, 0, now));
        assert!(!hub.on_lyrics(&old, lines()));
        assert_eq!(hub.state(now).line, "");
    }

    #[test]
    fn lyrics_tolerate_duration_jitter_between_request_and_response() {
        let now = Instant::now();
        let mut hub = PlaybackController::new();
        hub.on_now_playing(np("A", "X", 180_000, 0, now));
        assert!(hub.on_lyrics(&("A".into(), "X".into(), 180_003), lines()));
    }

    #[test]
    fn state_reports_current_and_next_line() {
        let now = Instant::now();
        let mut hub = PlaybackController::new();
        let id = hub.on_now_playing(np("A", "X", 180_000, 12_000, now)).unwrap();
        hub.on_lyrics(&id, lines());
        let state = hub.state(now);
        assert_eq!(state.previous_line, "one");
        assert_eq!(state.line, "two");
        assert_eq!(state.next_line, "three");
        assert_eq!(state.duration_ms, 180_000);
    }

    #[test]
    fn seek_maps_fraction_to_position_and_clamps() {
        let now = Instant::now();
        let mut hub = PlaybackController::new();
        hub.on_now_playing(np("A", "X", 200_000, 0, now));

        assert!(matches!(
            hub.seek_to_fraction(0.25, now),
            Some(MediaCommand::Seek { position_ms: 50_000 })
        ));
        assert_eq!(hub.state(now).position_ms, 50_000);
        assert!(matches!(
            hub.seek_to_fraction(7.0, now),
            Some(MediaCommand::Seek { position_ms: 200_000 })
        ));
    }

    #[test]
    fn seek_without_duration_is_ignored_and_not_seekable() {
        let now = Instant::now();
        let mut hub = PlaybackController::new();
        hub.on_now_playing(np("Live", "Radio", 0, 0, now));
        assert!(hub.seek_to_fraction(0.5, now).is_none());
        assert!(!hub.state(now).can_seek);
    }
}
