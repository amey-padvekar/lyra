//! The "Find lyrics" window: searches every provider for the playing song,
//! previews a result, and hands the chosen lyrics back to the app, which
//! saves them as the song's own lyrics.
//!
//! Searches run on a short-lived thread (blocking `ureq`) and come back
//! through a channel that a timer on the UI thread drains, so no Slint state
//! is touched off the UI thread.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::presenter::format_mmss;
use super::{LyricsSearch, PreviewLine, SearchResult, screen};
use crate::lyrics::fetcher::{Candidate, CandidateKind, TrackQuery, default_search_text, search_all};
use crate::lyrics::user::lines_from_text;
use crate::playback::TrackId;

/// Matches `title` in `LyricsSearch` (main.slint).
const WINDOW_TITLE: &str = "Find lyrics";

/// Lines shown in the preview: enough to recognise the song.
const PREVIEW_LINES: usize = 40;

type SearchReply = (u64, anyhow::Result<Vec<Candidate>>);

#[derive(Default)]
struct State {
    /// The song the window is finding lyrics for.
    track: Option<TrackId>,
    candidates: Vec<Candidate>,
    /// Bumped per search, so a slow earlier search can't overwrite a later one.
    generation: u64,
}

pub struct LyricsSearchWindow {
    window: LyricsSearch,
    state: Rc<RefCell<State>>,
    reply_tx: mpsc::Sender<SearchReply>,
    _poll: slint::Timer,
}

impl LyricsSearchWindow {
    pub fn new() -> Result<Self, slint::PlatformError> {
        let window = LyricsSearch::new()?;
        // Without this the backend opens the window at its minimum size.
        window.window().set_size(slint::LogicalSize::new(760.0, 500.0));
        let state = Rc::new(RefCell::new(State::default()));
        let (reply_tx, reply_rx) = mpsc::channel::<SearchReply>();

        let poll = slint::Timer::default();
        {
            let weak = window.as_weak();
            let state = state.clone();
            poll.start(slint::TimerMode::Repeated, Duration::from_millis(100), move || {
                for (generation, reply) in reply_rx.try_iter() {
                    let Some(ui) = weak.upgrade() else { return };
                    show_results(&ui, &mut state.borrow_mut(), generation, reply);
                }
            });
        }

        {
            let weak = window.as_weak();
            let state = state.clone();
            let tx = reply_tx.clone();
            window.on_search(move |text| {
                if let Some(ui) = weak.upgrade() {
                    start_search(&ui, &mut state.borrow_mut(), &text, tx.clone());
                }
            });
        }
        {
            let weak = window.as_weak();
            let state = state.clone();
            window.on_pick(move |index| {
                if let Some(ui) = weak.upgrade() {
                    pick(&ui, &state.borrow(), index);
                }
            });
        }
        {
            let weak = window.as_weak();
            window.on_cancel(move || {
                if let Some(ui) = weak.upgrade() {
                    let _ = ui.hide();
                }
            });
        }

        Ok(Self {
            window,
            state,
            reply_tx,
            _poll: poll,
        })
    }

    /// Opens the window for `track`, with a first search already running.
    pub fn open(&self, track: TrackId) {
        let query = default_search_text(&track.0, &track.1);
        {
            let mut state = self.state.borrow_mut();
            state.track = Some(track);
            self.window.set_query(query.as_str().into());
            start_search(&self.window, &mut state, &query, self.reply_tx.clone());
        }
        match self.window.show() {
            // Next turn of the event loop, once the native window exists.
            Ok(()) => slint::Timer::single_shot(Duration::from_millis(50), || {
                screen::focus_window(WINDOW_TITLE)
            }),
            Err(e) => crate::log!("could not open the lyrics search: {e}"),
        }
    }

    /// "Use these lyrics": the song and the chosen lyrics' text (LRC or
    /// plain). The window closes first.
    pub fn on_choose(&self, handler: impl Fn(TrackId, String) + 'static) {
        let weak = self.window.as_weak();
        let state = self.state.clone();
        self.window.on_use_selected(move || {
            let Some(ui) = weak.upgrade() else { return };
            let state = state.borrow();
            let chosen = usize::try_from(ui.get_selected()).ok().and_then(|i| state.candidates.get(i));
            if let (Some(track), Some(chosen)) = (state.track.clone(), chosen) {
                let _ = ui.hide();
                handler(track, chosen.text.clone());
            }
        });
    }

    /// "Load .lrc file…": the window closes and the caller opens the picker.
    pub fn on_load_file(&self, handler: impl Fn() + 'static) {
        let weak = self.window.as_weak();
        self.window.on_load_file(move || {
            if let Some(ui) = weak.upgrade() {
                let _ = ui.hide();
            }
            handler();
        });
    }
}

