//! Lyrics the user chose for a song: loaded from a `.lrc` file, or picked in
//! the search window. They win over the cache and every provider.
//!
//! Kept in the config directory, not the cache: the cache is safe to delete,
//! a choice made by hand isn't. Stored as the text the user gave (LRC or
//! plain), so a file can still be opened and fixed in an editor.

use std::path::{Path, PathBuf};

use crate::lyrics::cache::Fnv1a;
use crate::lyrics::{LyricLine, parser};
use crate::playback::offset_key;

pub struct UserLyrics {
    dir: PathBuf,
}

impl UserLyrics {
    pub fn new() -> anyhow::Result<Self> {
        let dir = crate::settings::config_dir()?.join("user-lyrics");
        std::fs::create_dir_all(&dir)?;
        Ok(Self::in_dir(dir))
    }

    /// For tests: a store rooted in an arbitrary directory.
    pub fn in_dir(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn get(&self, title: &str, artist: &str) -> Option<Vec<LyricLine>> {
        let text = std::fs::read_to_string(self.path(title, artist)).ok()?;
        let lines = lines_from_text(&text);
        (!lines.is_empty()).then_some(lines)
    }

    /// Saves `text` as this song's lyrics and returns them parsed, or `None`
    /// (saving nothing) when the text holds no lyrics.
    pub fn set(&self, title: &str, artist: &str, text: &str) -> anyhow::Result<Option<Vec<LyricLine>>> {
        let lines = lines_from_text(text);
        if lines.is_empty() {
            return Ok(None);
        }
        std::fs::write(self.path(title, artist), text)?;
        Ok(Some(lines))
    }

    fn path(&self, title: &str, artist: &str) -> PathBuf {
        file_in(&self.dir, title, artist)
    }
}

/// Keyed like timing offsets (case-folded title and artist, no duration), and
/// hashed for the same reason as the cache: names can hold characters that
/// aren't allowed in file names.
fn file_in(dir: &Path, title: &str, artist: &str) -> PathBuf {
    let mut hash = Fnv1a::new();
    hash.write(offset_key(title, artist).as_bytes());
    dir.join(format!("{:016x}.lrc", hash.0))
}

/// LRC text becomes timed lines; text with no timestamps becomes one
/// unsynced line, the same shape providers use for plain lyrics.
pub fn lines_from_text(text: &str) -> Vec<LyricLine> {
    let timed = parser::parse_lrc(text);
    if !timed.is_empty() {
        return timed;
    }
    let plain = text.trim();
    if plain.is_empty() {
        return Vec::new();
    }
    vec![LyricLine {
        time_ms: 0,
        text: plain.to_string(),
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(name: &str) -> UserLyrics {
        let dir = std::env::temp_dir().join(format!("lyra-user-lyrics-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        UserLyrics::in_dir(dir)
    }

    #[test]
    fn saved_lyrics_come_back_for_the_same_song() {
        let store = temp_store("roundtrip");
        let saved = store.set("Song", "Artist", "[00:01.00]one\n[00:02.00]two\n").unwrap();
        assert_eq!(saved.map(|l| l.len()), Some(2));
        let lines = store.get("song ", "ARTIST").unwrap();
        assert_eq!(lines[1].text, "two");
        assert!(store.get("Other", "Artist").is_none());
    }

    #[test]
    fn plain_text_is_one_unsynced_line_and_blank_is_nothing() {
        assert_eq!(lines_from_text("first\nsecond").len(), 1);
        assert!(lines_from_text("  \n ").is_empty());
        let store = temp_store("blank");
        assert!(store.set("Song", "Artist", "   ").unwrap().is_none());
        assert!(store.get("Song", "Artist").is_none());
    }
}
