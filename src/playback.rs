//! The playback hub: turns raw media polls, lyrics responses and seek requests
//! into one `PlaybackState` snapshot per frame.
//!
//! Pure — no threads, channels, or UI. Side effects the hub *wants* (fetch
//! lyrics for this track, send this seek to the player) come back as return
//! values for the caller to route. That keeps it unit-testable, and lets any
//! number of consumers (overlay today; mini-player, notifications, history
//! later) render from the same snapshot without each re-deriving it.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::domain::NowPlaying;
use crate::artwork::Artwork;
use crate::lyrics::LyricLine;
use crate::lyrics::words::estimate_word_timings;
use crate::settings::KaraokeMode;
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

/// How much one "earlier" / "later" moves the lyrics.
pub const OFFSET_STEP_MS: i64 = 500;
/// Nudges past this are almost certainly the wrong lyrics, not bad timing.
const OFFSET_LIMIT_MS: i64 = 30_000;
/// How long `PlaybackState::notice` reports a timing change.
const NOTICE_DURATION: Duration = Duration::from_millis(1_500);

/// A request to change the playing song's lyrics timing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OffsetChange {
    Earlier,
    Later,
    Reset,
}

/// The settings key a song's timing offset is saved under. Case-folded so a
/// source that changes capitalisation between plays still finds it; identity
/// otherwise matches `same_track`.
pub fn offset_key(title: &str, artist: &str) -> String {
    format!("{}\u{1f}{}", artist.trim().to_lowercase(), title.trim().to_lowercase())
}

/// "0.5", "1", "1.5": seconds with a decimal only when it isn't whole.
fn format_seconds(ms: i64) -> String {
    let ms = ms.abs();
    if ms % 1_000 == 0 {
        format!("{}", ms / 1_000)
    } else {
        format!("{:.1}", ms as f64 / 1_000.0)
    }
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
    /// The current line split into words, when its lyrics have word timings
    /// (karaoke); empty otherwise. Joined, they make up `line`.
    pub words: Vec<String>,
    /// How many of `words` have been sung.
    pub sung_words: usize,
    /// Every line of the song's lyrics, for views that show more than three
    /// lines or let the user scroll. Shared, not copied, frame to frame;
    /// `lyrics_generation` changes whenever it is replaced.
    pub all_lines: Arc<Vec<String>>,
    pub lyrics_generation: u64,
    /// Index of `line` in `all_lines`; `None` before the first line.
    pub line_index: Option<usize>,
    /// The playing track's cover, once the media worker has found one.
    pub artwork: Option<Arc<Artwork>>,
    pub next_line: String,
    pub position_ms: u64,
    pub duration_ms: u64,
    /// The playing song's timing offset (positive = lyrics earlier).
    pub offset_ms: i64,
    /// Every source was asked and none had lyrics for this song.
    pub lyrics_missing: bool,
    /// A short status to show in place of the track info for a moment, e.g.
    /// "Lyrics 0.5 s earlier"; empty the rest of the time.
    pub notice: String,
}

