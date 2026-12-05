# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project state

Lyra is a working always-on-top lyrics overlay plus an optional mini-player
(v0.4.x). All three media backends are implemented: **Windows** (GSMTC),
**macOS** (`HybridReader`: the `media-control` CLI, falling back to AppleScript
when it isn't installed; `brew install media-control`) and **Linux** (MPRIS via
the `mpris` crate). The Linux backend has only been compiled by CI, not run on a
real desktop. Phase 1 is implemented but its gate is not fully verified yet (see
`UPGRADE_PLAN.md`).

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

On Windows the `windows` crate uses a lot of memory to compile, and
`Cargo.toml` already trims debuginfo for deps. Use `cargo build -j 1` if rustc
runs out of memory.

## Knowledge graph (graphify)

`graphify-out/` (gitignored) holds a code graph of this repo. Use it for
"what uses / is affected by X" questions (`graphify affected "X"`,
`graphify query`, `graphify path "A" "B"`, `graphify explain "X"`), and confirm
answers against the source, because queries match keywords and can pull in
unrelated nodes.

Keep it current. The graph is a snapshot and doesn't see uncommitted edits:
- Run `graphify update .` (code only, no LLM, a few seconds) after changing
  Rust code and before relying on a graph query, and again at the end of any
  task that added, removed, renamed or moved symbols or files.
- The git hooks from `graphify hook install` rebuild it in the background on
  commit, checkout, merge and rebase (log: `~/.cache/graphify-rebuild.log`).
  If it's missing in a fresh clone, run `graphify hook install` and then
  `graphify update .`.
- `ui/main.slint` and `.lrc` fixtures aren't parsed, so the graph has no UI
  nodes.

## Design

The UI follows direction A, "Vega", of the redesign canvas:
https://claude.ai/artifact/KtJPemEKmgP1kJRigZ5G8s (`design/redesign/` is a
snapshot of it; the `.dc.html` files only render inside that canvas, so edit
there and copy them again).
- Lyrics are the hero: previous / current (24 px) / next lines, with track info
  as one small line. Transport appears on hover and stays visible while paused.
  The mini-player shows the current lyric line. Unsynced lyrics show a notice
  instead of the raw text.
- Colours live in the `Theme` global in `ui/main.slint`; the accent is ice blue
  (#8AB4FF), not a player's brand colour.
- Direction C ("Sleeve") is built: the `Theme` global (exported, set from
  Rust per window by `overlay/theme.rs`) takes its card tint and accent from
  the cover, keeping A's layout. Text colours go through `Theme.ink` so the
  Light theme works; don't hard-code `#ffffff` in the card or mini-player.
  Direction B was not chosen.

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
  Slint property layout, including the three-row lyric rotation: previous /
  current / next, each row keeping its text while its role changes),
  `screen.rs` (keep-on-screen, macOS window config), `mini.rs` (the
  mini-player, also rendered from `PlaybackState`, with its own saved geometry),
  `search.rs` (the "Find lyrics" window; searches run on a thread and come back
  over a channel drained by its own timer). Karaoke is a `StyledText` overlay
  on the current row: keep its `default-color` non-transparent, or Slint draws
  nothing. Elements created by `if` can't call a `Timer`'s functions (a Slint
  code-generation bug), so wrap those calls in functions on the component.
  UI is `ui/main.slint`, compiled by `build.rs`.
- **`src/media/`** — `MediaReader` trait (`poll`, `execute(MediaCommand)`, plus
  default-implemented `sources` / `set_preferred_source` for multi-session
  backends) and a `PlatformReader` alias per OS, so `app` never needs its own
  `#[cfg]`. Media sources are picked from the tray, and the choice is saved to
  `settings.media.preferred_source`. On macOS a source id is a bundle id;
  `HybridReader` reads the system session through `media-control` and any
  other player through AppleScript (only the players in `SCRIPTABLE`), and
  commands go to whichever player the last `poll` showed. A source that isn't running falls back to
  the current session. Volume commands only work where the platform supports
  them: MPRIS yes, GSMTC no, macOS only for Music, Spotify and TV (through
  AppleScript's `sound volume`; `media-control` has no volume).
- **`src/artwork.rs`** — decodes a cover (≤256 px) and derives its
  `Palette` off the UI thread; the media worker calls `MediaReader::artwork`
  once per new track and sends an `ArtworkUpdate`.
- **Overlay modes** (`settings.appearance.mode`): compact / expanded /
  artwork, one `MainWindow` with `mode`; each has its own geometry slot.
  `overlay/geometry.rs` morphs the window between them and snaps after a
  drag; `overlay/screen.rs` keeps windows on screen (monitors from winit via
  Slint's `unstable-winit-030`). Click-through and blur also go through the
  winit window and need it realised, so they're applied from the frame loop.
- **`overlay/settings_window.rs`** — the settings window; it holds no state:
  the frame loop `sync`s current values in and its `SettingChange`s become
  the same requests the tray makes. `notify.rs` sends new-song notifications.
- **`src/lyrics/`** — `fetcher.rs` (`LyricsProvider` trait: LRCLIB, lyrics.ovh,
  in the order `settings.lyrics.provider_order` picks; `search_all` feeds the
  "Find lyrics" window), hand-rolled `parser.rs` (LRC, including enhanced-LRC
  word tags into `LyricLine.words`), `user.rs` (lyrics the user loaded or
  picked, in the config dir's `user-lyrics/`; they beat the cache and the
  providers), `cache.rs` (versioned JSON entries keyed by an FNV-1a hash —
  **never** `DefaultHasher`, which isn't stable across Rust releases; bump
  `SCHEMA_VERSION` when the entry format changes).
- Per-song timing offsets live in `settings.lyrics.offsets`, keyed by
  `playback::offset_key` (case-folded artist and title); `SyncEngine` adds
  the offset to the interpolated position.
- **`src/settings.rs`** — `SettingsStore`: JSON in the platform config dir,
  atomic write. Every field must `#[serde(default)]` so old files keep loading.
  Holds overlay and mini-player geometry, the preferred media source, and the
  global hotkeys (overlay/mini-player toggle, transport, volume) in
  `global-hotkey` accelerator syntax, e.g. `"Ctrl+Shift+L"`. If a binding is
  invalid, it's skipped and the other hotkeys still register.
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
