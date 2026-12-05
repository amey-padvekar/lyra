//! Draws a `PlaybackState` onto the overlay card, including the three-row
//! lyric animation. The only place that knows the card's Slint property layout.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{LyricStyle, MainWindow, theme};
use crate::playback::PlaybackState;
use crate::settings::{AppearanceSettings, ColourMode, LyricAlign};

/// `LyricRow` role values, kept in sync with the `role` contract documented
/// on `LyricRow` in `main.slint`.
const ROLE_CURRENT: i32 = 0;
const ROLE_NEXT: i32 = 1;
const ROLE_ENTERING: i32 = 2;
const ROLE_PREVIOUS: i32 = 3;
const ROLE_EXITING: i32 = 4;

/// Matches `LyricRow`'s animation duration: how long the retiring row takes
/// to fade out above before it can be reused below.
const LYRIC_EXIT_MS: u64 = 280;
/// How long a row parked in the hidden "entering" role sits there before
/// animating up into "next". Just needs to span at least one rendered frame,
/// so the animation has a starting point to move *from*.
const LYRIC_ENTER_DELAY_MS: u64 = 32;

pub struct OverlayPresenter {
    weak: slint::Weak<MainWindow>,
    /// The lyrics notice on screen, if any.
    notice: &'static str,
    /// Whether the scroll-back list holds the song (not while a notice shows).
    shown_listable: bool,
    look: AppearanceSettings,
    /// Set when `look` changes, so the theme is rewritten on the next frame.
    look_changed: bool,
    /// What the card currently shows; starts equal to the Slint defaults so
    /// only real changes get written.
    shown: PlaybackState,
    last_line: Option<String>,
    last_next_line: Option<String>,
    /// Which of the three Slint rows plays "current". The row after it (mod 3)
    /// plays "next" and the one before it "previous"; an advance moves this
    /// on by one, so every row's role rotates and its text stays put.
    current_slot: usize,
    /// Bumped on every lyric change. A delayed hand-off whose generation is
    /// stale belongs to a superseded change and does nothing.
    generation: Rc<Cell<u64>>,
    /// False while the "next" row is still being recycled (fading out above,
    /// then re-entering below). An advance in that window can't promote it,
    /// so it snaps instead.
    next_in_place: Rc<Cell<bool>>,
}

impl OverlayPresenter {
    pub fn new(weak: slint::Weak<MainWindow>) -> Self {
        Self {
            weak,
            notice: "",
            shown_listable: true,
            look: AppearanceSettings::default(),
            look_changed: false,
            shown: PlaybackState::default(),
            last_line: None,
            last_next_line: None,
            // Matches the Slint defaults: row 1 current, row 2 next, row 0
            // previous.
            current_slot: 1,
            generation: Rc::new(Cell::new(0)),
            next_in_place: Rc::new(Cell::new(true)),
        }
    }

    /// Lines beyond previous and next on each side: 0, 1 or 2.
    pub fn set_extra_lines(&self, extra: i32) {
        if let Some(ui) = self.weak.upgrade() {
            ui.set_extra_lines(extra);
        }
    }

    /// Colours, highlight, opacity, lyric size and alignment; applied on
    /// the next frame.
    pub fn set_look(&mut self, look: &AppearanceSettings) {
        self.look = look.clone();
        self.look_changed = true;
    }

