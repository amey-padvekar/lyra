//! Estimated word timings, so karaoke works on ordinary line-synced lyrics.
//!
//! Real per-word timings (enhanced LRC) are rare, so a line without them gets
//! its words spread over the time it is likely sung in: the gap until the
//! next line, but no longer than its length suggests, so a line followed by
//! an instrumental break doesn't crawl. Longer words get more of the time.
//! It's an estimate: held notes and fast runs drift a little.

use super::{LyricLine, LyricWord};

/// Rough singing pace per letter.
const MS_PER_LETTER: u64 = 100;
/// No line is sung faster than this, unless the next line starts sooner.
const MIN_LINE_MS: u64 = 700;
/// For the last line, when the song's length is unknown.
const LAST_LINE_MS: u64 = 4_000;

/// Fills in word timings for every line that has none. Lyrics that already
/// carry real word timings anywhere are returned unchanged, as are unsynced
/// lyrics (one line holding the whole text).
pub fn estimate_word_timings(mut lines: Vec<LyricLine>, duration_ms: u64) -> Vec<LyricLine> {
    if lines.iter().any(|line| !line.words.is_empty() || line.text.contains('\n')) {
        return lines;
    }
    let starts: Vec<u64> = lines.iter().map(|line| line.time_ms).collect();
    for (i, line) in lines.iter_mut().enumerate() {
        let gap = match starts.get(i + 1) {
            Some(next) => next.saturating_sub(line.time_ms),
            None if duration_ms > line.time_ms => duration_ms - line.time_ms,
            None => LAST_LINE_MS,
        };
        line.words = spread(&line.text, line.time_ms, gap);
    }
    lines
}

fn spread(text: &str, start_ms: u64, gap_ms: u64) -> Vec<LyricWord> {
    let pieces = split_words(text);
    if pieces.len() < 2 {
        // One word lights all at once anyway; no words, nothing to light.
        return Vec::new();
    }
    let weight = |word: &str| word.chars().filter(|c| c.is_alphanumeric()).count().max(1) as u64;
    let total: u64 = pieces.iter().map(|w| weight(w)).sum();
    // Leave the last tenth of the gap free, so the line is fully lit just
    // before the next one takes over.
    let span = (gap_ms * 9 / 10).min((total * MS_PER_LETTER).max(MIN_LINE_MS));
    let mut done = 0;
    pieces
        .into_iter()
        .map(|word| {
            let time_ms = start_ms + span * done / total;
            done += weight(word);
            LyricWord {
                time_ms,
                text: word.to_string(),
            }
        })
        .collect()
}

/// Splits after each run of whitespace, so every piece is a word plus the
/// spacing that follows it and the pieces join back into `text`.
fn split_words(text: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut in_space = false;
    for (i, c) in text.char_indices() {
        if c.is_whitespace() {
            in_space = true;
        } else if in_space {
            pieces.push(&text[start..i]);
            start = i;
            in_space = false;
        }
    }
    if start < text.len() {
        pieces.push(&text[start..]);
    }
    pieces.retain(|piece| !piece.trim().is_empty());
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(time_ms: u64, text: &str) -> LyricLine {
        LyricLine::new(time_ms, text.to_string())
    }

    #[test]
    fn words_join_back_into_the_line() {
        assert_eq!(split_words("we never  meant to"), ["we ", "never  ", "meant ", "to"]);
        assert_eq!(split_words("one"), ["one"]);
        assert!(split_words("").is_empty());
    }

    #[test]
    fn words_spread_by_length_within_the_gap() {
        let lines = estimate_word_timings(vec![line(10_000, "ab cdef"), line(11_000, "next")], 0);
        let words = &lines[0].words;
        // 6 letters * 100 ms = 600 ms, raised to the 700 ms minimum.
        assert_eq!(words[0].time_ms, 10_000);
        assert_eq!(words[1].time_ms, 10_000 + 700 * 2 / 6);
        let joined: String = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(joined, "ab cdef");
    }

    #[test]
    fn a_line_before_a_long_break_is_sung_at_a_natural_pace() {
        let text = "and every mile felt like a promise";
        let lines = estimate_word_timings(vec![line(0, text), line(30_000, "later")], 0);
        let last = lines[0].words.last().unwrap();
        assert!(last.time_ms < 3_000, "last word at {} ms", last.time_ms);
    }

    #[test]
    fn a_fast_line_fits_before_the_next() {
        let lines = estimate_word_timings(vec![line(0, "so many words in one line here"), line(500, "x")], 0);
        assert!(lines[0].words.iter().all(|w| w.time_ms < 500));
    }

    #[test]
    fn real_timings_and_unsynced_text_are_left_alone() {
        let mut real = line(0, "a b");
        real.words = vec![LyricWord { time_ms: 0, text: "a b".into() }];
        let kept = estimate_word_timings(vec![real.clone(), line(1_000, "c d")], 0);
        assert_eq!(kept[0], real);
        assert!(kept[1].words.is_empty());

        let unsynced = estimate_word_timings(vec![line(0, "one\ntwo three")], 0);
        assert!(unsynced[0].words.is_empty());
    }
}
