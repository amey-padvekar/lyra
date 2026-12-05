# Lyra — Upgrade Plan

Companion to `upgrades.md` (the product vision) and `IMPLEMENTATION_PLAN.md`
(the original Windows MVP build plan). This document turns the vision into an
ordered, phase-wise plan **measured against the code as of v0.4.0**, not
against the roadmap's checklist — much of the roadmap's "Phase 1" already ships.

Each phase lists scope, the files it touches, and a **verification gate**. Don't
start the next phase until the current gate passes for real (build/test/run).

---

## Current state (after Phase 1, PR #2)

Phase 0 is complete, and Phase 1 is built and verified on Windows and macOS.
Only the Linux part of its gate is left. The original v0.4.0 baseline this plan was measured against is
summarised at the end of this section.

| Area (from `upgrades.md`) | Status | Evidence |
|---|---|---|
| Media sessions — Windows, macOS, Linux | ✅ Done; Linux CI-only | `src/media/windows.rs` (GSMTC), `macos.rs` + `mediaremote.rs` (`HybridReader`: `media-control` → AppleScript), `linux.rs` (MPRIS). The Linux backend hasn't been run on a real desktop yet. |
| Play/pause, next, previous, seek | ✅ Done | `MediaCommand` + `can_*` flags in `src/domain.rs` |
| Multiple sessions + source selection | ✅ Done | `MediaReader::sources` / `set_preferred_source` on all three backends; the choice is saved in `settings.media.preferred_source`. On macOS the sources are the system session's app plus every scriptable player with a track (Music, Spotify, TV, VLC, Firefox YouTube Music), keyed by bundle id. A preferred app that isn't the system session can only be followed if it's one of those scriptable players. |
| Volume control | ✅ Linux + macOS | `MediaCommand::AdjustVolume`: MPRIS in `linux.rs`; on macOS, AppleScript `sound volume` for Music, Spotify and TV (`media-control` has none). GSMTC has no volume API. The mini-player changes it by scrolling over the card (no buttons), and the lyric line shows the level for a moment. The media worker merges queued steps so a fast scroll doesn't lag. |
| Lyrics providers | ✅ Done, configurable | `src/lyrics/fetcher.rs`: `LyricsProvider` trait (LRCLIB, lyrics.ovh), order picked in the tray and saved in `settings.lyrics.provider_order` |
| Local lyrics cache | ✅ Done | `src/lyrics/cache.rs`: FNV-1a keys and versioned entries (`SCHEMA_VERSION` = 2, `lyrics-v2-*.json`; v2 added word timings) |
| Synced overlay, drag/resize, remembered position | ✅ Done | `src/overlay/`, `ui/main.slint` |
| Playback-state hub | ✅ Done | `src/playback.rs` (`PlaybackController` → `PlaybackState`); `app.rs` is wiring only |
| Persistent settings | ✅ Done | `src/settings.rs` (`SettingsStore`: atomic JSON, `#[serde(default)]` on every field) |
| Global hotkeys, tray | ✅ Done, configurable | `src/hotkey/mod.rs`: overlay/mini-player toggles, transport and volume, all read from settings. Invalid bindings are skipped. |
| Mini-player | ✅ Done | `src/overlay/mini.rs`, `MiniPlayer` in `ui/main.slint`. It has its own saved geometry and shows a letter tile in place of artwork. |
| CI | ✅ Done | `.github/workflows/ci.yml`: clippy `-D warnings` + tests on Windows, macOS, Linux |
| Previous / current / next lines | ✅ Done, 3/5/7 | Vega redesign: three-row rotation in `overlay/presenter.rs`, plus outer lines for 5 and 7 (tray, `settings.lyrics.lines_on_screen`). Scrolling over the card lists the whole song. |
| Logging | 🟡 Unchanged | Still `src/logging.rs`. Switching to `tracing` is an open decision (see below). |
| Word sync (karaoke), timing offset, .lrc import, lyrics search | ✅ Done | Phase 2, below |
| Artwork colours, modes, themes, settings window, click-through, snapping, notifications | ✅ Done | Phase 3, below |
| History, translation, AI, plugins | ❌ Not started | Phases 4–5 |

