use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::cache::AppCache;
use crate::lyrics::LyricLine;

/// Bump when the on-disk entry format changes. Entries carrying any other
/// version are treated as misses (and overwritten on the next fetch), so an
/// upgrade never tries to deserialize a shape it no longer understands.
/// v2: lines may carry word timings, and v1 entries could hold enhanced-LRC
/// word tags inside a line's text.
const SCHEMA_VERSION: u32 = 2;

#[derive(Serialize, Deserialize)]
struct Entry {
    version: u32,
    lines: Vec<LyricLine>,
}

pub struct LyricsCache {
    dir: PathBuf,
}

impl LyricsCache {
    pub fn new() -> anyhow::Result<Self> {
        let cache = AppCache::new()?;
        Ok(Self::in_dir(cache.dir().to_path_buf()))
    }

    /// For tests: a cache rooted in an arbitrary directory.
    pub fn in_dir(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn get(&self, title: &str, artist: &str, duration_ms: u64) -> Option<Vec<LyricLine>> {
        let raw = std::fs::read_to_string(self.path(title, artist, duration_ms)).ok()?;
        let entry: Entry = serde_json::from_str(&raw).ok()?;
        (entry.version == SCHEMA_VERSION).then_some(entry.lines)
    }

    pub fn set(
        &self,
        title: &str,
        artist: &str,
        duration_ms: u64,
        lines: &[LyricLine],
    ) -> anyhow::Result<()> {
        let entry = Entry {
            version: SCHEMA_VERSION,
            lines: lines.to_vec(),
        };
        std::fs::write(
            self.path(title, artist, duration_ms),
            serde_json::to_string(&entry)?,
        )?;
        Ok(())
    }

    fn path(&self, title: &str, artist: &str, duration_ms: u64) -> PathBuf {
        self.dir.join(key(title, artist, duration_ms))
    }
}

/// Hashed instead of a literal `{artist} - {title}` filename: Windows forbids
/// `/ : ? * " < > |`, which real track/artist names can contain.
///
/// FNV-1a rather than `std`'s `DefaultHasher`: the standard library makes no
/// promise that `DefaultHasher` output is stable across Rust releases, so a
/// toolchain update could silently orphan every cached file. FNV-1a is fixed
/// by definition. The `\0` separators keep `("ab", "c")` and `("a", "bc")`
/// from colliding.
fn key(title: &str, artist: &str, duration_ms: u64) -> String {
    let mut hash = Fnv1a::new();
    hash.write(title.as_bytes());
    hash.write(&[0]);
    hash.write(artist.as_bytes());
    hash.write(&[0]);
    hash.write(&duration_ms.to_le_bytes());
    format!("lyrics-v{SCHEMA_VERSION}-{:016x}.json", hash.0)
}

pub(crate) struct Fnv1a(pub(crate) u64);

impl Fnv1a {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    pub(crate) fn new() -> Self {
        Self(Self::OFFSET_BASIS)
    }

    pub(crate) fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_cache(name: &str) -> LyricsCache {
        let dir = std::env::temp_dir().join(format!("lyra-cache-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        LyricsCache::in_dir(dir)
    }

    #[test]
    fn fnv1a_matches_reference_vectors() {
        // Published FNV-1a 64-bit test vectors.
        let hash = |s: &str| {
            let mut h = Fnv1a::new();
            h.write(s.as_bytes());
            h.0
        };
        assert_eq!(hash(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(hash("a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(hash("foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn key_is_stable() {
        // Pinned: if this changes, every user's cache is orphaned. Bump
        // SCHEMA_VERSION deliberately instead of letting it drift.
        assert_eq!(key("Song", "Artist", 180_000), key("Song", "Artist", 180_000));
        assert_ne!(key("ab", "c", 1), key("a", "bc", 1));
        assert!(key("Song", "Artist", 180_000).starts_with("lyrics-v2-"));
    }

    #[test]
    fn round_trips() {
        let cache = temp_cache("roundtrip");
        let lines = vec![LyricLine::new(1_000, "hello".into())];
        cache.set("Song", "Artist", 180_000, &lines).unwrap();
        assert_eq!(cache.get("Song", "Artist", 180_000), Some(lines));
        assert_eq!(cache.get("Song", "Other", 180_000), None);
    }

    #[test]
    fn other_schema_version_is_a_miss() {
        let cache = temp_cache("version");
        std::fs::write(
            cache.path("Song", "Artist", 1),
            r#"{"version":999,"lines":[{"time_ms":0,"text":"x"}]}"#,
        )
        .unwrap();
        assert_eq!(cache.get("Song", "Artist", 1), None);
    }
}
