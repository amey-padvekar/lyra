//! Reads macOS's system-level Now Playing session via the `media-control`
//! CLI (<https://github.com/ungive/media-control>), when installed. That
//! session is populated by any app or browser tab via `MPNowPlayingInfoCenter`
//! / the Media Session API, so — unlike AppleScript window-title scraping in
//! `macos::AppleScriptReader` — it works regardless of which app or tab
//! currently has focus. `media-control` itself works around Apple's
//! post-macOS-15.4 lockdown of the private `MediaRemote.framework` by
//! shelling out through a signed system binary; see `HybridReader` in
//! `macos.rs` for how this combines with the AppleScript fallback when the
//! tool isn't installed.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::domain::NowPlaying;
use crate::media::MediaCommand;

/// Bare name first — resolved via `PATH`, which covers `cargo run`/terminal
/// launches — then the two standard Homebrew install locations, since
/// GUI-launched apps often have a `PATH` that doesn't include Homebrew's bin
/// dir at all.
const CANDIDATES: [&str; 3] = [
    "media-control",
    "/opt/homebrew/bin/media-control",
    "/usr/local/bin/media-control",
];

/// The system Now Playing session as last reported by `media-control`.
#[derive(Clone, Debug)]
pub struct Session {
    pub now: NowPlaying,
    /// The app that owns the session, e.g. `com.spotify.client`. For web
    /// content this is the browser, not its WebKit/GPU helper process.
    pub bundle_id: Option<String>,
}

pub struct MediaRemoteAdapter {
    latest: Arc<Mutex<Option<Session>>>,
}