    pub fn render(&mut self, state: &PlaybackState) {
        let Some(ui) = self.weak.upgrade() else {
            return;
        };

        // Read before the theme step clears it: karaoke's colours follow it.
        let restyled = self.look_changed;
        if self.look_changed || self.shown.artwork != state.artwork {
            let artwork = state.artwork.as_deref();
            ui.set_has_artwork(artwork.is_some());
            ui.set_artwork(theme::image_of(artwork));
            theme::apply(&ui, theme::palette_for(artwork, &self.look), self.look.card_opacity, self.look.colours == ColourMode::Light);
        }
        if self.look_changed {
            let (current, previous, next) = self.look.lyrics_size.sizes();
            let style = ui.global::<LyricStyle>();
            style.set_current_size(current);
            style.set_previous_size(previous);
            style.set_next_size(next);
            ui.set_font_family(self.look.font.family().into());
            ui.set_user_align(match self.look.alignment {
                LyricAlign::Left => 0,
                LyricAlign::Centre => 1,
                LyricAlign::Right => 2,
            });
            self.look_changed = false;
        }

        if self.shown.title != state.title {
            ui.set_track_title(state.title.as_str().into());
        }
        if self.shown.artist != state.artist {
            ui.set_track_artist(state.artist.as_str().into());
        }
        if self.shown.source != state.source {
            ui.set_source_label(state.source.as_deref().unwrap_or_default().into());
        }
        if self.shown.notice != state.notice {
            ui.set_status(state.notice.as_str().into());
        }
        ui.set_is_playing(state.is_playing);
        ui.set_can_play_pause(state.can_play_pause);
        ui.set_can_next(state.can_next);
        ui.set_can_previous(state.can_previous);
        ui.set_can_seek(state.can_seek);

        let notice = if state.lyrics_missing {
            "No lyrics found for this song"
        } else if is_unsynced(&state.line) {
            "Only unsynced lyrics found for this song"
        } else {
            ""
        };
        if notice != self.notice {
            ui.set_lyrics_notice(notice.into());
            ui.set_lyrics_actions(!notice.is_empty());
            self.notice = notice;
        }

        self.render_lyrics(&ui, &state.previous_line, &state.line, &state.next_line);

        // Unsynced lyrics are one line of the whole song: nothing to list.
        let listable = notice.is_empty();
        if self.shown.lyrics_generation != state.lyrics_generation || self.shown_listable != listable {
            let lines: Vec<SharedString> = if listable {
                state.all_lines.iter().map(SharedString::from).collect()
            } else {
                Vec::new()
            };
            ui.set_all_lines(ModelRc::new(VecModel::from(lines)));
            self.shown_listable = listable;
        }
        if self.shown.line_index != state.line_index
            || self.shown.lyrics_generation != state.lyrics_generation
        {
            ui.set_current_index(state.line_index.map_or(-1, |i| i as i32));
            let at = |offset: isize| -> SharedString {
                state
                    .line_index
                    .and_then(|i| i.checked_add_signed(offset))
                    .and_then(|i| state.all_lines.get(i))
                    .filter(|_| listable)
                    .map(SharedString::from)
                    .unwrap_or_default()
            };
            // Before the first line, "next" is line 0, so the lines after it
            // are lines 1 and 2.
            ui.set_previous_2_text(at(-2));
            ui.set_previous_3_text(at(-3));
            ui.set_next_2_text(if state.line_index.is_some() { at(2) } else { first_lines(state, 1) });
            ui.set_next_3_text(if state.line_index.is_some() { at(3) } else { first_lines(state, 2) });
        }

        if restyled || self.shown.words != state.words || self.shown.sung_words != state.sung_words {
            ui.set_karaoke(!state.words.is_empty());
            if !state.words.is_empty() {
                let colours = theme::karaoke_colours(self.look.colours == ColourMode::Light);
                match slint::StyledText::from_markdown(&karaoke_markup(&state.words, state.sung_words, colours)) {
                    Ok(text) => ui.set_karaoke_text(text),
                    Err(e) => {
                        crate::log!("karaoke markup rejected, showing the plain line: {e}");
                        ui.set_karaoke(false);
                    }
                }
            }
        }

        let progress = if state.duration_ms > 0 {
            (state.position_ms as f32 / state.duration_ms as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        ui.set_progress(progress);
        ui.set_elapsed_label(format_mmss(state.position_ms).into());
        ui.set_total_label(format_mmss(state.duration_ms).into());

        self.shown.clone_from(state);
    }

    fn render_lyrics(&mut self, ui: &MainWindow, previous: &str, line: &str, next: &str) {
        if self.last_line.as_deref() == Some(line) {
            return;
        }
        self.generation.set(self.generation.get() + 1);

        // Plain (unsynced) lyrics come as one line holding the whole text.
        // It can't follow the song, and at lyric size it overflows the card,
        // so say so instead of showing it.
        let raw_line = line.to_string();
        let unsynced = is_unsynced(line);
        let (previous, line, next) = if unsynced { ("", "", "") } else { (previous, line, next) };

        // Only an ordinary one-line advance has a row already showing `line`
        // (last cycle's "next") to promote. The first line of a track, a
        // seek that skips lines, or an advance while the next row is still
        // being recycled all snap instead.
        let advanced_by_one =
            self.last_next_line.as_deref() == Some(line) && self.next_in_place.get();

        ui.set_current_text(line.into());
        ui.set_previous_text(previous.into());
        ui.set_next_text(next.into());
        if advanced_by_one {
            self.advance(ui, next);
        } else {
            self.snap(ui, previous, line, next);
        }

        self.last_line = Some(raw_line);
        self.last_next_line = Some(next.to_string());
    }

    /// Next becomes current, current becomes previous, and the old previous
    /// fades out above. Once it has, it is moved (invisibly) below, given the
    /// new next line, and released to rise into the "next" place.
    fn advance(&mut self, ui: &MainWindow, next: &str) {
        let old_previous = (self.current_slot + 2) % 3;
        set_row(ui, self.current_slot, None, ROLE_PREVIOUS, false);
        self.current_slot = (self.current_slot + 1) % 3;
        set_row(ui, self.current_slot, None, ROLE_CURRENT, false);
        set_row(ui, old_previous, None, ROLE_EXITING, false);

        self.next_in_place.set(false);
        let generation = self.generation.get();
        let (weak, gen_cell, in_place) = (
            self.weak.clone(),
            self.generation.clone(),
            self.next_in_place.clone(),
        );
        let next = next.to_string();
        slint::Timer::single_shot(Duration::from_millis(LYRIC_EXIT_MS), move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            if gen_cell.get() != generation {
                return;
            }
            set_row(&ui, old_previous, Some(&next), ROLE_ENTERING, true);
            slint::Timer::single_shot(Duration::from_millis(LYRIC_ENTER_DELAY_MS), move || {
                let Some(ui) = weak.upgrade() else {
                    return;
                };
                if gen_cell.get() != generation {
                    return;
                }
                set_row(&ui, old_previous, None, ROLE_NEXT, false);
                in_place.set(true);
            });
        });
    }

    /// Puts all three rows straight into place without sliding through
    /// unrelated lines, matching how `SyncEngine` snaps the timeline on a
    /// seek rather than easing through it.
    fn snap(&mut self, ui: &MainWindow, previous: &str, line: &str, next: &str) {
        let current = self.current_slot;
        set_row(ui, (current + 2) % 3, Some(previous), ROLE_PREVIOUS, true);
        set_row(ui, current, Some(line), ROLE_CURRENT, true);
        set_row(ui, (current + 1) % 3, Some(next), ROLE_NEXT, true);
        self.next_in_place.set(true);

        let generation = self.generation.get();
        let (weak, gen_cell) = (self.weak.clone(), self.generation.clone());
        slint::Timer::single_shot(Duration::from_millis(LYRIC_ENTER_DELAY_MS), move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            if gen_cell.get() != generation {
                return;
            }
            for slot in 0..3 {
                set_instant(&ui, slot, false);
            }
        });
    }
}

