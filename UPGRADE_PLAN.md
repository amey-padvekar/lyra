# Lyra — Upgrade Plan

Companion to `upgrades.md` (the product vision) and `IMPLEMENTATION_PLAN.md`
(the original Windows MVP build plan). This document turns the vision into an
ordered, phase-wise plan **measured against the code as of v0.4.0**, not
against the roadmap's checklist — much of the roadmap's "Phase 1" already ships.

Each phase lists scope, the files it touches, and a **verification gate**. Don't
start the next phase until the current gate passes for real (build/test/run).

---

## Current state (v0.4.0)

| Area (from `upgrades.md`) | Status | Evidence |
|---|---|---|
| Media sessions — Windows, macOS | ✅ Done | `src/media/windows.rs` (GSMTC), `src/media/macos.rs` + `mediaremote.rs` |
| Play/pause, next, previous, seek | ✅ Done | `MediaCommand` + `can_*` flags in `src/domain.rs` |
| Lyrics: LRCLIB → lyrics.ovh fallback | ✅ Done | `src/lyrics/fetcher.rs` |
| Local lyrics cache | ✅ Done, fragile | `src/lyrics/cache.rs` keys files with `DefaultHasher` (not stable across Rust versions — a toolchain bump can silently invalidate the cache); entries are unversioned bare `Vec<LyricLine>` JSON |
| Synced overlay, drag/resize, remembered position | ✅ Done | `src/overlay/mod.rs`, `ui/main.slint` |
| Global hotkey, tray | ✅ Done, hardcoded | `src/hotkey/mod.rs` — Ctrl+Shift+L only |
| Persistent settings | 🟡 Partial | Only window geometry, ad hoc inside `src/overlay/mod.rs` |
| Previous / current / next lines | 🟡 Partial | Two-line display (current + next) |
| **Linux (MPRIS)** | ❌ Missing — build likely broken | `src/media/linux.rs` is 1 line; `src/media/mod.rs` has no Linux `PlatformReader`, but `src/app.rs` imports it unconditionally |
| Mini-player, modes, artwork, themes, notifications, history, visualizer, word sync, translation, AI, plugins | ❌ Not started | — |

### Structural blockers

- `app.rs::run()` is a ~280-line function owning every channel, the UI timer,
  and the lyric animation. Every new consumer of playback state (mini-player,
  notifications, history) would otherwise be bolted onto it.
- No settings module.
- CI (`.github/workflows/release.yml`) only builds releases — no `cargo test` or
  `clippy` job.
- `CLAUDE.md` is stale (describes scaffolding / Linux-first).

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

**Status: 🟡 implemented, gate partly verified** (PR #2, branch `phase-1-core`).
All scope items built; CI (clippy `-D warnings` + tests) green on Windows,
macOS and Linux.

Verified live on Windows: transport hotkeys (play/pause toggled the player,
invalid binding skipped); source listing, preferred source followed, absent
source falls back to current; mini-player opens, renders, saves its own
geometry, expand/close work; overlay unchanged after the `TransportControls`
refactor.

Outstanding before the gate passes (needs hardware not available here):
- MPRIS reader and volume on a real Linux desktop (compiled by CI only).
- Switching between two simultaneously playing sources via the tray.
- Mini-player volume controls (only appear where volume is supported, i.e. Linux).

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

**Scope**

- **Artwork:** add an artwork field to `NowPlaying` (GSMTC thumbnail, MPRIS
  `artUrl`, macOS now-playing artwork). Dominant-color extraction → dynamic
  themes with smooth transitions and user override.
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