### Outstanding

- **Phase 1 gate, Linux only** (needs a Linux desktop): run MPRIS, volume and
  scroll-to-change volume on a real desktop, starting with
  `cargo run --example media_sources_probe`; confirm the same track syncs
  there too. Everything else in the gate is verified on Windows and macOS.

### v0.4.0 baseline (historical)

When this plan was written, Linux didn't build (no `PlatformReader`), `app.rs::run()`
was a ~280-line function that owned all state, there was no settings module
(geometry was saved ad hoc and Ctrl+Shift+L was hardcoded), the cache used
`DefaultHasher` with unversioned entries, CI only built releases, and
`CLAUDE.md` was stale. Phase 0 fixed all of these.

---

## Phase 0 — Foundation

Not in `upgrades.md`, but every later phase depends on it.

**Status: ✅ COMPLETE** (PR #1, branch `linux-fix`). Items 1–5 and 7 done;
item 6 (tracing) deferred pending the open decision below.

Gate evidence:
- CI (clippy `-D warnings` + 39 tests) green on Windows, macOS and Linux.
- Windows debug build: legacy `window_geometry.json` restored; move/resize
  writes `settings.json`; geometry stable across two restarts; invalid hotkey
  and corrupt settings fall back to defaults; Ctrl+Shift+L toggles the overlay.
- Live playback (GSMTC): lyrics fetched → `lyrics-v1-*` entry → cache hit after
  restart; active/next line match LRC timestamps; pause/play and click-to-seek
  reach the player. Next/previous not clicked (code unchanged, only moved).

**Scope**

1. **Fix the Linux build.** Add a stub `PlatformReader` for Linux (returns
   `Ok(None)`) so the crate compiles; the real MPRIS reader lands in Phase 1.
2. **Split `run()`** into a playback-state hub: one `PlaybackState` published to
   multiple consumers (overlay now; mini-player, notifications, history later).
   Lyric-row animation logic moves into `src/overlay/`.
3. **Add a `settings` module** — serde to a config file under
   `directories::ProjectDirs`. Migrate window geometry and the hotkey binding
   into it.
4. **Harden the lyrics cache** — stable hash (e.g. FNV/SHA-1 over the normalized
   key) plus a schema version in each entry. Design the schema with Phase 2's
   word timings in mind so it only changes once.
5. **CI test job** — `cargo test` + `cargo clippy -D warnings` on Windows, macOS,
   and Linux.
6. **Logging** — optionally replace `src/logging.rs` with `tracing` (see
   decisions below).
7. Refresh `CLAUDE.md` to reflect the real architecture.

**Files:** `src/app.rs`, `src/media/mod.rs`, `src/media/linux.rs`,
`src/overlay/mod.rs`, new `src/settings.rs`, `src/lyrics/cache.rs`,
`src/hotkey/mod.rs`, `.github/workflows/`, `CLAUDE.md`.

**Gate:** CI `cargo check`/`test`/`clippy` green on all three OSes; manual run
behaves exactly as v0.4.0; settings round-trip across restarts; old cache
entries are ignored or migrated cleanly, never crash.

---

## Phase 1 — Complete Core Companion

**Status: 🟡 done except the Linux check** (PR #2, branch `phase-1-core`).
All scope items built; CI (clippy `-D warnings` + tests) green on Windows,
macOS and Linux.

Verified live on Windows: transport hotkeys (play/pause toggled the player,
invalid binding skipped); source listing, preferred source followed, absent
source falls back to current; mini-player opens, renders, saves its own
geometry, expand/close work; overlay unchanged after the `TransportControls`
refactor.

Verified live on macOS (with `media-control`): track detected, lyrics load
from cache, and the active line and progress match Music's own position, also
when Lyra starts partway through a track. Two fixes went in for this:
- macOS source selection (`HybridReader::sources` / `set_preferred_source`),
  which was missing.
- `media-control` positions are stamped with `timestampEpochMicros`, which the
  adapter ignored, so starting mid-track showed the position of the last event
  (minutes stale). Playing positions are now advanced to the present.
Two players at once on macOS (YouTube Music in Firefox via `media-control`,
plus Music via AppleScript): both are listed in the tray, picking Music from the
tray switches the overlay and lyrics and saves `preferred_source`, and after a
restart Lyra comes back on Music even though Firefox holds the system session.
This found a startup bug on every platform: the saved source was applied after
the media thread's first poll, so startup briefly showed (and fetched lyrics
for) the automatic session. `app/workers.rs` now applies queued requests first.

A second bug showed up when following Firefox while Music took the system
session. Firefox could then only be read from its window title, which has no
artist, duration or position, and splits track names containing " - " the wrong
way. So the overlay jumped to a bogus, artist-less "track" with unsynced
lyrics. `HybridReader` now remembers each app's last system-session reading and
fills in a title-only reading from it when the track matches
(`enrich_from_known`). Verified live. Known limits, all from macOS exposing only
one session: a track change in a browser that doesn't hold the session shows
title-only data, pausing it there isn't detected, and its transport controls
stay disabled.

`cargo run --example media_sources_probe` lists sources and polls each one, on
any OS. On macOS with one player it showed a single deduplicated source, and an
absent preferred source fell back to automatic.

Volume on macOS (beyond the plan, which only asked for MPRIS): AppleScript
`sound volume` for Music, Spotify and TV. In the mini-player it's a scroll over
the card rather than buttons, which crowded the hovered row; the lyric line
shows the level for a moment. A fast scroll first kept changing the volume for
seconds afterwards, because the media worker ran one queued command per poll
cycle; it now takes all queued requests at once and merges volume steps
(`workers::coalesce`). Verified live with Music.

Outstanding before the gate passes:
- MPRIS reader, volume and scroll-to-change volume on a real Linux desktop
  (compiled by CI only). Start with `media_sources_probe` there.

**Scope**

- **Linux MPRIS reader** behind the existing `MediaReader` trait, including
  transport commands and seek.
- **Multiple sessions + source selection.** `MediaReader::poll` currently returns
  a single `Option<NowPlaying>`; change it to expose all sessions plus the
  preferred one. Remember the user's preferred source in settings.
- **Basic mini-player** — a second Slint component fed by the Phase 0 hub
  (artwork placeholder, title/artist, controls, progress).
- **Configurable global shortcuts** — show/hide, play/pause, next, previous.
- Volume control where the platform supports it (MPRIS yes; GSMTC no).

**Files:** `src/media/*`, `src/domain.rs`, `src/hotkey/mod.rs`, `ui/`,
`src/settings.rs`.

**Gate:** the same track syncs correctly on Windows, macOS, and Linux; with two
players running, switching the source works and is remembered after restart.

---

## Phase 2 — Advanced Lyrics Experience

**Status: 🟡 done except translation** (branch `phase-2-lyrics`). The gate
passes: `enhanced_lrc_reports_the_active_word` (engine tests) checks the
active word at chosen timestamps, offsets are saved per song in
`settings.lyrics.offsets`, and the provider order is picked in the tray.
Designs: `design/redesign/P2-Overlay.dc.html` and `P2-Search.dc.html`.

What was built:
- **Karaoke:** `LyricLine.words` from enhanced LRC; `SyncEngine` counts sung
  words; the card paints sung words over the dimmed current line with a
  `StyledText` that draws the whole current line (the row under it is hidden,
  since two text items don't line up exactly in Devanagari). Its default
  colour must not be fully transparent: Slint then skips drawing the item,
  spans included. Lyrics without word timings get estimated ones
  (`lyrics/words.rs`), on by default. Tray Lyrics > Karaoke picks on for every
  song, only songs with word timings, or off (`settings.lyrics.karaoke`).
- **Timing offset:** tray (Lyrics > Earlier / Later / Reset) and optional
  hotkeys `lyrics_earlier` / `lyrics_later`; a short notice shows the change.
- **Providers:** ordered `LyricsProvider` list (LRCLIB first, lyrics.ovh
  first, LRCLIB only); changing it refetches the playing song.
- **Missing / unsynced lyrics:** the card shows a notice with "Search lyrics"
  and "Load .lrc file". User lyrics (`user-lyrics/` in the config dir) beat
  the cache and the providers.
- **Search:** a "Find lyrics" window ranks every provider's results (word
  sync, synced, text only, then length match) with a preview.
- **Lines on screen:** 3, 5 or 7; scrolling over the card lists the whole
  song with "Back to now", which returns on its own after 5 s.

Left: translation / romanization (likely Phase 4, with the AI provider).

**Scope**

- **Word-level sync + karaoke mode.** `LyricLine` gains optional per-word
  timings; `src/lyrics/parser.rs` parses enhanced-LRC `<mm:ss.xx>` word tags;
  `SyncEngine` gains a word cursor. Headless unit tests, same style as existing
  engine tests.
- **Manual sync offset**, persisted per track.
- **Lyrics provider trait** — LRCLIB and lyrics.ovh become ordered, configurable
  providers (this is the seam Phase 5 plugins reuse).
- Import local `.lrc` files; manual lyrics search.
- Previous / current / next layout with configurable line count; manual scroll.
- Graceful states for unsynced and missing lyrics.
- Translation / romanization last — they need an external service or the
  Phase 4 AI provider, and may move there.

**Files:** `src/lyrics/*`, `src/sync/engine.rs`, `ui/main.slint`,
`src/overlay/`, `tests/fixtures/lyrics/`.

**Gate:** an enhanced-LRC fixture yields the correct active word at chosen
timestamps under `cargo test`; offsets persist across restarts; provider order
is configurable.

---

## Phase 3 — Visual and Desktop Experience

**Status: ✅ done, visualizer declined** (branch `phase-3-visual`, PR #6).
Designs: `design/redesign/P3-Artwork`, `P3-Modes`, `P3-Settings`.

What was built:
- **Album colours** (direction C): `MediaReader::artwork()` on every
  platform (macOS `media-control get` + Spotify's URL, GSMTC thumbnail,
  MPRIS `artUrl`); the media worker decodes once per track and
  `artwork::palette_of` derives a contrast-checked card tint and accent.
  Colours: album / Lyra dark / Light.
- **Modes:** compact, expanded, artwork, each with its own geometry, and
  animated switches (window morph + cross-fade).
- **Desktop:** keep-on-screen on launch, mode switch and monitor changes;
  snap to edges and the centre line; click-through with tray/hotkey unlock.
- **Settings window** (tray > Settings…): appearance (colours, highlight,
  size, alignment, opacity, font, blur, mode) with a live preview, lyrics,
  behaviour, and a hotkey recorder that re-registers live.
- **Notifications** on a new song, and optionally showing a hidden card for
  its first seconds.

Gate:
- Every setting applies live: yes (no setting needs a restart).
- Overlay stays on-screen across monitor changes: yes (tested by placing
  it off-screen; unplugging wasn't possible here).
- Idle CPU/memory at v0.4.0 levels: **partly**. Measured on macOS, release
  builds, music playing, 30 s after a 10 s settle: v0.4.0 2.2 % / 98 MB,
  master (end of Phase 2) 3.5 % / 109 MB, Phase 3 3.4 % / 116 MB. Phase 3
  adds nothing measurable in CPU and ~7 MB (decoded cover, image code);
  the rise since v0.4.0 came with Phases 1–2. A profile shows mostly idle
  waits plus per-frame rendering of the moving progress bar. Follow-up:
  render less often while nothing but the progress bar moves.

Visualizer — **no-go for now.** System audio capture needs a different
backend per OS (WASAPI loopback; ScreenCaptureKit or Core Audio taps with a
"record system audio" permission on macOS, unreliable for an unbundled
binary; a PipeWire/PulseAudio monitor on Linux), and an FFT drawn at
30–60 fps works against the idle-CPU gate above. Revisit if Lyra ships as a
signed app bundle and the CPU follow-up lands.

Not verified by hand (no pointer or keyboard in the build session): drag
snapping, tray menus, settings controls, hotkey recording, click-through
passing clicks, notification banners; Windows/Linux artwork beyond CI.

**Scope**

- **Artwork:** add an artwork field to `NowPlaying` (GSMTC thumbnail, MPRIS
  `artUrl`, macOS now-playing artwork). Dominant-color extraction → dynamic
  themes with smooth transitions and user override. This is the redesign's
  direction C ("Sleeve", `design/redesign/C-Sleeve.dc.html`): tint the card
  and mini-player from the cover, replace the mini-player's letter tile with the
  artwork, and keep A's layout. Drive it through the `Theme` global in
  `ui/main.slint`.
- **Overlay modes:** compact, expanded, artwork, karaoke; mode switch via hotkey.
- **Customization:** fonts, sizes, colors, highlight color, spacing, alignment,
  opacity, light/dark, blur where supported — all stored in settings.
- **Click-through mode** — conflicts with drag and hover controls, so it needs a
  deliberate design (e.g. an "unlock" hotkey, or a click-through background with
  interactive controls).
- Multi-monitor positioning and snap-to-edge (extends `src/overlay/screen.rs`).
- Track-change notifications; optional auto-show overlay on track change.
- **Visualizer — time-boxed spike only.** Requires platform audio capture
  (WASAPI loopback / CoreAudio tap / PipeWire); decide go/no-go from the spike.

**Files:** `src/domain.rs`, `src/media/*`, `ui/`, `src/overlay/*`,
`src/settings.rs`, new notifications/theme modules.

**Gate:** every setting applies live without restart; idle CPU and memory stay
at v0.4.0 levels; overlay stays on-screen across monitor changes.

---

## Phase 4 — Music Intelligence

**Scope**

- **Listening history** (local SQLite) — consumes hub events only, so it can be
  pulled forward any time after Phase 0. Searchable, clearable.
- **Analytics:** daily/weekly/monthly summaries, top tracks/artists, streaks,
  time distribution, calendar heatmap.
- **Metadata provider** (e.g. MusicBrainz) for artist/album/genre/year; discovery
  suggestions and external links.
- **Optional AI provider abstraction** — off by default, configurable provider,
  explicit notice whenever data leaves the machine. Powers song explanations,
  translation, music Q&A, and natural-language commands.

**Gate:** with AI disabled, every core feature works unchanged; history and
cached data can be fully cleared from the UI; no network calls for AI unless
the user invokes an AI feature.

---

## Phase 5 — Extensible Platform

**Scope**

- Promote the existing seams to plugin points: media readers, lyrics providers,
  metadata providers, AI providers, overlay widgets.
- Start with compiled-in providers enabled/ordered via settings; defer dynamic
  loading (or WASM) and the permission model until the APIs stabilize.
- Plugin versioning, error isolation, developer documentation.
- This is the point to consider splitting a stable API crate out of the
  single crate.

**Gate:** a new lyrics provider can be added without touching core modules; a
panicking provider can't take down the app.

---

## Phase 6 — Cross-platform Release

**Scope**

- Native packaging: MSI/MSIX (Windows), signed + notarized `.app` (macOS),
  AppImage/Flatpak (Linux).
- Startup on login, auto-update, first-run onboarding.
- Platform-specific test passes and a performance pass (idle CPU, memory,
  startup time, poll efficiency).
- Release documentation.

**Gate:** clean install → first song synced on each OS without reading the
README; auto-update from the previous release works.

---

## Open decisions

`upgrades.md` lists a stack that partly reverses choices justified in
`lyra.md`. Recommended defaults, pending your call:

| Proposal | Recommendation |
|---|---|
| Tokio | Defer. Threads + `mpsc` + blocking `ureq` work; revisit only if AI streaming needs async. |
| SQLite | Adopt in Phase 4 for history only; settings stay a plain file. |
| Tracing | Adopt in Phase 0 as a cheap swap for `src/logging.rs`. |
| Multi-crate workspace | Defer. One crate with firm module boundaries; split only when Phase 5 needs a stable plugin API crate. |

---

## Dependency summary

```
Phase 0 (hub, settings, cache, CI, Linux compiles)
  ├─▶ Phase 1 (MPRIS, multi-session, mini-player, hotkeys)
  ├─▶ Phase 2 (word sync, providers, offsets) ──▶ translation via Phase 4 AI
  ├─▶ Phase 3 (artwork, modes, themes, notifications)
  └─▶ Phase 4 (history can start early) ──▶ AI / discovery
Phase 2/4 provider traits ──▶ Phase 5 plugins ──▶ Phase 6 release
```