/// Writes one lyric row. `instant` is set before the role so a hidden
/// hand-off never animates.
fn set_row(ui: &MainWindow, slot: usize, text: Option<&str>, role: i32, instant: bool) {
    set_instant(ui, slot, instant);
    match slot {
        0 => {
            if let Some(text) = text {
                ui.set_line_0_text(text.into());
            }
            ui.set_line_0_role(role);
        }
        1 => {
            if let Some(text) = text {
                ui.set_line_1_text(text.into());
            }
            ui.set_line_1_role(role);
        }
        _ => {
            if let Some(text) = text {
                ui.set_line_2_text(text.into());
            }
            ui.set_line_2_role(role);
        }
    }
}

fn set_instant(ui: &MainWindow, slot: usize, instant: bool) {
    match slot {
        0 => ui.set_line_0_instant(instant),
        1 => ui.set_line_1_instant(instant),
        _ => ui.set_line_2_instant(instant),
    }
}

/// Line `index` of the song, for the outer rows before the first line.
fn first_lines(state: &PlaybackState, index: usize) -> SharedString {
    state.all_lines.get(index).map(SharedString::from).unwrap_or_default()
}

/// The karaoke overlay for the current line: sung words white, the rest
/// transparent so the dimmed row underneath shows through. Bold, to match the
/// row's karaoke weight.
fn karaoke_markup(words: &[String], sung: usize, (sung_colour, unsung_colour): (&str, &str)) -> String {
    let mut markup = String::from("**");
    for (i, word) in words.iter().enumerate() {
        // Unsung matches `LyricStyle.unsung` in main.slint.
        let color = if i < sung { sung_colour } else { unsung_colour };
        markup.push_str(&format!("<font color=\"{color}\">{}</font>", escape_markdown(word)));
    }
    markup.push_str("**");
    markup
}

/// Backslash-escapes every ASCII punctuation character, so lyrics containing
/// `*`, `_`, `[`, `<`, `{` and the like render as written instead of as markup.
fn escape_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Plain lyrics arrive as a single line holding every line of the song.
pub(super) fn is_unsynced(line: &str) -> bool {
    line.contains('\n')
}

pub(super) fn format_mmss(ms: u64) -> String {
    let total_secs = ms / 1_000;
    let minutes = total_secs / 60;
    let seconds = total_secs % 60;
    format!("{minutes}:{seconds:02}")
}

#[cfg(test)]
mod tests {
    use super::{escape_markdown, format_mmss, is_unsynced, karaoke_markup};

    #[test]
    fn karaoke_markup_parses_even_with_markdown_in_the_lyrics() {
        let words: Vec<String> = ["*Don't* ", "{stop} ", "<me> ", "_now_ ", "[1] ", "#2\\"]
            .iter()
            .map(|w| w.to_string())
            .collect();
        for sung in 0..=words.len() {
            let markup = karaoke_markup(&words, sung, ("#ffffff", "#ffffff70"));
            assert!(slint::StyledText::from_markdown(&markup).is_ok(), "{markup}");
        }
        assert_eq!(escape_markdown("a*b"), "a\\*b");
    }

    #[test]
    fn plain_lyrics_are_unsynced() {
        assert!(is_unsynced("first line\nsecond line"));
        assert!(!is_unsynced("one synced line"));
    }

    #[test]
    fn formats_minutes_and_seconds() {
        assert_eq!(format_mmss(0), "0:00");
        assert_eq!(format_mmss(65_999), "1:05");
        assert_eq!(format_mmss(3_600_000), "60:00");
    }
}
