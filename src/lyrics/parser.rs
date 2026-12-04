use crate::lyrics::{LyricLine, LyricWord};

/// Parses LRC-formatted lyrics (`[mm:ss.xx]text` per line) into a `Vec<LyricLine>`
/// sorted by `time_ms`. Lines that aren't `[mm:ss.xx]` timestamps (metadata tags
/// like `[ar:...]`, blank lines) fail the numeric parse and are dropped.
///
/// Enhanced LRC word tags (`[00:12.00]<00:12.00>We <00:12.40>were`) become
/// the line's `words`, and are taken out of its `text`.
pub fn parse_lrc(input: &str) -> Vec<LyricLine> {
    let mut lines: Vec<LyricLine> = input.lines().filter_map(parse_line).collect();
    lines.sort_by_key(|l| l.time_ms);
    lines
}

fn parse_line(line: &str) -> Option<LyricLine> {
    let line = line.trim();
    let rest = line.strip_prefix('[')?;
    let (tag, text) = rest.split_once(']')?;
    let time_ms = parse_timestamp(tag)?;
    let words = parse_words(text, time_ms);
    if words.is_empty() {
        return Some(LyricLine::new(time_ms, text.to_string()));
    }
    let joined: String = words.iter().map(|w| w.text.as_str()).collect();
    Some(LyricLine {
        time_ms,
        text: joined.trim_end().to_string(),
        words,
    })
}

/// Splits `text` at `<mm:ss.xx>` tags into timed words. Text before the first
/// tag starts at the line's own time; a tag with no text after it (the usual
/// end-of-line marker) adds nothing. No tags, no words.
fn parse_words(text: &str, line_time_ms: u64) -> Vec<LyricWord> {
    let mut words = Vec::new();
    let mut current = LyricWord {
        time_ms: line_time_ms,
        text: String::new(),
    };
    let mut saw_tag = false;
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        let after = &rest[open + 1..];
        let tag_time = after
            .find('>')
            .and_then(|close| parse_timestamp(&after[..close]).map(|t| (t, close)));
        let Some((time_ms, close)) = tag_time else {
            // A lone '<' in the lyric itself, not a tag.
            current.text.push_str(&rest[..=open]);
            rest = after;
            continue;
        };
        current.text.push_str(&rest[..open]);
        saw_tag = true;
        if !current.text.is_empty() {
            words.push(current);
        }
        current = LyricWord {
            time_ms,
            text: String::new(),
        };
        rest = &after[close + 1..];
    }
    current.text.push_str(rest);
    if !saw_tag {
        return Vec::new();
    }
    if !current.text.is_empty() {
        words.push(current);
    }
    words
}

fn parse_timestamp(tag: &str) -> Option<u64> {
    let (mm, rest) = tag.split_once(':')?;
    let (ss, frac) = rest.split_once('.')?;
    let mm: u64 = mm.parse().ok()?;
    let ss: u64 = ss.parse().ok()?;
    let frac_ms: u64 = match frac.len() {
        2 => frac.parse::<u64>().ok()? * 10,
        3 => frac.parse::<u64>().ok()?,
        _ => return None,
    };
    Some(mm * 60_000 + ss * 1_000 + frac_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fixture_sorted_with_metadata_stripped() {
        let input = include_str!("../../tests/fixtures/lyrics/sample.lrc");
        let lines = parse_lrc(input);

        assert_eq!(lines.len(), 5);
        assert!(lines.windows(2).all(|w| w[0].time_ms <= w[1].time_ms));
        assert_eq!(lines[0].time_ms, 0);
        assert_eq!(lines[0].text, "First line");
        assert_eq!(lines[4].time_ms, 15_000);
        assert_eq!(lines[4].text, "Fifth line");
    }

    #[test]
    fn parses_two_digit_and_three_digit_fractions() {
        let lines = parse_lrc("[00:01.50]two digit\n[00:02.500]three digit");
        assert_eq!(lines[0].time_ms, 1_500);
        assert_eq!(lines[1].time_ms, 2_500);
    }

    #[test]
    fn parses_enhanced_lrc_word_timings() {
        let lines = parse_lrc(include_str!("../../tests/fixtures/lyrics/enhanced.lrc"));
        assert_eq!(lines.len(), 3);

        let first = &lines[0];
        assert_eq!(first.text, "We were running out of daylight");
        assert_eq!(first.words.len(), 6);
        assert_eq!(first.words[2].time_ms, 12_800);
        assert_eq!(first.words[2].text, "running ");
        assert_eq!(first.words[5].text, "daylight");

        assert!(lines[2].words.is_empty());
        assert_eq!(lines[2].text, "a line with no word timings");
    }

    #[test]
    fn a_stray_angle_bracket_is_text() {
        let lines = parse_lrc("[00:01.00]<00:01.00>2 <3 <00:02.00>you");
        assert_eq!(lines[0].text, "2 <3 you");
        assert_eq!(lines[0].words[0].text, "2 <3 ");
        assert!(parse_lrc("[00:01.00]a <b> c")[0].words.is_empty());
    }

    #[test]
    fn ignores_non_timestamp_lines() {
        let lines = parse_lrc("[ar:Some Artist]\n[00:00.00]only line\n\nplain text, no tag");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "only line");
    }
}
