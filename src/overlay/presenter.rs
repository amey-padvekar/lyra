//! Draws a `PlaybackState` onto the overlay card, including the two-row lyric
//! animation. The only place that knows the card's Slint property layout.

use std::time::Duration;

use super::MainWindow;
use crate::playback::PlaybackState;

/// `LyricRow` role values — kept in sync with the `role` contract documented
/// on `LyricRow` in `main.slint`.
const ROLE_CURRENT: i32 = 0;
const ROLE_NEXT: i32 = 1;
const ROLE_ENTERING: i32 = 2;

/// How long a row parked in the hidden "entering" role sits there before
/// animating up into "next". Just needs to span at least one rendered frame,
/// so the animation has a starting point to move *from* instead of popping
/// straight into place — see `promote_and_advance`.
const LYRIC_ENTER_DELAY_MS: u64 = 32;

pub struct OverlayPresenter {
    weak: slint::Weak<MainWindow>,
    /// What the card currently shows; starts equal to the Slint defaults so
    /// only real changes get written.
    shown: PlaybackState,
    last_line: Option<String>,
    last_next_line: Option<String>,
    /// Which Slint slot (line-a vs line-b) is currently playing the "current"
    /// role — flips every advance so the row that already shows the right
    /// text is the one promoted, instead of always writing to the same slot.
    current_slot_is_a: bool,
}

impl OverlayPresenter {
    pub fn new(weak: slint::Weak<MainWindow>) -> Self {
        Self {
            weak,
            shown: PlaybackState::default(),
            last_line: None,
            last_next_line: None,
            current_slot_is_a: true,
        }
    }

    pub fn render(&mut self, state: &PlaybackState) {
        let Some(ui) = self.weak.upgrade() else {
            return;
        };

        if self.shown.title != state.title {
            ui.set_track_title(state.title.as_str().into());
        }
        if self.shown.artist != state.artist {
            ui.set_track_artist(state.artist.as_str().into());
        }
        ui.set_is_playing(state.is_playing);
        ui.set_can_play_pause(state.can_play_pause);
        ui.set_can_next(state.can_next);
        ui.set_can_previous(state.can_previous);
        ui.set_can_seek(state.can_seek);

        self.render_lyrics(&ui, &state.line, &state.next_line);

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

    fn render_lyrics(&mut self, ui: &MainWindow, line: &str, next_line: &str) {
        if self.last_line.as_deref() == Some(line) {
            return;
        }
        // Only true for an ordinary one-line advance, where the row already
        // showing `line` (last cycle's "next") can simply be promoted.
        // Anything else — the first line of a track, or a seek that skips
        // lines — has no such row to promote.
        let advanced_by_one = self.last_next_line.as_deref() == Some(line);

        if advanced_by_one {
            promote_and_advance(ui, &self.weak, self.current_slot_is_a, next_line);
            self.current_slot_is_a = !self.current_slot_is_a;
        } else {
            snap_lyric_rows(ui, &self.weak, self.current_slot_is_a, line, next_line);
        }

        self.last_line = Some(line.to_string());
        self.last_next_line = Some(next_line.to_string());
    }
}

/// Ordinary one-line advance: the row already showing `line` (last cycle's
/// "next") is promoted into the "current" role — its text never changes, so
/// it can animate smoothly. The retiring row is instantly (invisibly)
/// repurposed to hold the new `next_line`, then, after `LYRIC_ENTER_DELAY_MS`
/// has given it a frame to render in that hidden state, released to animate
/// up into the "next" role — the "next line rises into view" motion.
fn promote_and_advance(
    ui: &MainWindow,
    weak: &slint::Weak<MainWindow>,
    current_slot_is_a: bool,
    next_line: &str,
) {
    if current_slot_is_a {
        ui.set_line_b_role(ROLE_CURRENT);
        ui.set_line_a_instant(true);
        ui.set_line_a_text(next_line.into());
        ui.set_line_a_role(ROLE_ENTERING);
    } else {
        ui.set_line_a_role(ROLE_CURRENT);
        ui.set_line_b_instant(true);
        ui.set_line_b_text(next_line.into());
        ui.set_line_b_role(ROLE_ENTERING);
    }

    // The retiring slot is whichever one just got parked in ROLE_ENTERING.
    let entering_is_a = current_slot_is_a;
    let weak = weak.clone();
    slint::Timer::single_shot(Duration::from_millis(LYRIC_ENTER_DELAY_MS), move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if entering_is_a {
            ui.set_line_a_instant(false);
            ui.set_line_a_role(ROLE_NEXT);
        } else {
            ui.set_line_b_instant(false);
            ui.set_line_b_role(ROLE_NEXT);
        }
    });
}

/// A seek, the first line of a track, or any jump that skips lines: there is
/// no row already showing the right text to promote, so both rows snap
/// directly to the correct state instead of sliding through unrelated lines
/// — matching how `SyncEngine` itself snaps the timeline on a seek rather
/// than easing through it.
fn snap_lyric_rows(
    ui: &MainWindow,
    weak: &slint::Weak<MainWindow>,
    current_slot_is_a: bool,
    line: &str,
    next_line: &str,
) {
    ui.set_line_a_instant(true);
    ui.set_line_b_instant(true);
    if current_slot_is_a {
        ui.set_line_a_text(line.into());
        ui.set_line_a_role(ROLE_CURRENT);
        ui.set_line_b_text(next_line.into());
        ui.set_line_b_role(ROLE_NEXT);
    } else {
        ui.set_line_b_text(line.into());
        ui.set_line_b_role(ROLE_CURRENT);
        ui.set_line_a_text(next_line.into());
        ui.set_line_a_role(ROLE_NEXT);
    }

    let weak = weak.clone();
    slint::Timer::single_shot(Duration::from_millis(LYRIC_ENTER_DELAY_MS), move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        ui.set_line_a_instant(false);
        ui.set_line_b_instant(false);
    });
}

pub(super) fn format_mmss(ms: u64) -> String {
    let total_secs = ms / 1_000;
    let minutes = total_secs / 60;
    let seconds = total_secs % 60;
    format!("{minutes}:{seconds:02}")
}

#[cfg(test)]
mod tests {
    use super::format_mmss;

    #[test]
    fn formats_minutes_and_seconds() {
        assert_eq!(format_mmss(0), "0:00");
        assert_eq!(format_mmss(65_999), "1:05");
        assert_eq!(format_mmss(3_600_000), "60:00");
    }
}