impl MediaRemoteAdapter {
    /// `None` if `media-control` isn't installed anywhere we looked. The
    /// caller then falls back to AppleScript for this whole run rather than
    /// repeatedly retrying a tool that isn't there.
    pub fn spawn() -> Option<Self> {
        let mut child = CANDIDATES.iter().find_map(|path| {
            Command::new(path)
                .args(["stream", "--no-diff", "--micros", "--no-artwork"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()
        })?;

        let stdout = child.stdout.take()?;
        let latest = Arc::new(Mutex::new(None));
        let latest_writer = latest.clone();

        thread::spawn(move || {
            // Held only to keep the child alive for as long as this thread
            // reads its stdout; never read again. Dropping it early would
            // let the OS reap the process out from under the open pipe.
            let _child = child;
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if line.trim().is_empty() {
                    continue;
                }
                let Ok(value) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                let payload = value.get("payload").unwrap_or(&value);
                let parsed = parse_payload(payload, Instant::now(), epoch_micros_now());
                if let Ok(mut guard) = latest_writer.lock() {
                    *guard = parsed;
                }
            }
        });

        Some(Self { latest })
    }

    pub fn latest(&self) -> Option<Session> {
        self.latest.lock().ok()?.clone()
    }

    /// The three transport subcommands are the documented ones. `seek` and its
    /// argument unit are **not** verified against the tool — if the guess is
    /// wrong the process exits non-zero, and `HybridReader::execute` falls
    /// through to the AppleScript path, which is the tested route for seeking.
    pub fn send(&self, command: MediaCommand) -> anyhow::Result<()> {
        let args: Vec<String> = match command {
            MediaCommand::TogglePlayPause => vec!["toggle-play-pause".to_string()],
            MediaCommand::Next => vec!["next-track".to_string()],
            MediaCommand::Previous => vec!["previous-track".to_string()],
            MediaCommand::Seek { position_ms } => vec![
                "seek".to_string(),
                format!("{:.3}", position_ms as f64 / 1_000.0),
            ],
            // No volume API here; Ok rather than Err so `HybridReader` doesn't
            // retry it through AppleScript, which has none either.
            MediaCommand::AdjustVolume { .. } => return Ok(()),
        };
        let output = CANDIDATES
            .iter()
            .find_map(|path| Command::new(path).args(&args).output().ok())
            .ok_or_else(|| anyhow::anyhow!("media-control not found"))?;
        if !output.status.success() {
            anyhow::bail!(
                "media-control {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(())
    }
}

impl MediaRemoteAdapter {
    /// The system session's cover, from a one-off `media-control get` (the
    /// stream runs with `--no-artwork`, so it doesn't carry a JPEG every
    /// update).
    pub fn artwork(&self) -> anyhow::Result<Option<Vec<u8>>> {
        let output = CANDIDATES
            .iter()
            .find_map(|path| Command::new(path).arg("get").output().ok())
            .ok_or_else(|| anyhow::anyhow!("media-control not found"))?;
        if !output.status.success() {
            anyhow::bail!("media-control get failed: {}", String::from_utf8_lossy(&output.stderr).trim());
        }
        let payload: Value = serde_json::from_slice(&output.stdout)?;
        Ok(artwork_from_payload(&payload))
    }
}

/// The decoded `artworkData` of a `media-control get` payload, if any.
fn artwork_from_payload(payload: &Value) -> Option<Vec<u8>> {
    use base64::Engine;
    let data = payload.get("artworkData")?.as_str()?;
    base64::engine::general_purpose::STANDARD.decode(data.trim()).ok().filter(|bytes| !bytes.is_empty())
}

/// Pure and unit-testable: maps one `media-control --micros` payload object
/// into a `NowPlaying`. `bundleIdentifier`, `playing`, and `title` are the
/// only keys documented as always present when the payload is non-empty;
/// everything else is optional and defaulted — `duration`/`elapsedTime`
/// default to `0` when absent, which `SyncEngine` already treats as "unknown
/// position source" rather than a literal zero-length track.
///
/// `elapsedTimeMicros` is the position as of `timestampEpochMicros`, which can
/// be minutes old: the stream's first line replays the last event, and a
/// playing track sends nothing new until something changes. So a playing
/// track's position is advanced to `now_epoch_micros`.
fn parse_payload(payload: &Value, received_at: Instant, now_epoch_micros: u64) -> Option<Session> {
    let title = payload.get("title")?.as_str()?.to_string();
    if title.trim().is_empty() {
        return None;
    }
    let is_playing = payload.get("playing")?.as_bool()?;

    let artist = payload
        .get("artist")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let duration_ms = micros_field(payload, "durationMicros");
    let mut position_ms = micros_field(payload, "elapsedTimeMicros");
    if is_playing
        && let Some(stamp) = payload.get("timestampEpochMicros").and_then(Value::as_f64)
    {
        let rate = payload.get("playbackRate").and_then(Value::as_f64).unwrap_or(1.0);
        let since_ms = (now_epoch_micros as f64 - stamp).max(0.0) / 1_000.0;
        position_ms += (since_ms * rate.max(0.0)) as u64;
        if duration_ms > 0 {
            position_ms = position_ms.min(duration_ms);
        }
    }
    // Browsers on recent macOS report web media from a helper process
    // (`com.apple.WebKit.GPU`) and name the browser as the parent.
    let bundle_id = ["parentApplicationBundleIdentifier", "bundleIdentifier"]
        .iter()
        .find_map(|key| payload.get(*key).and_then(Value::as_str))
        .filter(|id| !id.is_empty())
        .map(str::to_string);
    let source = bundle_id.as_deref().map(crate::media::macos::app_display_name);

    let now = NowPlaying {
        title,
        artist,
        duration_ms,
        is_playing,
        position_ms,
        received_at,
        can_play_pause: true,
        can_next: true,
        can_previous: true,
        // Hardcoded like the transport flags above: the payload carries no
        // capability information, so this is an assumption, not a report from
        // the source. A source that refuses the seek just snaps back.
        can_seek: true,
        source,
        volume: None,
    };
    Some(Session { now, bundle_id })
}

fn epoch_micros_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_micros() as u64)
}

fn micros_field(payload: &Value, key: &str) -> u64 {
    payload
        .get(key)
        .and_then(Value::as_f64)
        .map_or(0, |micros| (micros / 1_000.0).max(0.0) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn artwork_is_read_from_its_base64() {
        assert_eq!(artwork_from_payload(&json!({"artworkData": "/9j/4A=="})), Some(vec![0xff, 0xd8, 0xff, 0xe0]));
        assert_eq!(artwork_from_payload(&json!({"title": "x"})), None);
        assert_eq!(artwork_from_payload(&json!({"artworkData": "%%%"})), None);
    }

    #[test]
    fn parses_a_full_payload() {
        let payload = json!({
            "bundleIdentifier": "com.spotify.client",
            "playing": true,
            "title": "Song",
            "artist": "Artist",
            "durationMicros": 200_000_000u64,
            "elapsedTimeMicros": 45_000_000u64,
        });

        let session = parse_payload(&payload, Instant::now(), 0).expect("should parse");
        assert_eq!(session.bundle_id.as_deref(), Some("com.spotify.client"));
        let np = session.now;
        assert_eq!(np.source.as_deref(), Some("Spotify"));
        assert_eq!(np.title, "Song");
        assert_eq!(np.artist, "Artist");
        assert_eq!(np.duration_ms, 200_000);
        assert_eq!(np.position_ms, 45_000);
        assert!(np.is_playing);
    }

    #[test]
    fn missing_title_is_rejected() {
        let payload = json!({ "bundleIdentifier": "com.spotify.client", "playing": true });
        assert!(parse_payload(&payload, Instant::now(), 0).is_none());
    }

    #[test]
    fn web_media_is_attributed_to_the_parent_browser() {
        let payload = json!({
            "bundleIdentifier": "com.apple.WebKit.GPU",
            "parentApplicationBundleIdentifier": "com.google.Chrome",
            "playing": true,
            "title": "Song",
        });

        let session = parse_payload(&payload, Instant::now(), 0).expect("should parse");
        assert_eq!(session.bundle_id.as_deref(), Some("com.google.Chrome"));
        assert_eq!(session.now.source.as_deref(), Some("Google Chrome"));
    }

    #[test]
    fn playing_position_is_advanced_to_now() {
        let payload = json!({
            "playing": true,
            "title": "Song",
            "durationMicros": 300_000_000u64,
            "elapsedTimeMicros": 10_000_000u64,
            "timestampEpochMicros": 1_000_000_000_000u64,
            "playbackRate": 1.0,
        });
        // 90 s after the timestamp.
        let np = parse_payload(&payload, Instant::now(), 1_000_090_000_000).unwrap().now;
        assert_eq!(np.position_ms, 100_000);

        // Never past the end of the track.
        let np = parse_payload(&payload, Instant::now(), 1_001_000_000_000).unwrap().now;
        assert_eq!(np.position_ms, 300_000);
    }

    #[test]
    fn paused_position_is_not_advanced() {
        let payload = json!({
            "playing": false,
            "title": "Song",
            "elapsedTimeMicros": 10_000_000u64,
            "timestampEpochMicros": 1_000_000_000_000u64,
        });
        let np = parse_payload(&payload, Instant::now(), 1_000_090_000_000).unwrap().now;
        assert_eq!(np.position_ms, 10_000);
    }

    #[test]
    fn empty_payload_is_rejected() {
        assert!(parse_payload(&json!({}), Instant::now(), 0).is_none());
    }

    #[test]
    fn missing_artist_and_duration_default_sanely() {
        let payload = json!({
            "bundleIdentifier": "com.example.app",
            "playing": false,
            "title": "Untitled",
        });

        let np = parse_payload(&payload, Instant::now(), 0).expect("should parse").now;
        assert_eq!(np.artist, "");
        assert_eq!(np.duration_ms, 0);
        assert_eq!(np.position_ms, 0);
        assert!(!np.is_playing);
    }
}
