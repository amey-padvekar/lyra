use std::collections::HashMap;
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use serde::Deserialize;

use crate::domain::NowPlaying;
use crate::media::mediaremote::{self, Session};
use crate::media::{MediaCommand, MediaReader, MediaSource};

/// A player the AppleScript path can read and drive. `bundle_id` is what the
/// system Now Playing session reports for the same app, so one id works for
/// both paths and is what gets saved as the user's preferred source.
#[derive(Debug, PartialEq, Eq)]
struct ScriptablePlayer {
    /// The JXA `Application(...)` name, and the key in the scripts' tables.
    script_name: &'static str,
    bundle_id: &'static str,
}

/// Same order as the readers in `SCAN_SCRIPT`.
const SCRIPTABLE: [ScriptablePlayer; 5] = [
    ScriptablePlayer { script_name: "Music", bundle_id: "com.apple.Music" },
    ScriptablePlayer { script_name: "Spotify", bundle_id: "com.spotify.client" },
    ScriptablePlayer { script_name: "TV", bundle_id: "com.apple.TV" },
    ScriptablePlayer { script_name: "VLC", bundle_id: "org.videolan.vlc" },
    ScriptablePlayer { script_name: "Firefox", bundle_id: "org.mozilla.firefox" },
];

fn scriptable_by_name(script_name: &str) -> Option<&'static ScriptablePlayer> {
    SCRIPTABLE.iter().find(|p| p.script_name == script_name)
}

fn scriptable_by_bundle(bundle_id: &str) -> Option<&'static ScriptablePlayer> {
    SCRIPTABLE.iter().find(|p| p.bundle_id == bundle_id)
}

/// A menu-friendly name for a bundle id: a lookup for common players and
/// browsers, otherwise the id's last component (`com.foo.Player` → `Player`).
pub(crate) fn app_display_name(bundle_id: &str) -> String {
    let known = [
        ("com.apple.Music", "Music"),
        ("com.apple.TV", "TV"),
        ("com.apple.Safari", "Safari"),
        ("com.apple.podcasts", "Podcasts"),
        ("com.spotify.client", "Spotify"),
        ("org.videolan.vlc", "VLC"),
        ("org.mozilla.firefox", "Firefox"),
        ("com.google.Chrome", "Google Chrome"),
        ("com.microsoft.edgemac", "Microsoft Edge"),
        ("com.brave.Browser", "Brave"),
        ("company.thebrowser.Browser", "Arc"),
    ];
    if let Some((_, name)) = known.iter().find(|(id, _)| bundle_id.eq_ignore_ascii_case(id)) {
        return (*name).to_string();
    }
    let last = bundle_id.rsplit('.').next().unwrap_or(bundle_id);
    let mut chars = last.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => bundle_id.to_string(),
    }
}

/// AppleScript/`osascript`-driven reader for the players in `SCRIPTABLE`.
/// Despite the historical name this predates, it is *not* MediaRemote-based —
/// see `mediaremote::MediaRemoteAdapter` for the real thing and `HybridReader`
/// for how the two combine.
pub struct AppleScriptReader;

#[derive(Clone, Debug, Deserialize)]
struct MacNowPlaying {
    app: String,
    title: String,
    artist: String,
    duration_ms: u64,
    position_ms: u64,
    is_playing: bool,
    can_play_pause: bool,
    can_next: bool,
    can_previous: bool,
    can_seek: bool,
    /// 0–100 where the app's scripting exposes `sound volume` (Music,
    /// Spotify, TV); absent otherwise.
    #[serde(default)]
    volume: Option<f64>,
}

/// The scan's 0–100 volume as `NowPlaying`'s 0.0–1.0.
fn volume_fraction(volume: Option<f64>) -> Option<f32> {
    volume.map(|v| (v / 100.0).clamp(0.0, 1.0) as f32)
}

impl MacNowPlaying {
    fn into_now_playing(self, player: &ScriptablePlayer) -> NowPlaying {
        NowPlaying {
            title: self.title,
            artist: self.artist,
            duration_ms: self.duration_ms,
            is_playing: self.is_playing,
            position_ms: self.position_ms,
            received_at: Instant::now(),
            can_play_pause: self.can_play_pause,
            can_next: self.can_next,
            can_previous: self.can_previous,
            can_seek: self.can_seek,
            source: Some(app_display_name(player.bundle_id)),
            volume: volume_fraction(self.volume),
        }
    }
}