pub struct PlaybackController {
    engine: SyncEngine,
    current_track: Option<TrackId>,
    state: PlaybackState,
    /// Saved per-song offsets, by `offset_key`.
    offsets: BTreeMap<String, i64>,
    /// When the playing song's offset last changed, for `notice`.
    offset_changed_at: Option<Instant>,
    /// Whether lines carry word timings: real, estimated, or none.
    karaoke: KaraokeMode,
    /// The playing song's lyrics as found, before any estimated word timings,
    /// so switching the estimate off can restore them.
    raw_lyrics: Vec<LyricLine>,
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
            offsets: BTreeMap::new(),
            offset_changed_at: None,
            karaoke: KaraokeMode::WordTimedOnly,
            raw_lyrics: Vec::new(),
        }
    }

    /// Switches karaoke for every song, only word-timed lyrics, or off,
    /// including for the song playing now.
    pub fn set_karaoke(&mut self, mode: KaraokeMode) {
        if self.karaoke != mode {
            self.karaoke = mode;
            self.apply_lyrics();
        }
    }

    fn apply_lyrics(&mut self) {
        let mut lines = self.raw_lyrics.clone();
        match self.karaoke {
            KaraokeMode::AllSongs => lines = estimate_word_timings(lines, self.engine.duration_ms()),
            KaraokeMode::WordTimedOnly => {}
            KaraokeMode::Off => lines.iter_mut().for_each(|line| line.words.clear()),
        }
        self.engine.set_lyrics(lines);
    }

    /// The song playing now, as lyrics are looked up by.
    pub fn current_track(&self) -> Option<&TrackId> {
        self.current_track.as_ref()
    }

    /// The saved per-song offsets, applied to a song whenever it starts.
    pub fn set_saved_offsets(&mut self, offsets: BTreeMap<String, i64>) {
        self.offsets = offsets;
    }

    /// Moves the playing song's lyrics timing. Returns the song's
    /// `offset_key` and its new offset for the caller to save (0 = remove),
    /// or `None` when nothing is playing.
    pub fn change_offset(&mut self, change: OffsetChange, now: Instant) -> Option<(String, i64)> {
        let (title, artist, _) = self.current_track.as_ref()?;
        let key = offset_key(title, artist);
        let offset = match change {
            OffsetChange::Earlier => self.state.offset_ms + OFFSET_STEP_MS,
            OffsetChange::Later => self.state.offset_ms - OFFSET_STEP_MS,
            OffsetChange::Reset => 0,
        }
        .clamp(-OFFSET_LIMIT_MS, OFFSET_LIMIT_MS);
        crate::log!("lyrics offset for {title} - {artist}: {offset}ms");
        if offset == 0 {
            self.offsets.remove(&key);
        } else {
            self.offsets.insert(key.clone(), offset);
        }
        self.apply_offset(offset);
        self.offset_changed_at = Some(now);
        Some((key, offset))
    }

    fn set_all_lines(&mut self, lines: &[LyricLine]) {
        self.state.all_lines = Arc::new(lines.iter().map(|line| line.text.clone()).collect());
        self.state.lyrics_generation += 1;
    }

    fn apply_offset(&mut self, offset_ms: i64) {
        self.state.offset_ms = offset_ms;
        self.engine.set_offset_ms(offset_ms);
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
            self.raw_lyrics.clear();
            self.state.artwork = None;
            self.set_all_lines(&[]);
            let saved = self.offsets.get(&offset_key(&np.title, &np.artist)).copied();
            self.apply_offset(saved.unwrap_or(0));
            self.offset_changed_at = None;
            self.state.lyrics_missing = false;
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
                self.state.lyrics_missing = lines.is_empty();
                self.set_all_lines(&lines);
                self.raw_lyrics = lines;
                self.apply_lyrics();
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

    /// The media worker's cover for a track. Ignored if another track has
    /// started since; `None` means the track has none.
    pub fn on_artwork(&mut self, title: &str, artist: &str, artwork: Option<Arc<Artwork>>) {
        if let Some((current_title, current_artist, _)) = &self.current_track
            && current_title == title
            && current_artist == artist
        {
            self.state.artwork = artwork;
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
        let words = self.engine.current_words();
        // Compared before copying: the words only change with the line.
        if self.state.words.len() != words.len()
            || self.state.words.iter().zip(words).any(|(a, b)| *a != b.text)
        {
            self.state.words = words.iter().map(|w| w.text.clone()).collect();
        }
        self.state.sung_words = self.engine.sung_words();
        self.state.line_index = self.engine.active_index();
        self.state.next_line.clear();
        self.state.next_line.push_str(self.engine.next_line());
        self.state.previous_line.clear();
        self.state.previous_line.push_str(self.engine.previous_line());
        self.state.position_ms = self.engine.position_ms(now);
        self.state.duration_ms = self.engine.duration_ms();
        self.state.notice = match self.offset_changed_at {
            Some(at) if now.saturating_duration_since(at) < NOTICE_DURATION => {
                let offset = self.state.offset_ms;
                match offset.signum() {
                    1 => format!("Lyrics {} s earlier", format_seconds(offset)),
                    -1 => format!("Lyrics {} s later", format_seconds(offset)),
                    _ => "Lyrics timing reset".to_string(),
                }
            }
            _ => String::new(),
        };
        &self.state
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::LyricWord;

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
            LyricLine::new(0, "one".into()),
            LyricLine::new(10_000, "two".into()),
            LyricLine::new(20_000, "three".into()),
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

    #[test]
    fn offset_is_saved_per_song_and_reapplied() {
        let now = Instant::now();
        let mut hub = PlaybackController::new();
        let id = hub.on_now_playing(np("A", "X", 180_000, 9_600, now)).unwrap();
        hub.on_lyrics(&id, lines());
        assert_eq!(hub.state(now).line, "one");

        let (key, offset) = hub.change_offset(OffsetChange::Earlier, now).unwrap();
        assert_eq!((key.as_str(), offset), (offset_key("A", "X").as_str(), 500));
        let state = hub.state(now);
        assert_eq!(state.line, "two");
        assert_eq!(state.notice, "Lyrics 0.5 s earlier");
        assert_eq!(hub.state(now + NOTICE_DURATION).notice, "");

        // Another song starts with no offset; coming back restores it.
        hub.on_now_playing(np("B", "X", 180_000, 0, now));
        assert_eq!(hub.state(now).offset_ms, 0);
        hub.on_now_playing(np("a", "x", 180_000, 0, now));
        assert_eq!(hub.state(now).offset_ms, 500);
    }

    #[test]
    fn offset_reset_and_later() {
        let now = Instant::now();
        let mut hub = PlaybackController::new();
        assert!(hub.change_offset(OffsetChange::Later, now).is_none());
        hub.on_now_playing(np("A", "X", 180_000, 0, now));
        hub.change_offset(OffsetChange::Later, now);
        hub.change_offset(OffsetChange::Later, now);
        hub.change_offset(OffsetChange::Later, now);
        assert_eq!(hub.state(now).notice, "Lyrics 1.5 s later");
        assert_eq!(hub.change_offset(OffsetChange::Reset, now).unwrap().1, 0);
        assert_eq!(hub.state(now).notice, "Lyrics timing reset");
    }


    #[test]
    fn empty_lyrics_response_marks_the_song_missing_until_the_next_song() {
        let now = Instant::now();
        let mut hub = PlaybackController::new();
        let id = hub.on_now_playing(np("A", "X", 180_000, 0, now)).unwrap();
        assert!(!hub.state(now).lyrics_missing);
        hub.on_lyrics(&id, Vec::new());
        assert!(hub.state(now).lyrics_missing);
        hub.on_lyrics(&id, lines());
        assert!(!hub.state(now).lyrics_missing);
        hub.on_lyrics(&id, Vec::new());
        hub.on_now_playing(np("B", "X", 180_000, 0, now));
        assert!(!hub.state(now).lyrics_missing);
    }


    #[test]
    fn state_shares_all_lines_and_the_current_index() {
        let now = Instant::now();
        let mut hub = PlaybackController::new();
        let id = hub.on_now_playing(np("A", "X", 180_000, 12_000, now)).unwrap();
        let before = hub.state(now).lyrics_generation;
        hub.on_lyrics(&id, lines());
        let state = hub.state(now);
        assert_ne!(state.lyrics_generation, before);
        assert_eq!(state.all_lines.as_slice(), ["one", "two", "three"]);
        assert_eq!(state.line_index, Some(1));
        let generation = state.lyrics_generation;
        assert_eq!(hub.state(now).lyrics_generation, generation);
    }


    #[test]
    fn karaoke_modes_switch_word_timings() {
        let now = Instant::now();
        let mut hub = PlaybackController::new();
        let id = hub.on_now_playing(np("A", "X", 180_000, 12_000, now)).unwrap();
        hub.on_lyrics(&id, vec![LyricLine::new(10_000, "two words".into()), LyricLine::new(20_000, "next".into())]);
        assert!(hub.state(now).words.is_empty());
        hub.set_karaoke(KaraokeMode::AllSongs);
        assert_eq!(hub.state(now).words, ["two ", "words"]);
        hub.set_karaoke(KaraokeMode::WordTimedOnly);
        assert!(hub.state(now).words.is_empty());
    }

    #[test]
    fn karaoke_off_drops_real_word_timings_too() {
        let now = Instant::now();
        let mut hub = PlaybackController::new();
        let id = hub.on_now_playing(np("A", "X", 180_000, 12_000, now)).unwrap();
        let mut line = LyricLine::new(10_000, "two words".into());
        line.words = vec![
            LyricWord { time_ms: 10_000, text: "two ".into() },
            LyricWord { time_ms: 11_000, text: "words".into() },
        ];
        hub.on_lyrics(&id, vec![line]);
        assert_eq!(hub.state(now).words.len(), 2);
        hub.set_karaoke(KaraokeMode::Off);
        assert!(hub.state(now).words.is_empty());
        hub.set_karaoke(KaraokeMode::WordTimedOnly);
        assert_eq!(hub.state(now).words.len(), 2);
    }


    #[test]
    fn artwork_follows_the_track() {
        let now = Instant::now();
        let mut hub = PlaybackController::new();
        hub.on_now_playing(np("A", "X", 180_000, 0, now)).unwrap();
        let cover = Arc::new(Artwork {
            pixels: slint::SharedPixelBuffer::new(1, 1),
            palette: crate::artwork::Palette::default(),
        });
        hub.on_artwork("Other", "X", Some(cover.clone()));
        assert!(hub.state(now).artwork.is_none());
        hub.on_artwork("A", "X", Some(cover.clone()));
        assert_eq!(hub.state(now).artwork, Some(cover));
        hub.on_now_playing(np("B", "X", 180_000, 0, now)).unwrap();
        assert!(hub.state(now).artwork.is_none());
    }

}
