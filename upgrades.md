# Lyra

**Your Music. Your Lyrics. Your Desktop.**

Lyra is a lightweight, cross-platform desktop music companion built with Rust and Slint. It connects with existing music players to provide synchronized lyrics, a customizable floating overlay, music controls, listening insights, visualizations and intelligent music experiences.

Rather than becoming another music streaming application, Lyra aims to enhance the way users experience music across their desktop.

---

## Table of Contents

- [Vision](#vision)
- [Core Pillars](#core-pillars)
- [Feature Set](#feature-set)
- [Platform Integrations](#platform-integrations)
- [AI Capabilities](#ai-capabilities)
- [Technical Architecture](#technical-architecture)
- [Technology Stack](#technology-stack)
- [Development Roadmap](#development-roadmap)
- [Design Principles](#design-principles)
- [Privacy](#privacy)
- [Contributing](#contributing)

---

## Vision

Lyra aims to become a complete desktop music companion that combines the functionality of an advanced lyrics player, a lightweight music player interface and an extensible desktop music platform.

The application should work alongside existing music services without requiring users to migrate their music libraries or change their preferred streaming applications.

### Product Goals

- Deliver a beautiful and customizable desktop experience.
- Provide accurate, real-time synchronized lyrics.
- Support multiple music players and operating systems.
- Offer useful music information and listening insights.
- Introduce optional AI-powered music intelligence.
- Maintain low resource consumption and fast startup.
- Provide an extensible architecture for future integrations and plugins.

---

## Core Pillars

### 1. Advanced Lyrics Experience

A powerful lyrics engine with synchronized playback, karaoke-style highlighting, translation and customization.

### 2. Complete Music Companion

A collection of lightweight desktop experiences, including mini-player, album artwork, listening history, notifications and visualizations.

### 3. Extensible Music Platform

An extensible foundation supporting external integrations, optional AI capabilities, plugins and customizable desktop widgets.

---

## Feature Set

Features are organized by functional area. Their inclusion represents the intended product scope, not necessarily their current implementation status.

### 1. Music Session Management

Connect Lyra to music applications running on the system.

- Detect active media sessions.
- Retrieve current track and artist information.
- Monitor playback state.
- Retrieve playback position and duration.
- Play, pause and resume playback.
- Skip to the next or previous track.
- Adjust volume where supported.
- Detect track changes automatically.
- Support multiple simultaneous media sessions.
- Allow users to select their preferred media source.
- Remember the preferred media source.

### 2. Advanced Lyrics Engine

#### Lyrics Retrieval

- LRCLIB integration.
- lyrics.ovh fallback.
- Multiple configurable lyrics providers.
- Automatic lyrics retrieval.
- Local lyrics caching.
- Manual lyrics search.
- Import local `.lrc` files.
- Support synchronized and unsynchronized lyrics.
- Handle missing or unavailable lyrics gracefully.

#### Lyrics Synchronization

- Real-time timestamp-based synchronization.
- Word-level synchronization.
- Karaoke-style word highlighting.
- Smooth lyric transitions.
- Previous, current and upcoming lyric lines.
- Manual synchronization adjustment.
- Persistent synchronization corrections.
- Playback drift correction.
- Manual lyric scrolling.

#### Lyrics Customization

- Custom font families.
- Adjustable font sizes.
- Custom text colors.
- Highlight colors.
- Line spacing and alignment.
- Adjustable lyric display count.
- Light and dark themes.
- Custom background opacity.
- Multiple lyric display layouts.

#### Language Support

- Lyrics translation.
- Original and translated lyrics side by side.
- Romanization and phonetic representations.
- Support for multilingual lyrics.
- Language-specific display preferences.

### 3. Desktop Overlay

A customizable floating interface that can remain visible while users work, browse or play games.

#### Overlay Modes

- Floating lyrics overlay.
- Karaoke mode.
- Mini-player mode.
- Compact mode.
- Expanded mode.
- Album artwork mode.
- Custom widget layouts.

#### Window Controls

- Always-on-top support.
- Adjustable transparency.
- Background blur where supported.
- Click-through mode.
- Draggable positioning.
- Snap-to-edge positioning.
- Multi-monitor support.
- Custom window dimensions.
- Remember window position.
- Hide or show overlay using global shortcuts.

#### Interaction

- Show controls on hover.
- Previous and next track controls.
- Play and pause.
- Toggle lyrics visibility.
- Switch overlay modes.
- Quick access to customization settings.

### 4. Mini Player

A compact interface for controlling music without opening the original music application.

Features:

- Album artwork.
- Track title and artist.
- Playback controls.
- Playback progress.
- Track duration.
- Previous and next track.
- Playback source indicator.
- Expandable player interface.
- Customizable layouts.

### 5. Album Artwork and Dynamic Themes

- Retrieve album artwork where available.
- Display high-resolution artwork.
- Extract dominant artwork colors.
- Generate dynamic interface themes.
- Use blurred artwork as overlay backgrounds.
- Smooth transitions between album themes.
- Allow users to override automatically generated themes.

### 6. Listening History and Analytics

Maintain a local history of listening activity.

#### Listening History

- Recently played tracks.
- Recently played artists.
- Listening timeline.
- Track play counts.
- Listening duration.
- Searchable listening history.

#### Listening Analytics

- Daily listening statistics.
- Weekly and monthly summaries.
- Most played songs.
- Most played artists.
- Listening streaks.
- Listening time distribution.
- Calendar-based listening heatmaps.

### 7. Music Visualizer

Provide optional visual experiences that respond to music.

Potential visualizations:

- Audio waveform.
- Frequency spectrum.
- Equalizer-style animations.
- Circular audio visualizer.
- Artwork-reactive animations.
- Minimal visualizer mode.

Audio visualization capabilities will depend on the availability of an appropriate audio source or supported audio capture mechanism on each platform.

### 8. Desktop Notifications

- Track-change notifications.
- Album artwork notifications.
- Artist and track information.
- Configurable notification duration.
- Custom notification appearance.
- Notification preferences.
- Automatic overlay visibility on track changes.

### 9. Global Shortcuts and System Integration

- Global play/pause shortcut.
- Next and previous track shortcuts.
- Show/hide overlay.
- Switch overlay modes.
- Toggle karaoke mode.
- Open mini-player.
- System tray integration.
- Startup on system login.
- Hardware media key support where supported.
- Native desktop notifications.

### 10. Music Discovery

Help users discover music without becoming a streaming service.

Potential capabilities:

- Similar artist suggestions.
- Similar track suggestions.
- Artist information.
- Album information.
- Release year and genre metadata.
- Music discovery based on listening history.
- External links to supported music services.

Discovery capabilities may use third-party metadata and recommendation services.

---

## Optional AI Capabilities

AI will be an optional extension rather than a mandatory application dependency.

Core playback, lyrics, overlays and history functionality must remain available without AI.

### AI Lyrics Assistant

- Explain song meanings.
- Explain difficult phrases.
- Translate lyrics.
- Explain cultural references.
- Summarize a song's themes.
- Provide contextual explanations of lyrics.

### AI Music Assistant

- Answer questions about the currently playing track.
- Explain artist and album information.
- Suggest similar music.
- Generate music discovery suggestions.
- Summarize listening preferences.

### Natural Language Commands

Examples:

- "Show the lyrics."
- "Switch to karaoke mode."
- "Hide the overlay."
- "Explain this song."
- "Show my most played artists."
- "Find similar songs."

### AI Architecture

- Optional AI provider integrations.
- Configurable API providers.
- Local AI integration as a future extension.
- User-controlled AI settings.
- Explicit handling of external data transmission.
- No mandatory cloud AI dependency.

---

## Extensibility and Plugin System

Lyra should eventually support an extensible architecture that allows developers to add functionality without modifying the core application.

### Potential Plugin Categories

- Lyrics providers.
- Music metadata providers.
- Music discovery integrations.
- Visualizer plugins.
- Overlay widgets.
- AI providers.
- External music service integrations.
- Custom automation.

### Plugin Capabilities

- Plugin registration.
- Plugin configuration.
- Enable and disable plugins.
- Plugin-specific settings.
- Version compatibility.
- Permission boundaries.
- Error isolation.
- Plugin documentation.

The plugin system will be introduced after the core application architecture stabilizes.

---

## Platform Integrations

### Windows

- Windows Global System Media Transport Controls (GSMTC).
- Native media session integration.
- System tray.
- Global shortcuts.
- Windows notifications.
- Startup integration.
- Native application packaging.

### macOS

- Now Playing integration.
- AppleScript-based media controls where applicable.
- Login item integration.
- Native notifications.
- macOS application bundle.
- Native window behavior and packaging.

### Linux

- MPRIS media session integration.
- Desktop environment integration.
- System tray support where available.
- Desktop notifications.
- Global shortcuts where supported.
- Linux application packaging.

Platform-specific features will be implemented through dedicated integration layers.

---

## Technical Architecture

Lyra will use a modular architecture with a shared application core and platform-specific integrations.

### High-Level Architecture

```mermaid
flowchart TD
    A[Platform Media Providers] --> B[Media Abstraction Layer]
    B --> C[Media Session Manager]
    C --> D[Playback State Manager]

    D --> E[Lyrics Engine]
    E --> F[Lyrics Providers]
    E --> G[Local Lyrics Cache]
    E --> H[Sync Engine]

    D --> I[Listening History]
    D --> J[Notification Manager]
    D --> K[Music Metadata]

    H --> L[Overlay Controller]
    D --> M[Mini Player]
    K --> N[Artwork and Themes]

    N --> L
    M --> O[Slint UI]
    L --> O

    P[Settings Manager] --> O
    P --> L

    Q[AI Integration Layer] --> R[Optional AI Providers]
    Q --> E
    Q --> K

    S[Plugin Manager] --> B
    S --> F
    S --> Q
```

### Proposed Module Structure

```text
lyra/
├── crates/
│   ├── lyra-core/
│   │   ├── media/
│   │   ├── session/
│   │   ├── playback/
│   │   ├── events/
│   │   └── state/
│   │
│   ├── lyra-lyrics/
│   │   ├── providers/
│   │   ├── parser/
│   │   ├── synchronization/
│   │   ├── translation/
│   │   └── cache/
│   │
│   ├── lyra-overlay/
│   │   ├── window/
│   │   ├── layouts/
│   │   ├── interaction/
│   │   └── positioning/
│   │
│   ├── lyra-metadata/
│   │   ├── artwork/
│   │   ├── artist/
│   │   └── album/
│   │
│   ├── lyra-history/
│   ├── lyra-notifications/
│   ├── lyra-visualizer/
│   ├── lyra-themes/
│   ├── lyra-settings/
│   ├── lyra-hotkeys/
│   ├── lyra-integrations/
│   ├── lyra-ai/
│   └── lyra-plugins/
│
├── apps/
│   └── lyra-desktop/
│       ├── ui/
│       ├── components/
│       ├── views/
│       └── assets/
│
├── platforms/
│   ├── windows/
│   ├── macos/
│   └── linux/
│
├── tests/
├── docs/
├── scripts/
└── Cargo.toml
```

This is a proposed target structure; existing project modules should be migrated incrementally rather than rewritten unnecessarily.

---

## Technology Stack

| Area | Technology |
|---|---|
| Primary language | Rust |
| Desktop UI | Slint |
| Build system | Cargo |
| Windows media | GSMTC |
| macOS media | Now Playing / AppleScript |
| Linux media | MPRIS |
| Lyrics providers | LRCLIB, lyrics.ovh |
| Lyrics format | LRC |
| Local persistence | SQLite / structured local storage |
| Async operations | Tokio |
| Serialization | Serde |
| Logging | Tracing |
| AI integration | Optional provider abstraction |
| Testing | Rust unit and integration tests |

Technology choices may evolve as platform requirements become clearer.

---

## Development Roadmap

Development will follow a balanced approach, prioritizing product experience, engineering quality, performance and cross-platform compatibility.

### Phase 1 — Core Music Companion

- [ ] Stable media session detection.
- [ ] Playback controls.
- [ ] Lyrics retrieval.
- [ ] Lyrics synchronization.
- [ ] Local lyrics caching.
- [ ] Floating lyrics overlay.
- [ ] Basic mini-player.
- [ ] Global shortcuts.
- [ ] System tray integration.
- [ ] Persistent application settings.

### Phase 2 — Advanced Lyrics Experience

- [ ] Word-level synchronization.
- [ ] Karaoke mode.
- [ ] Manual synchronization correction.
- [ ] Lyrics translation.
- [ ] Romanization.
- [ ] Local LRC import.
- [ ] Custom lyric layouts.
- [ ] Improved lyrics provider management.

### Phase 3 — Visual and Desktop Experience

- [ ] Multiple overlay modes.
- [ ] Album artwork integration.
- [ ] Dynamic artwork themes.
- [ ] Custom fonts and typography.
- [ ] Transparency and blur.
- [ ] Click-through mode.
- [ ] Multi-monitor positioning.
- [ ] Track-change notifications.
- [ ] Audio visualizer.

### Phase 4 — Music Intelligence

- [ ] Listening history.
- [ ] Listening analytics.
- [ ] Artist and album metadata.
- [ ] Music discovery.
- [ ] AI lyrics assistant.
- [ ] AI music assistant.
- [ ] Natural language commands.
- [ ] Configurable AI providers.

### Phase 5 — Extensible Platform

- [ ] Plugin architecture.
- [ ] External integrations.
- [ ] Custom widgets.
- [ ] Plugin settings and permissions.
- [ ] Plugin version compatibility.
- [ ] Developer documentation.
- [ ] Community plugin ecosystem.

### Phase 6 — Cross-platform Release

- [ ] Complete Windows support.
- [ ] Complete macOS support.
- [ ] Linux MPRIS support.
- [ ] Platform-specific testing.
- [ ] Native application packaging.
- [ ] Automatic update mechanism.
- [ ] Installation and onboarding experience.
- [ ] Performance optimization.
- [ ] Release documentation.

---

## Design Principles

### Lightweight

Lyra should remain responsive and resource-efficient, even when running in the background.

### Native

Use platform-native integrations wherever practical instead of relying on unnecessary browser-based dependencies.

### Modular

Every major capability should have a clear responsibility and interface.

### Customizable

Users should be able to personalize their music experience without complicated configuration.

### Reliable

Media session changes, unavailable lyrics providers and network failures should not crash the application.

### Privacy-first

Listening history and application preferences should remain local by default.

### Optional Intelligence

AI should enhance the experience, never become a requirement for core functionality.

---

## Privacy

Lyra aims to follow a local-first privacy model.

- Listening history is stored locally by default.
- Lyrics are cached locally.
- AI features are optional.
- External AI providers receive data only when the user invokes functionality that requires them.
- Users should be able to clear local history and cached data.
- No mandatory account or cloud synchronization.
- Plugin permissions should be explicit and limited.

---

## Performance Goals

Performance is a core product requirement.

Areas to optimize:

- Low idle CPU usage.
- Minimal background memory consumption.
- Fast application startup.
- Non-blocking network requests.
- Efficient media session polling.
- Smooth overlay animations.
- Efficient local caching.
- No unnecessary UI rendering.
- Graceful recovery from integration failures.

---

## Contributing

Contributions are welcome.

Potential contribution areas:

- New lyrics providers.
- Platform-specific media integrations.
- UI improvements.
- Overlay layouts.
- Performance improvements.
- Testing and bug fixes.
- Documentation.
- Future plugin integrations.

Contributions should preserve Lyra's modular architecture, performance goals and privacy principles.

---

## Project Philosophy

Lyra is not intended to replace existing music applications.

It is intended to make every music application feel better to use.

**Your Music. Your Lyrics. Your Desktop.**

Built with Rust. Designed for music lovers.