fn start_search(ui: &LyricsSearch, state: &mut State, text: &str, tx: mpsc::Sender<SearchReply>) {
    let Some(track) = state.track.clone() else { return };
    state.generation += 1;
    state.candidates.clear();
    let generation = state.generation;
    ui.set_results(ModelRc::new(VecModel::from(Vec::<SearchResult>::new())));
    ui.set_preview(ModelRc::new(VecModel::from(Vec::<PreviewLine>::new())));
    ui.set_selected(-1);
    ui.set_searching(true);
    ui.set_status("Searching every lyrics source…".into());

    let text = text.to_string();
    let spawned = std::thread::Builder::new().name("lyrics-search".into()).spawn(move || {
        let query = TrackQuery {
            title: &track.0,
            artist: &track.1,
            duration_ms: track.2,
        };
        let _ = tx.send((generation, search_all(&text, &query)));
    });
    if let Err(e) = spawned {
        crate::log!("could not start a lyrics search: {e}");
        ui.set_searching(false);
        ui.set_status("Could not search.".into());
    }
}

fn show_results(ui: &LyricsSearch, state: &mut State, generation: u64, reply: anyhow::Result<Vec<Candidate>>) {
    if generation != state.generation {
        return;
    }
    ui.set_searching(false);
    let candidates = match reply {
        Ok(candidates) => candidates,
        Err(e) => {
            crate::log!("lyrics search failed: {e}");
            ui.set_status("Could not reach the lyrics sources. Check the connection and search again.".into());
            return;
        }
    };
    let duration_ms = state.track.as_ref().map_or(0, |t| t.2);
    let rows: Vec<SearchResult> = candidates
        .iter()
        .map(|c| SearchResult {
            title: c.title.as_str().into(),
            meta: meta(c, duration_ms).into(),
            kind: match c.kind {
                CandidateKind::WordSynced => 0,
                CandidateKind::Synced => 1,
                CandidateKind::Plain => 2,
            },
        })
        .collect();
    ui.set_results(ModelRc::new(VecModel::from(rows)));
    state.candidates = candidates;
    if state.candidates.is_empty() {
        ui.set_status("Nothing found. Try fewer words, or just the title.".into());
    } else {
        pick(ui, state, 0);
    }
}

fn pick(ui: &LyricsSearch, state: &State, index: i32) {
    let Some(chosen) = usize::try_from(index).ok().and_then(|i| state.candidates.get(i)) else {
        return;
    };
    ui.set_selected(index);
    ui.set_preview(ModelRc::new(VecModel::from(preview(chosen))));
    ui.set_status(
        match chosen.kind {
            CandidateKind::WordSynced => "Word timings included: karaoke highlighting will work.",
            CandidateKind::Synced => "Line timings only: lines sync, words don't.",
            CandidateKind::Plain => "Text only: Lyra will show the unsynced-lyrics notice for this one.",
        }
        .into(),
    );
}

fn preview(candidate: &Candidate) -> Vec<PreviewLine> {
    if candidate.kind == CandidateKind::Plain {
        return candidate
            .text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .take(PREVIEW_LINES)
            .map(|line| PreviewLine {
                time: SharedString::new(),
                text: line.into(),
            })
            .collect();
    }
    lines_from_text(&candidate.text)
        .into_iter()
        .filter(|line| !line.text.trim().is_empty())
        .take(PREVIEW_LINES)
        .map(|line| PreviewLine {
            time: format_mmss(line.time_ms).into(),
            text: line.text.into(),
        })
        .collect()
}

/// "Artist · 4:18 · same length · LRCLIB"
fn meta(candidate: &Candidate, playing_ms: u64) -> String {
    let mut parts = vec![candidate.artist.clone()];
    if candidate.duration_ms > 0 {
        parts.push(format_mmss(candidate.duration_ms));
        if playing_ms > 0 {
            parts.push(length_difference(candidate.duration_ms, playing_ms));
        }
    }
    parts.push(candidate.provider.to_string());
    parts.retain(|part| !part.is_empty());
    parts.join(" · ")
}

fn length_difference(candidate_ms: u64, playing_ms: u64) -> String {
    let seconds = (candidate_ms as i64 - playing_ms as i64) as f64 / 1_000.0;
    let rounded = seconds.abs().round() as u64;
    match rounded {
        0 => "same length".to_string(),
        1..=2 => format!("{rounded} s off"),
        _ if seconds > 0.0 => format!("{rounded} s longer"),
        _ => format!("{rounded} s shorter"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_differences_read_naturally() {
        assert_eq!(length_difference(258_000, 258_400), "same length");
        assert_eq!(length_difference(257_000, 258_000), "1 s off");
        assert_eq!(length_difference(302_000, 258_000), "44 s longer");
        assert_eq!(length_difference(200_000, 258_000), "58 s shorter");
    }

    #[test]
    fn meta_skips_what_the_provider_doesnt_say() {
        let candidate = Candidate {
            provider: "lyrics.ovh",
            title: "Song".into(),
            artist: "Artist".into(),
            duration_ms: 0,
            kind: CandidateKind::Plain,
            text: String::new(),
        };
        assert_eq!(meta(&candidate, 200_000), "Artist · lyrics.ovh");
    }
}