impl AppleScriptReader {
    /// Every scriptable player that currently has a track, in priority order.
    fn scan(&self) -> anyhow::Result<Vec<(&'static ScriptablePlayer, MacNowPlaying)>> {
        let output = osascript(&["-l", "JavaScript", "-e", SCAN_SCRIPT])
            .context("failed to run osascript for macOS media poll")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            bail!("osascript media poll failed: {}", stderr.trim());
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let found: Vec<MacNowPlaying> = serde_json::from_str(stdout.trim())
            .context("failed to parse osascript now-playing JSON")?;
        Ok(found
            .into_iter()
            .filter_map(|np| Some((scriptable_by_name(&np.app)?, np)))
            .collect())
    }

    /// Sends `command` to `only` when given, otherwise to the first player in
    /// priority order that accepts it.
    fn execute(
        &self,
        command: MediaCommand,
        only: Option<&'static ScriptablePlayer>,
    ) -> anyhow::Result<()> {
        // Seek and volume carry a value, so their scripts are built per call.
        // Every substitution is text this code produced itself — a number it
        // formatted and a name from `SCRIPTABLE` — so nothing from the
        // source, the user or the settings file reaches the script.
        let body = match command {
            MediaCommand::TogglePlayPause => EXECUTE_TOGGLE_SCRIPT.to_string(),
            MediaCommand::Next => EXECUTE_NEXT_SCRIPT.to_string(),
            MediaCommand::Previous => EXECUTE_PREVIOUS_SCRIPT.to_string(),
            MediaCommand::Seek { position_ms } => EXECUTE_SEEK_SCRIPT.replace(
                SEEK_SECONDS_PLACEHOLDER,
                &format!("{:.3}", position_ms as f64 / 1_000.0),
            ),
            MediaCommand::AdjustVolume { delta_percent } => EXECUTE_VOLUME_SCRIPT
                .replace(VOLUME_DELTA_PLACEHOLDER, &delta_percent.to_string()),
        };
        let only = only.map_or_else(|| "null".to_string(), |p| format!("\"{}\"", p.script_name));
        let script = format!("const ONLY = {only};\n{body}\n{DISPATCH_SCRIPT}");

        let output = osascript(&["-l", "JavaScript", "-e", script.as_str()])
            .context("failed to run osascript for macOS media command")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            bail!(
                "osascript media command {:?} failed: {}",
                command,
                stderr.trim()
            );
        }

        let accepted = String::from_utf8_lossy(&output.stdout).trim() == "true";
        if !accepted {
            crate::log!("media: source declined {command:?}");
        }
        Ok(())
    }
}

/// How long a scan stays good for the tray's source list. Sources appear and
/// disappear slowly, and with `media-control` installed this is the only
/// reason to run `osascript` at all.
const SOURCES_SCAN_MAX_AGE: Duration = Duration::from_secs(3);
/// How long a scan stays good for `poll`: long enough that the scan
/// `sources()` makes just before a poll in the same tick is reused.
const POLL_SCAN_MAX_AGE: Duration = Duration::from_millis(500);

/// Longest an AppleScript call may take. A player that has stopped
/// answering Apple Events would otherwise hold `osascript` for its two-minute
/// AppleEvent timeout, and with it the media thread and the whole card.
const OSASCRIPT_LIMIT: Duration = Duration::from_secs(4);

