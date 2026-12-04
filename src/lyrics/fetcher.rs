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
    /// Every match for a free-text search, for the user to pick from.
    /// `track` is the song playing, for providers that need its exact title
    /// and artist rather than free text.
    fn search(&self, text: &str, track: &TrackQuery) -> anyhow::Result<Vec<Candidate>>;
}

/// How well a candidate can follow the song.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CandidateKind {
    /// Timed per word: karaoke works.
    WordSynced,
    /// Timed per line.
    Synced,
    /// Text only: shown as the unsynced notice.
    Plain,
}

/// One search result: a provider's lyrics for some song.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub provider: &'static str,
    pub title: String,
    pub artist: String,
    /// 0 when the provider doesn't say.
    pub duration_ms: u64,
    pub kind: CandidateKind,
    /// The lyrics as the provider gave them: LRC when synced, plain text
    /// otherwise. Saved as-is when the user picks this one.
    pub text: String,
}

/// Searches every provider, best first: word-synced before synced before
/// plain, then the closest length to `track`. Fails only if every provider
/// failed.
pub fn search_all(text: &str, track: &TrackQuery) -> anyhow::Result<Vec<Candidate>> {
    let mut found = Vec::new();
    let mut last_error = None;
    let providers: [&dyn LyricsProvider; 2] = [&Lrclib, &LyricsOvh];
    for provider in providers {
        match provider.search(text, track) {
            Ok(candidates) => found.extend(candidates),
            Err(e) => {
                crate::log!("lyrics search: {} failed: {e}", provider.name());
                last_error = Some(e);
            }
        }
    }
    if found.is_empty()
        && let Some(e) = last_error
    {
        return Err(e);
    }
    rank(&mut found, track.duration_ms);
    // LRCLIB holds many identical uploads; keep the best-ranked copy.
    let mut seen = std::collections::HashSet::new();
    found.retain(|c| seen.insert(c.text.clone()));
    Ok(found)
}

fn rank(candidates: &mut [Candidate], duration_ms: u64) {
    let distance = |c: &Candidate| {
        if c.duration_ms == 0 || duration_ms == 0 {
            u64::MAX
        } else {
            c.duration_ms.abs_diff(duration_ms)
        }
    };
    candidates.sort_by_key(|c| (c.kind, distance(c)));
}

/// A first search for a song: its title without bracketed extras
/// (`[From "…"]`, `(Remastered)`), and its first artist.
pub fn default_search_text(title: &str, artist: &str) -> String {
    let mut clean = String::new();
    let mut depth = 0u32;
    for c in title.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => clean.push(c),
            _ => {}
        }
    }
    let clean = clean.split(" - ").next().unwrap_or_default();
    let first_artist = artist
        .split([',', '&'])
        .next()
        .unwrap_or_default()
        .split(" feat")
        .next()
        .unwrap_or_default();
    format!("{} {}", clean.split_whitespace().collect::<Vec<_>>().join(" "), first_artist.trim())
        .trim()
        .to_string()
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

    fn search(&self, text: &str, _track: &TrackQuery) -> anyhow::Result<Vec<Candidate>> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(Vec::new());
        }
        let response = match ureq::get("https://lrclib.net/api/search")
            .set("User-Agent", "lyra/0.1 (github.com/lyra-app/lyra)")
            .query("q", text)
            .call()
        {
            Ok(response) => response,
            Err(ureq::Error::Status(404, _)) => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        let tracks: Vec<LrclibSearchTrack> = response.into_json()?;
        Ok(tracks.into_iter().filter_map(LrclibSearchTrack::into_candidate).collect())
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

    /// lyrics.ovh can't search: it looks up the playing song by its exact
    /// title and artist, whatever the search text says.
    fn search(&self, _text: &str, track: &TrackQuery) -> anyhow::Result<Vec<Candidate>> {
        let lines = self.fetch(track)?;
        Ok(lines
            .into_iter()
            .next()
            .map(|line| Candidate {
                provider: self.name(),
                title: track.title.to_string(),
                artist: track.artist.to_string(),
                duration_ms: 0,
                kind: CandidateKind::Plain,
                text: line.text,
            })
            .into_iter()
            .collect())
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
        Ok(vec![LyricLine::new(0, text.to_string())])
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
    #[serde(rename = "trackName", default)]
    track_name: String,
    #[serde(rename = "artistName")]
    artist_name: String,
    /// Seconds.
    #[serde(default)]
    duration: Option<f64>,
    #[serde(rename = "syncedLyrics")]
    synced_lyrics: Option<String>,
    #[serde(rename = "plainLyrics")]
    plain_lyrics: Option<String>,
}

impl LrclibSearchTrack {
    fn into_candidate(self) -> Option<Candidate> {
        let duration_ms = self.duration.map_or(0, |s| (s * 1_000.0).round() as u64);
        let (kind, text) = match (self.synced_lyrics, self.plain_lyrics) {
            (Some(synced), _) if !synced.trim().is_empty() => {
                let words = parser::parse_lrc(&synced).iter().any(|l| !l.words.is_empty());
                (if words { CandidateKind::WordSynced } else { CandidateKind::Synced }, synced)
            }
            (_, Some(plain)) if !plain.trim().is_empty() => (CandidateKind::Plain, plain),
            _ => return None,
        };
        Some(Candidate {
            provider: "LRCLIB",
            title: self.track_name,
            artist: self.artist_name,
            duration_ms,
            kind,
            text,
        })
    }
}

fn track_to_lines(synced_lyrics: Option<String>, plain_lyrics: Option<String>) -> Vec<LyricLine> {
    if let Some(synced) = synced_lyrics.filter(|s| !s.is_empty()) {
        return parser::parse_lrc(&synced);
    }
    if let Some(plain) = plain_lyrics.filter(|s| !s.is_empty()) {
        return vec![LyricLine::new(0, plain)];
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

    fn candidate(kind: CandidateKind, duration_ms: u64) -> Candidate {
        Candidate {
            provider: "test",
            title: String::new(),
            artist: String::new(),
            duration_ms,
            kind,
            text: String::new(),
        }
    }

    #[test]
    fn results_rank_by_kind_then_closeness_of_length() {
        let mut found = vec![
            candidate(CandidateKind::Plain, 200_000),
            candidate(CandidateKind::Synced, 260_000),
            candidate(CandidateKind::Synced, 201_000),
            candidate(CandidateKind::WordSynced, 0),
        ];
        rank(&mut found, 200_000);
        let order: Vec<_> = found.iter().map(|c| (c.kind, c.duration_ms)).collect();
        assert_eq!(
            order,
            [
                (CandidateKind::WordSynced, 0),
                (CandidateKind::Synced, 201_000),
                (CandidateKind::Synced, 260_000),
                (CandidateKind::Plain, 200_000),
            ]
        );
    }

    #[test]
    fn default_search_drops_bracketed_extras_and_extra_artists() {
        assert_eq!(
            default_search_text(
                "Kurchi Madathapetti [From \"Guntur Kaaram\"]",
                "S.S. Thaman, Sri Krishna & Sahithi Chaganti"
            ),
            "Kurchi Madathapetti S.S. Thaman"
        );
        assert_eq!(default_search_text("Numb (Remastered)", "Linkin Park"), "Numb Linkin Park");
        assert_eq!(default_search_text("Song - Live", "A feat. B"), "Song A");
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
