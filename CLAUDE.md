# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project state

Lyra is a working always-on-top lyrics overlay (v0.4.x). **Windows (GSMTC)** and
**macOS** (`media-control` CLI → AppleScript fallback) media backends are
implemented; **Linux (MPRIS) is a stub** (`src/media/linux.rs` returns
`Ok(None)`) so the crate compiles there — the real reader is Phase 1 work.

Planning docs, in reading order:
- **`lyra.md`** — the original design spec and the *why* behind dependency
  choices and the sync timing model.
- **`IMPLEMENTATION_PLAN.md`** — the Windows MVP build that was actually followed
  (the MVP pivoted from Linux to Windows).
- **`upgrades.md`** — long-term product vision.
- **`UPGRADE_PLAN.md`** — the phased plan against the current code. Check it to
  see which phase is in progress before starting feature work.

## Commands

```sh
cargo build
cargo run                               # launches the overlay; logs to stderr in debug
cargo test                              # all unit tests (headless, no network)
cargo test <name>                       # single test by substring
cargo clippy --all-targets -- -D warnings   # what CI enforces
cargo run --example <name>              # probes in examples/ (gsmtc_probe, lrclib_probe, ...)
```

CI (`.github/workflows/ci.yml`) runs clippy + tests on Windows, macOS and Linux.
`release.yml` builds Windows/macOS binaries on `v*` tags. `cargo fmt` is not
enforced (the tree isn't fmt-clean yet).

On this Windows dev machine the `windows` crate is memory-hungry to compile;
`Cargo.toml` already trims debuginfo for deps. Use `cargo build -j 1` if rustc OOMs.

## Architecture

```
media worker thread ──NowPlaying──▶ ┐
lyrics worker thread ──lines──────▶ │  frame timer (UI thread, ~15 fps)
overlay seek / transport callbacks ▶ ┘     │
                                           ▼
                           PlaybackController (pure) ──PlaybackState──▶ OverlayPresenter ──▶ Slint
```

- **`src/app.rs`** — wiring only: loads settings, spawns workers, builds the
  overlay, runs the frame loop. `app/workers.rs` holds the media-poll and
  lyrics-fetch threads; `app/system.rs` the tray, global hotkey and Unix
  signal handler.
- **`src/playback.rs`** — `PlaybackController`, the hub. No threads, channels or
  UI: side effects come back as return values (`Option<TrackId>` = fetch lyrics,
  `Option<MediaCommand>` = forward a seek). Emits one `PlaybackState` snapshot
  per frame. New consumers (mini-player, notifications, history) should render
  from this snapshot rather than re-deriving state. Unit-tested.
- **`src/sync/engine.rs`** — `SyncEngine`: position interpolation, seek snap vs.
  drift ease, active-line selection. Pure and unit-tested; read "The sync model"
  in `lyra.md` before changing it.
- **`src/overlay/`** — `OverlayWindow` (window creation, drag, geometry
  persistence), `presenter.rs` (`OverlayPresenter`: the only code that knows the
  Slint property layout, including the two-row lyric animation),
  `screen.rs` (keep-on-screen, macOS window config). UI is `ui/main.slint`,
  compiled by `build.rs`.
- **`src/media/`** — `MediaReader` trait (`poll`, `execute(MediaCommand)`) and a
  `PlatformReader` alias per OS, so `app` never needs its own `#[cfg]`.
- **`src/lyrics/`** — `fetcher.rs` (LRCLIB get → LRCLIB search → lyrics.ovh),
  hand-rolled `parser.rs` (LRC), `cache.rs` (versioned JSON entries keyed by an
  FNV-1a hash — **never** `DefaultHasher`, which isn't stable across Rust
  releases; bump `SCHEMA_VERSION` when the entry format changes).
- **`src/settings.rs`** — `SettingsStore`: JSON in the platform config dir,
  atomic write. Every field must `#[serde(default)]` so old files keep loading.
  Holds window geometry and the toggle hotkey (`global-hotkey` accelerator
  syntax, e.g. `"Ctrl+Shift+L"`).
- **`src/cache/`** — `AppCache`: the platform cache dir (lyrics, log file).
- **`src/logging.rs`** — `crate::log!` macro → stderr + rotating file in the
  cache dir (release builds have no console).

### Threading rules

Slint owns the event loop on the main thread. Media reader and lyrics fetcher
(blocking `ureq`) run on their own threads and talk to the UI only through
`mpsc` channels drained by the frame timer — never touch Slint state from a
worker. Tray and hotkey managers must be created on the UI thread and kept alive.

### Track identity

Tracks are compared by `(title, artist)` only — some GSMTC sources jitter
`duration_ms` poll-to-poll. See `playback::same_track`.