/// Runs `osascript` with `args`, killing it after `OSASCRIPT_LIMIT`.
fn osascript(args: &[&str]) -> anyhow::Result<std::process::Output> {
    use std::io::Read;
    use std::process::Stdio;

    let mut child = Command::new("osascript")
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    // Read both pipes on their own threads, so a large result can't fill a
    // pipe and stall the script while we wait for it to exit.
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    };
    let stdout = drain(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let stderr = drain(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() > OSASCRIPT_LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            bail!("osascript took longer than {:?}; is the player responding?", OSASCRIPT_LIMIT);
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    Ok(std::process::Output {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

/// A cover for a player read through AppleScript. Only Spotify names one
/// (as a URL); Music's `raw data of artwork` can stall for a minute on an
/// AppleEvent timeout, and Music is nearly always the system session, whose
/// cover comes from `media-control` instead.
fn script_artwork(player: &ScriptablePlayer) -> anyhow::Result<Option<Vec<u8>>> {
    if player.bundle_id != "com.spotify.client" {
        return Ok(None);
    }
    let output = osascript(&["-e", "tell application \"Spotify\" to artwork url of current track"])
        .context("failed to run osascript for Spotify artwork")?;
    if !output.status.success() {
        return Ok(None);
    }
    let url = String::from_utf8_lossy(&output.stdout).trim().to_string();
    super::download_artwork(&url)
}

/// What the last `poll` showed, so a command reaches the player on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Nothing,
    System,
    Script(&'static ScriptablePlayer),
}

/// Which reading to show. Pure so the preference rules are unit-testable.
#[derive(Debug, PartialEq, Eq)]
enum Pick {
    Nothing,
    /// The system session from `media-control`.
    System,
    /// This index into the scan.
    Script(usize),
}

/// `session` is `Some(bundle_id)` when the system session has a track, and
/// `scanned` lists the bundle ids of the scanned players in priority order.
///
/// A preferred source is shown whenever it is playing, from the system session
/// if that is the same app (its data is richer) and otherwise from its scan.
/// A preferred source that isn't running falls back to automatic: the system
/// session, then the first scanned player.
fn pick(preferred: Option<&str>, session: Option<Option<&str>>, scanned: &[&str]) -> Pick {
    if let Some(preferred) = preferred {
        if session == Some(Some(preferred)) {
            return Pick::System;
        }
        if let Some(i) = scanned.iter().position(|id| *id == preferred) {
            return Pick::Script(i);
        }
    }
    if session.is_some() {
        Pick::System
    } else if scanned.is_empty() {
        Pick::Nothing
    } else {
        Pick::Script(0)
    }
}

/// Fills in what the window-title reader can't see (artist, duration,
/// position, play state) from `known`, the last system-session reading for the
/// same app, when both describe the same track. The Firefox reader only has a
/// title, so without this a browser source that loses the system session to
/// another app turns into a different, artist-less track with no position.
///
/// Capabilities stay as scraped: the system session now belongs to another
/// app, so a transport command can't reach this one.
fn enrich_from_known(scraped: NowPlaying, known: &NowPlaying, now: Instant) -> NowPlaying {
    let lossy = scraped.duration_ms == 0;
    // The window-title reader splits "A - B" into title A and artist B, but
    // YouTube Music's window title is usually just the track name, and track
    // names contain " - " too ("Zamaana Lage - Rewind"). So the unsplit text
    // counts as a match as well.
    let unsplit = if scraped.artist.is_empty() {
        scraped.title.clone()
    } else {
        format!("{} - {}", scraped.title, scraped.artist)
    };
    let same_track = unsplit == known.title
        || (scraped.title == known.title
            && (scraped.artist.is_empty() || scraped.artist == known.artist));
    if !lossy || !same_track {
        return scraped;
    }
    let mut position_ms = known.position_ms;
    if known.is_playing {
        position_ms += now.saturating_duration_since(known.received_at).as_millis() as u64;
        if known.duration_ms > 0 {
            position_ms = position_ms.min(known.duration_ms);
        }
    }
    NowPlaying {
        title: known.title.clone(),
        artist: known.artist.clone(),
        duration_ms: known.duration_ms,
        position_ms,
        is_playing: known.is_playing,
        received_at: now,
        ..scraped
    }
}

/// Prefers the system-level Now Playing session (via `media-control`, when
/// installed) over AppleScript automation: it reflects whatever the OS
/// considers "now playing" regardless of which app or browser tab is
/// currently focused, which AppleScript window/tab scraping fundamentally
/// cannot see. Falls back to `AppleScriptReader` whenever the adapter has
/// nothing to report — either because it isn't installed, or because nothing
/// is registered with the system media session at all.
///
/// Sources are the system session's app plus every scriptable player with a
/// track. The system session only ever holds one app, so a preferred source
/// that isn't the system's current one is read through AppleScript, which
/// limits it to the players in `SCRIPTABLE`.
pub struct HybridReader {
    adapter: Option<mediaremote::MediaRemoteAdapter>,
    fallback: AppleScriptReader,
    preferred: Option<String>,
    scan: Option<(Instant, Vec<(&'static ScriptablePlayer, MacNowPlaying)>)>,
    shown: Shown,
    /// The last system-session reading per bundle id, for `enrich_from_known`.
    last_session: HashMap<String, NowPlaying>,
}

impl HybridReader {
    pub fn new() -> Self {
        Self {
            adapter: mediaremote::MediaRemoteAdapter::spawn(),
            fallback: AppleScriptReader,
            preferred: None,
            scan: None,
            shown: Shown::Nothing,
            last_session: HashMap::new(),
        }
    }

    fn session(&self) -> Option<Session> {
        self.adapter.as_ref()?.latest()
    }

    /// The last scan if it is younger than `max_age`, otherwise a new one. A
    /// failed scan is remembered as empty, so a broken `osascript` is retried
    /// at the same pace rather than on every call.
    fn scan(
        &mut self,
        max_age: Duration,
    ) -> anyhow::Result<Vec<(&'static ScriptablePlayer, MacNowPlaying)>> {
        let fresh = matches!(&self.scan, Some((at, _)) if at.elapsed() <= max_age);
        if !fresh {
            let result = self.fallback.scan();
            let players = result.as_ref().map(Vec::clone).unwrap_or_default();
            self.scan = Some((Instant::now(), players));
            result?;
        }
        Ok(self.scan.as_ref().map(|(_, players)| players.clone()).unwrap_or_default())
    }
}

impl Default for HybridReader {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaReader for HybridReader {
    fn poll(&mut self) -> anyhow::Result<Option<NowPlaying>> {
        let session = self.session();
        if let Some(Session { now, bundle_id: Some(id) }) = &session {
            self.last_session.insert(id.clone(), now.clone());
        }
        let session_bundle = session.as_ref().map(|s| s.bundle_id.as_deref());

        // Only touch AppleScript when the answer can come from it: nothing in
        // the system session, or a preferred scriptable player that the
        // system session isn't currently showing.
        let wants_other_player = self.preferred.as_deref().is_some_and(|preferred| {
            session_bundle != Some(Some(preferred)) && scriptable_by_bundle(preferred).is_some()
        });
        let scanned = if session.is_none() || wants_other_player {
            match self.scan(POLL_SCAN_MAX_AGE) {
                Ok(scanned) => scanned,
                Err(e) if session.is_some() => {
                    crate::log!("media: AppleScript scan failed: {e}");
                    Vec::new()
                }
                Err(e) => {
                    self.shown = Shown::Nothing;
                    return Err(e);
                }
            }
        } else {
            Vec::new()
        };

        let scanned_ids: Vec<&str> = scanned.iter().map(|(p, _)| p.bundle_id).collect();
        let session_player = session_bundle.flatten().and_then(scriptable_by_bundle);
        match pick(self.preferred.as_deref(), session_bundle, &scanned_ids) {
            Pick::Nothing => {
                self.shown = Shown::Nothing;
                Ok(None)
            }
            Pick::System => {
                self.shown = Shown::System;
                let mut now = session.map(|s| s.now);
                // The system session carries no volume. When its app is one
                // AppleScript can read, take the level from the scan that
                // `sources()` keeps fresh anyway.
                if let Some(now) = &mut now
                    && let Some(player) = session_player
                    && let Ok(scanned) = self.scan(SOURCES_SCAN_MAX_AGE)
                {
                    now.volume = scanned
                        .into_iter()
                        .find(|(p, _)| p.bundle_id == player.bundle_id)
                        .and_then(|(_, np)| volume_fraction(np.volume));
                }
                Ok(now)
            }
            Pick::Script(i) => {
                let (player, np) = scanned.into_iter().nth(i).expect("pick returns an index into scanned");
                self.shown = Shown::Script(player);
                let np = np.into_now_playing(player);
                Ok(Some(match self.last_session.get(player.bundle_id) {
                    Some(known) => enrich_from_known(np, known, Instant::now()),
                    None => np,
                }))
            }
        }
    }

    fn artwork(&mut self) -> anyhow::Result<Option<Vec<u8>>> {
        match self.shown {
            Shown::System => match &self.adapter {
                Some(adapter) => adapter.artwork(),
                None => Ok(None),
            },
            Shown::Script(player) => script_artwork(player),
            Shown::Nothing => Ok(None),
        }
    }

    fn execute(&mut self, command: MediaCommand) -> anyhow::Result<()> {
        if let MediaCommand::AdjustVolume { .. } = command {
            // `media-control` has no volume command, so this only ever goes
            // through AppleScript, and only to the app on screen: never the
            // first app that happens to be running.
            let target = match self.shown {
                Shown::Script(player) => Some(player),
                _ => self
                    .session()
                    .and_then(|s| s.bundle_id)
                    .and_then(|id| scriptable_by_bundle(&id)),
            };
            let Some(player) = target else {
                return Ok(());
            };
            let result = self.fallback.execute(command, Some(player));
            // Show the new level on the next poll, not after the scan ages out.
            self.scan = None;
            return result;
        }
        if let Shown::Script(player) = self.shown {
            return self.fallback.execute(command, Some(player));
        }
        if let Some(adapter) = &self.adapter {
            match adapter.send(command) {
                Ok(()) => return Ok(()),
                Err(e) => crate::log!("media-control command {command:?} failed, falling back to AppleScript: {e}"),
            }
        }
        let target = self
            .session()
            .and_then(|s| s.bundle_id)
            .and_then(|id| scriptable_by_bundle(&id));
        self.fallback.execute(command, target)
    }

    fn sources(&mut self) -> anyhow::Result<Vec<MediaSource>> {
        let mut sources: Vec<MediaSource> = Vec::new();
        if let Some(id) = self.session().and_then(|s| s.bundle_id) {
            sources.push(MediaSource { name: app_display_name(&id), id });
        }
        for (player, _) in self.scan(SOURCES_SCAN_MAX_AGE)? {
            if !sources.iter().any(|source| source.id == player.bundle_id) {
                sources.push(MediaSource {
                    id: player.bundle_id.to_string(),
                    name: app_display_name(player.bundle_id),
                });
            }
        }
        Ok(sources)
    }

    fn set_preferred_source(&mut self, id: Option<String>) {
        self.preferred = id;
    }
}

/// Lists every player with a current track, in priority order, each tagged
/// with its `app` (the `ScriptablePlayer::script_name`).
const SCAN_SCRIPT: &str = r#"
function callOr(f, fallback) {
  try {
    return f();
  } catch (e) {
    return fallback;
  }
}

function readMusicLike(name) {
  try {
    const app = Application(name);
    if (!app.running()) {
      return null;
    }
    const state = String(callOr(() => app.playerState(), ""));
    const track = app.currentTrack();
    if (!track) {
      return null;
    }
    const title = String(callOr(() => track.name(), ""));
    if (title.trim() === "") {
      return null;
    }
    const artist = String(callOr(() => track.artist(), ""));
    return {
      title: title,
      artist: artist,
      duration_ms: Math.max(0, Math.round(Number(callOr(() => track.duration(), 0) || 0) * 1000)),
      position_ms: Math.max(0, Math.round(Number(callOr(() => app.playerPosition(), 0) || 0) * 1000)),
      is_playing: state === "playing",
      can_play_pause: true,
      can_next: true,
      can_previous: true,
      can_seek: true,
      volume: (() => {
        const v = Number(callOr(() => app.soundVolume(), NaN));
        return isNaN(v) ? null : v;
      })()
    };
  } catch (e) {
    return null;
  }
}

function readVlc() {
  try {
    const app = Application("VLC");
    if (!app.running()) {
      return null;
    }

    const title = String(
      callOr(() => app.nameOfCurrentItem(), "")
      || callOr(() => app.currentItem().name(), "")
      || ""
    );
    if (title.trim() === "") {
      return null;
    }

    const artist = String(
      callOr(() => app.artistOfCurrentItem(), "")
      || callOr(() => app.currentItem().artist(), "")
      || ""
    );
    return {
      title: title,
      artist: artist,
      duration_ms: Math.max(0, Math.round(Number(callOr(() => app.durationOfCurrentItem(), 0) || 0) * 1000)),
      position_ms: Math.max(0, Math.round(Number(callOr(() => app.playerPosition(), 0) || 0) * 1000)),
      is_playing: Boolean(callOr(() => app.playing(), false)),
      can_play_pause: true,
      can_next: true,
      can_previous: true,
      can_seek: true
    };
  } catch (e) {
    return null;
  }
}

function parseYouTubeMusicTitle(windowTitle) {
  const marker = " | YouTube Music";
  if (!windowTitle || !windowTitle.endsWith(marker)) {
    return null;
  }
  const raw = windowTitle.slice(0, windowTitle.length - marker.length).trim();
  if (raw === "") {
    return null;
  }
  // Most YT Music titles are either "Track - Artist" or just "Track".
  const pieces = raw.split(" - ");
  const title = String((pieces[0] || "").trim());
  if (title === "") {
    return null;
  }
  const artist = pieces.length > 1 ? String(pieces.slice(1).join(" - ").trim()) : "";
  return {
    title: title,
    artist: artist,
    duration_ms: 0,
    position_ms: 0,
    is_playing: true,
    can_play_pause: false,
    can_next: false,
    can_previous: false,
    can_seek: false
  };
}

function readFirefoxYouTubeMusic() {
  try {
    const app = Application("Firefox");
    if (!app.running()) {
      return null;
    }
    const titles = callOr(() => app.windows.name(), []);
    for (const title of titles) {
      const parsed = parseYouTubeMusicTitle(String(title || ""));
      if (parsed !== null) {
        return parsed;
      }
    }
    return null;
  } catch (e) {
    return null;
  }
}

const readers = [
  ["Music", () => readMusicLike("Music")],
  ["Spotify", () => readMusicLike("Spotify")],
  ["TV", () => readMusicLike("TV")],
  ["VLC", () => readVlc()],
  ["Firefox", () => readFirefoxYouTubeMusic()],
];
const found = [];
for (const [app, read] of readers) {
  const value = read();
  if (value !== null) {
    value.app = app;
    found.push(value);
  }
}

JSON.stringify(found);
"#;

const EXECUTE_TOGGLE_SCRIPT: &str = r#"
function callOk(f) {
  try {
    f();
    return true;
  } catch (e) {
    return false;
  }
}

function sendToggleMusicLike(name) {
  try {
    const app = Application(name);
    if (!app.running()) {
      return false;
    }
    return callOk(() => app.playpause()) || callOk(() => app.playPause());
  } catch (e) {
    return false;
  }
}

function sendToggleVlc() {
  try {
    const app = Application("VLC");
    if (!app.running()) {
      return false;
    }
    let playing = false;
    try {
      playing = Boolean(app.playing());
    } catch (e) {
      playing = false;
    }
    if (playing) {
      return callOk(() => app.pause());
    }
    return callOk(() => app.play());
  } catch (e) {
    return false;
  }
}

const handlers = {
  Music: () => sendToggleMusicLike("Music"),
  Spotify: () => sendToggleMusicLike("Spotify"),
  TV: () => sendToggleMusicLike("TV"),
  VLC: () => sendToggleVlc(),
};
"#;

const EXECUTE_NEXT_SCRIPT: &str = r#"
function callOk(f) {
  try {
    f();
    return true;
  } catch (e) {
    return false;
  }
}

function sendNextMusicLike(name) {
  try {
    const app = Application(name);
    if (!app.running()) {
      return false;
    }
    return callOk(() => app.nextTrack()) || callOk(() => app.next());
  } catch (e) {
    return false;
  }
}

function sendNextVlc() {
  try {
    const app = Application("VLC");
    if (!app.running()) {
      return false;
    }
    return callOk(() => app.next()) || callOk(() => app.nextTrack());
  } catch (e) {
    return false;
  }
}
const handlers = {
  Music: () => sendNextMusicLike("Music"),
  Spotify: () => sendNextMusicLike("Spotify"),
  TV: () => sendNextMusicLike("TV"),
  VLC: () => sendNextVlc(),
};
"#;

const EXECUTE_PREVIOUS_SCRIPT: &str = r#"
function callOk(f) {
  try {
    f();
    return true;
  } catch (e) {
    return false;
  }
}

function sendPreviousMusicLike(name) {
  try {
    const app = Application(name);
    if (!app.running()) {
      return false;
    }
    return callOk(() => app.previousTrack()) || callOk(() => app.previous());
  } catch (e) {
    return false;
  }
}

function sendPreviousVlc() {
  try {
    const app = Application("VLC");
    if (!app.running()) {
      return false;
    }
    return callOk(() => app.previous()) || callOk(() => app.previousTrack());
  } catch (e) {
    return false;
  }
}
const handlers = {
  Music: () => sendPreviousMusicLike("Music"),
  Spotify: () => sendPreviousMusicLike("Spotify"),
  TV: () => sendPreviousMusicLike("TV"),
  VLC: () => sendPreviousVlc(),
};
"#;

/// Substituted with the target position in seconds before the script runs.
const SEEK_SECONDS_PLACEHOLDER: &str = "__SEEK_SECONDS__";

/// Every setter goes through `callOk`: the position property differs between
/// these apps and their scripting dictionaries change between versions, so a
/// name a given app does not have has to read as "source declined" rather than
/// failing the whole command.
const EXECUTE_SEEK_SCRIPT: &str = r#"
function callOk(f) {
  try {
    f();
    return true;
  } catch (e) {
    return false;
  }
}

const seconds = __SEEK_SECONDS__;

function seekMusicLike(name) {
  try {
    const app = Application(name);
    if (!app.running()) {
      return false;
    }
    return callOk(() => { app.playerPosition = seconds; });
  } catch (e) {
    return false;
  }
}

function seekVlc() {
  try {
    const app = Application("VLC");
    if (!app.running()) {
      return false;
    }
    return callOk(() => { app.currentTime = Math.round(seconds); })
      || callOk(() => { app.playerPosition = seconds; });
  } catch (e) {
    return false;
  }
}

const handlers = {
  Music: () => seekMusicLike("Music"),
  Spotify: () => seekMusicLike("Spotify"),
  TV: () => seekMusicLike("TV"),
  VLC: () => seekVlc(),
};
"#;

/// Substituted with the signed change in percentage points.
const VOLUME_DELTA_PLACEHOLDER: &str = "__VOLUME_DELTA__";

/// Nudges `sound volume` (0–100) on the apps whose scripting has it. VLC's
/// volume uses a different scale and is left out.
const EXECUTE_VOLUME_SCRIPT: &str = r#"
function callOk(f) {
  try {
    f();
    return true;
  } catch (e) {
    return false;
  }
}

const delta = __VOLUME_DELTA__;

function nudgeMusicLike(name) {
  try {
    const app = Application(name);
    if (!app.running()) {
      return false;
    }
    const now = Number(app.soundVolume());
    if (isNaN(now)) {
      return false;
    }
    const next = Math.max(0, Math.min(100, Math.round(now + delta)));
    return callOk(() => { app.soundVolume = next; });
  } catch (e) {
    return false;
  }
}

const handlers = {
  Music: () => nudgeMusicLike("Music"),
  Spotify: () => nudgeMusicLike("Spotify"),
  TV: () => nudgeMusicLike("TV"),
};
"#;

/// Appended to every command script after its `handlers` table. Tries only
/// `ONLY` when set, otherwise every handler in priority order, and prints
/// whether one accepted the command.
const DISPATCH_SCRIPT: &str = r#"
(ONLY === null ? Object.keys(handlers) : [ONLY])
  .some((name) => handlers[name] !== undefined && handlers[name]());
"#;

#[cfg(test)]
mod tests {
    use super::*;

    const SPOTIFY: &str = "com.spotify.client";
    const MUSIC: &str = "com.apple.Music";
    const CHROME: &str = "com.google.Chrome";

    #[test]
    fn automatic_prefers_the_system_session() {
        assert_eq!(pick(None, Some(Some(CHROME)), &[MUSIC]), Pick::System);
        assert_eq!(pick(None, Some(None), &[]), Pick::System);
    }

    #[test]
    fn automatic_without_a_session_takes_the_first_scanned_player() {
        assert_eq!(pick(None, None, &[MUSIC, SPOTIFY]), Pick::Script(0));
        assert_eq!(pick(None, None, &[]), Pick::Nothing);
    }

    #[test]
    fn preferred_source_in_the_system_session_uses_it() {
        assert_eq!(pick(Some(SPOTIFY), Some(Some(SPOTIFY)), &[MUSIC, SPOTIFY]), Pick::System);
    }

    #[test]
    fn preferred_source_outside_the_system_session_is_read_by_script() {
        assert_eq!(pick(Some(SPOTIFY), Some(Some(CHROME)), &[MUSIC, SPOTIFY]), Pick::Script(1));
        assert_eq!(pick(Some(SPOTIFY), None, &[MUSIC, SPOTIFY]), Pick::Script(1));
    }

    #[test]
    fn absent_preferred_source_falls_back_to_automatic() {
        assert_eq!(pick(Some(SPOTIFY), Some(Some(CHROME)), &[MUSIC]), Pick::System);
        assert_eq!(pick(Some(SPOTIFY), None, &[MUSIC]), Pick::Script(0));
        assert_eq!(pick(Some(SPOTIFY), None, &[]), Pick::Nothing);
    }

    fn now_playing(title: &str, artist: &str, duration_ms: u64, position_ms: u64) -> NowPlaying {
        NowPlaying {
            title: title.to_string(),
            artist: artist.to_string(),
            duration_ms,
            is_playing: true,
            position_ms,
            received_at: Instant::now(),
            can_play_pause: false,
            can_next: false,
            can_previous: false,
            can_seek: false,
            source: Some("Firefox".to_string()),
            volume: None,
        }
    }

    #[test]
    fn title_only_reading_is_filled_in_from_the_last_session() {
        let start = Instant::now();
        let known = NowPlaying {
            received_at: start,
            can_play_pause: true,
            ..now_playing("Sahiba", "Aditya Rikhari", 190_000, 45_000)
        };
        let scraped = now_playing("Sahiba", "", 0, 0);

        let np = enrich_from_known(scraped, &known, start + Duration::from_secs(10));
        assert_eq!(np.artist, "Aditya Rikhari");
        assert_eq!(np.duration_ms, 190_000);
        assert_eq!(np.position_ms, 55_000);
        assert!(np.is_playing);
        // The system session belongs to another app now.
        assert!(!np.can_play_pause);
    }

    #[test]
    fn a_track_name_containing_a_dash_still_matches() {
        let known = now_playing("Zamaana Lage - Rewind", "Pritam", 237_000, 30_000);
        // How the window-title reader splits "Zamaana Lage - Rewind | YouTube Music".
        let scraped = now_playing("Zamaana Lage", "Rewind", 0, 0);

        let np = enrich_from_known(scraped, &known, Instant::now());
        assert_eq!(np.title, "Zamaana Lage - Rewind");
        assert_eq!(np.artist, "Pritam");
        assert_eq!(np.duration_ms, 237_000);
    }

    #[test]
    fn paused_session_position_does_not_advance() {
        let start = Instant::now();
        let known = NowPlaying {
            received_at: start,
            is_playing: false,
            ..now_playing("Sahiba", "Aditya Rikhari", 190_000, 45_000)
        };
        let np = enrich_from_known(now_playing("Sahiba", "", 0, 0), &known, start + Duration::from_secs(10));
        assert_eq!(np.position_ms, 45_000);
        assert!(!np.is_playing);
    }

    #[test]
    fn a_different_track_is_not_filled_in() {
        let known = now_playing("Sahiba", "Aditya Rikhari", 190_000, 45_000);
        let np = enrich_from_known(now_playing("Kesariya", "", 0, 0), &known, Instant::now());
        assert_eq!(np.title, "Kesariya");
        assert_eq!(np.artist, "");
        assert_eq!(np.duration_ms, 0);
    }

    #[test]
    fn a_full_reading_is_left_alone() {
        let known = now_playing("Song", "Artist", 200_000, 10_000);
        let full = now_playing("Song", "Artist", 200_000, 90_000);
        assert_eq!(enrich_from_known(full, &known, Instant::now()).position_ms, 90_000);
    }

    #[test]
    fn scanned_volume_becomes_a_fraction() {
        assert_eq!(volume_fraction(Some(65.0)), Some(0.65));
        assert_eq!(volume_fraction(Some(140.0)), Some(1.0));
        assert_eq!(volume_fraction(None), None);
    }

    #[test]
    fn volume_script_takes_a_signed_delta() {
        let script = EXECUTE_VOLUME_SCRIPT.replace(VOLUME_DELTA_PLACEHOLDER, &(-5i8).to_string());
        assert!(script.contains("const delta = -5;"));
    }

    #[test]
    fn display_names() {
        assert_eq!(app_display_name("com.spotify.client"), "Spotify");
        assert_eq!(app_display_name("com.google.chrome"), "Google Chrome");
        assert_eq!(app_display_name("com.example.player"), "Player");
        assert_eq!(app_display_name("standalone"), "Standalone");
        assert_eq!(app_display_name(""), "");
    }

    #[test]
    fn every_scriptable_player_has_a_scan_reader_and_a_unique_bundle() {
        for player in &SCRIPTABLE {
            assert!(
                SCAN_SCRIPT.contains(&format!("[\"{}\",", player.script_name)),
                "{} missing from SCAN_SCRIPT",
                player.script_name
            );
            assert_eq!(scriptable_by_bundle(player.bundle_id), Some(player));
        }
    }

    #[test]
    fn command_scripts_define_handlers_for_dispatch() {
        for script in [
            EXECUTE_TOGGLE_SCRIPT,
            EXECUTE_NEXT_SCRIPT,
            EXECUTE_PREVIOUS_SCRIPT,
            EXECUTE_SEEK_SCRIPT,
            EXECUTE_VOLUME_SCRIPT,
        ] {
            assert!(script.contains("const handlers = {"));
        }
    }
}
