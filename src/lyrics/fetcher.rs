use serde::{Deserialize, Serialize};

use crate::lyrics::{LyricLine, parser};

/// A song to find lyrics for. Title and artist are already trimmed.
pub struct TrackQuery<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    /// 0 when the player doesn't report a duration.
    pub duration_ms: u64,
}

/// One place lyrics can come from. `fetch` returns an empty list when the
/// source has nothing for the song, and an error only when asking failed.
pub trait LyricsProvider {
    fn name(&self) -> &'static str;
    fn fetch(&self, query: &TrackQuery) -> anyhow::Result<Vec<LyricLine>>;
}

/// LRCLIB: an exact lookup by title, artist and duration, then a search.
/// Has synced (timed) lyrics for most songs.
pub struct Lrclib;

/// lyrics.ovh: plain text only, so its lyrics never sync.
pub struct LyricsOvh;

/// Which providers are asked, in what order. The first one with lyrics wins.
/// A short list of presets rather than a free ordering, because it is picked
/// from a tray menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderOrder {
    #[default]
    LrclibFirst,
    LyricsOvhFirst,
    LrclibOnly,
}

impl ProviderOrder {
    pub const ALL: [ProviderOrder; 3] = [
        ProviderOrder::LrclibFirst,
        ProviderOrder::LyricsOvhFirst,
        ProviderOrder::LrclibOnly,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ProviderOrder::LrclibFirst => "LRCLIB first, then lyrics.ovh",
            ProviderOrder::LyricsOvhFirst => "lyrics.ovh first, then LRCLIB",
            ProviderOrder::LrclibOnly => "LRCLIB only",
        }
    }

    pub fn providers(self) -> Vec<&'static dyn LyricsProvider> {
        match self {
            ProviderOrder::LrclibFirst => vec![&Lrclib, &LyricsOvh],
            ProviderOrder::LyricsOvhFirst => vec![&LyricsOvh, &Lrclib],
            ProviderOrder::LrclibOnly => vec![&Lrclib],
        }
    }
}

pub struct LyricsFetcher;

impl LyricsFetcher {
    /// Asks each provider in `order` until one has lyrics.
    pub fn fetch(
        title: &str,
        artist: &str,
        duration_ms: u64,
        order: ProviderOrder,
    ) -> anyhow::Result<Vec<LyricLine>> {
        let query = TrackQuery {
            title: title.trim(),
            artist: artist.trim(),
            duration_ms,
        };
        if query.title.is_empty() {
            return Ok(Vec::new());
        }

        let mut last_error = None;
        for provider in order.providers() {
            match provider.fetch(&query) {
                Ok(lines) if !lines.is_empty() => {
                    crate::log!("lyrics: found by {}", provider.name());
                    return Ok(lines);
                }
                Ok(_) => {}
                Err(e) => {
                    crate::log!(
                        "lyrics: {} failed for {} - {}: {e}",
                        provider.name(),
                        query.title,
                        query.artist
                    );
                    last_error = Some(e);
                }
            }
        }
        // Nothing found is only an error when a provider couldn't be asked:
        // then the song may well have lyrics, and they shouldn't be cached
        // as missing.
        match last_error {
            Some(e) => Err(e),
            None => Ok(Vec::new()),
        }
    }
}

impl LyricsProvider for Lrclib {
    fn name(&self) -> &'static str {
        "LRCLIB"
    }

    fn fetch(&self, query: &TrackQuery) -> anyhow::Result<Vec<LyricLine>> {
        if !query.artist.is_empty() && query.duration_ms > 0 {
            match Self::get(query) {
                Ok(lines) if !lines.is_empty() => return Ok(lines),
                Ok(_) => {}
                Err(e) => crate::log!("lyrics: lrclib lookup failed, trying search: {e}"),
            }
        }
        Self::search(query)
    }
}

impl Lrclib {
    fn get(query: &TrackQuery) -> anyhow::Result<Vec<LyricLine>> {
        let duration_s = query.duration_ms / 1_000;
        let track: LrclibTrack = ureq::get("https://lrclib.net/api/get")
            .set("User-Agent", "lyra/0.1 (github.com/lyra-app/lyra)")
            .query("track_name", query.title)
            .query("artist_name", query.artist)
            .query("duration", &duration_s.to_string())
            .call()?
            .into_json()?;

        Ok(track_to_lines(track.synced_lyrics, track.plain_lyrics))
    }

    fn search(query: &TrackQuery) -> anyhow::Result<Vec<LyricLine>> {
        let request = ureq::get("https://lrclib.net/api/search").query("track_name", query.title);
        let request = if query.artist.is_empty() {
            request
        } else {
            request.query("artist_name", query.artist)
        };
        let response = match request.call() {
            Ok(response) => response,
            Err(ureq::Error::Status(404, _)) => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };

        let tracks: Vec<LrclibSearchTrack> = response.into_json()?;
        if tracks.is_empty() {
            return Ok(Vec::new());
        }

        let selected = if query.artist.is_empty() {
            &tracks[0]
        } else {
            tracks
                .iter()
                .find(|track| track.artist_name.eq_ignore_ascii_case(query.artist))
                .unwrap_or(&tracks[0])
        };
        Ok(track_to_lines(
            selected.synced_lyrics.clone(),
            selected.plain_lyrics.clone(),
        ))
    }
}

impl LyricsProvider for LyricsOvh {
    fn name(&self) -> &'static str {
        "lyrics.ovh"
    }

    /// lyrics.ovh only returns plain text (no timestamps), so the whole lyric
    /// is surfaced as a single `time_ms: 0` line — the same shape `lyra.md`
    /// specifies for LRCLIB's own plain-lyrics case.
    fn fetch(&self, query: &TrackQuery) -> anyhow::Result<Vec<LyricLine>> {
        if query.artist.is_empty() {
            return Ok(Vec::new());
        }
        let url = format!(
            "https://api.lyrics.ovh/v1/{}/{}",
            percent_encode_path_segment(query.artist),
            percent_encode_path_segment(query.title)
        );
        let response = match ureq::get(&url).call() {
            Ok(response) => response,
            Err(ureq::Error::Status(404, _)) => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };

        let track: LyricsOvhTrack = response.into_json()?;
        let text = track.lyrics.trim();
        if text.is_empty() {
            return Ok(Vec::new());
        }
        Ok(vec![LyricLine {
            time_ms: 0,
            text: text.to_string(),
        }])
    }
}

/// lyrics.ovh takes the artist/title as URL path segments, not query
/// parameters, so `ureq`'s own query-string escaping doesn't apply — this
/// percent-encodes each UTF-8 byte outside the URL-safe unreserved set.
fn percent_encode_path_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for byte in s.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[derive(Deserialize)]
struct LrclibTrack {
    #[serde(rename = "syncedLyrics")]
    synced_lyrics: Option<String>,
    #[serde(rename = "plainLyrics")]
    plain_lyrics: Option<String>,
}

#[derive(Deserialize)]
struct LyricsOvhTrack {
    lyrics: String,
}

#[derive(Deserialize)]
struct LrclibSearchTrack {
    #[serde(rename = "artistName")]
    artist_name: String,
    #[serde(rename = "syncedLyrics")]
    synced_lyrics: Option<String>,
    #[serde(rename = "plainLyrics")]
    plain_lyrics: Option<String>,
}

fn track_to_lines(synced_lyrics: Option<String>, plain_lyrics: Option<String>) -> Vec<LyricLine> {
    if let Some(synced) = synced_lyrics.filter(|s| !s.is_empty()) {
        return parser::parse_lrc(&synced);
    }
    if let Some(plain) = plain_lyrics.filter(|s| !s.is_empty()) {
        return vec![LyricLine {
            time_ms: 0,
            text: plain,
        }];
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(order: ProviderOrder) -> Vec<&'static str> {
        order.providers().iter().map(|p| p.name()).collect()
    }

    #[test]
    fn orders_list_their_providers() {
        assert_eq!(names(ProviderOrder::LrclibFirst), ["LRCLIB", "lyrics.ovh"]);
        assert_eq!(names(ProviderOrder::LyricsOvhFirst), ["lyrics.ovh", "LRCLIB"]);
        assert_eq!(names(ProviderOrder::LrclibOnly), ["LRCLIB"]);
    }

    #[test]
    fn order_is_saved_by_name() {
        assert_eq!(
            serde_json::to_string(&ProviderOrder::LyricsOvhFirst).unwrap(),
            "\"lyrics_ovh_first\""
        );
        assert_eq!(ProviderOrder::default(), ProviderOrder::LrclibFirst);
    }
}
