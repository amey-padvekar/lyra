//! Wiring: starts the worker threads, builds the overlay, and runs the frame
//! loop that moves data between them. Logic lives elsewhere —
//! `playback::PlaybackController` decides *what* to show,
//! `overlay::OverlayPresenter` decides *how*.

mod system;
mod workers;

use workers::{ArtworkUpdate, LyricsRequest, MediaRequest};

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use slint::ComponentHandle;

use crate::domain::NowPlaying;
use crate::lyrics::LyricLine;
use crate::lyrics::user::{UserLyrics, lines_from_text};
use crate::media::MediaSource;
use crate::overlay::{
    LyricsSearchWindow, MiniPlayerPresenter, MiniPlayerWindow, OverlayPresenter, OverlayWindow, SettingChange,
    SettingsView, SettingsWindowHandle,
    grow_overlay_height,
    mini_player_is_visible, set_mini_player_visible, set_window_blur,
};
use crate::playback::{PlaybackController, TrackId};
use crate::lyrics::fetcher::ProviderOrder;
use crate::settings::{
    AppearanceSettings, BehaviourSettings, HotkeySettings, KaraokeMode, LinesOnScreen, OverlayMode, Settings, SettingsStore,
    WindowGeometry,
};

/// How long a card shown for a new song stays before hiding again.
const NEW_SONG_SHOW_FOR: Duration = Duration::from_secs(8);

/// How to undo click-through, for the card's hint.
fn unlock_hint(hotkeys: &HotkeySettings) -> String {
    match hotkeys.toggle_click_through.trim() {
        "" => "unlock from the tray".to_string(),
        keys => format!("{keys} or the tray to unlock"),
    }
}

/// Room one outer lyric line takes on the card (14 px text plus the gap).
const EXTRA_LINE_HEIGHT: f32 = 28.0;

/// ~15 fps: smooth enough for the progress bar, cheap enough to idle at.
const FRAME_INTERVAL: Duration = Duration::from_millis(66);

pub fn run() {
    system::install_signal_handler();

    let (store, settings) = match SettingsStore::new() {
        Ok(store) => {
            let settings = store.load();
            (Some(store), settings)
        }
        Err(e) => {
            crate::log!("could not open settings, using defaults: {e}");
            (None, Settings::default())
        }
    };

    let (np_tx, np_rx) = mpsc::channel::<NowPlaying>();
    let (media_tx, media_rx) = mpsc::channel::<MediaRequest>();
    let (sources_tx, sources_rx) = mpsc::channel::<Vec<MediaSource>>();
    let (art_tx, art_rx) = mpsc::channel::<ArtworkUpdate>();
    let (lyrics_req_tx, lyrics_req_rx) = mpsc::channel::<LyricsRequest>();
    let (lyrics_res_tx, lyrics_res_rx) = mpsc::channel::<(TrackId, Vec<LyricLine>)>();
    let (seek_tx, seek_rx) = mpsc::channel::<f32>();
    // "Load .lrc file" clicks, and the files then picked for a song.
    let (load_tx, load_rx) = mpsc::channel::<()>();
    let (file_tx, file_rx) = mpsc::channel::<(TrackId, PathBuf)>();
    // "Search lyrics" clicks, and the lyrics then chosen for a song.
    let (search_tx, search_rx) = mpsc::channel::<()>();
    let (chosen_tx, chosen_rx) = mpsc::channel::<(TrackId, String)>();
    // Modes picked on the card (compact's expand button).
    let (mode_tx, mode_rx) = mpsc::channel::<OverlayMode>();

    // Before the worker starts polling, so the first poll already follows the
    // saved source.
    let mut selected_source = settings.media.preferred_source.clone();
    let _ = media_tx.send(MediaRequest::SelectSource(selected_source.clone()));
    workers::spawn_media(np_tx, sources_tx, art_tx, media_rx);
    workers::spawn_lyrics(lyrics_req_rx, lyrics_res_tx);

    // The overlay keeps its own handle for geometry; this one records the
    // source preference and lyrics timing. Both go through read-modify-write, so neither
    // clobbers the other's fields.
    let source_store = SettingsStore::new().ok();
    let mut mode = settings.appearance.mode;
    // A mode used for the first time opens where the expanded card was.
    let restored = (*mode.geometry(&mut settings.clone())).or_else(|| {
        settings.window.map(|card| {
            let (width, height) = mode.default_size();
            WindowGeometry { width, height, ..card }
        })
    });
    let overlay = match OverlayWindow::new(mode, restored, store) {
        Ok(overlay) => overlay,
        Err(e) => {
            crate::log!("could not create overlay window: {e}");
            return;
        }
    };
    // Shared with the frame loop, which switches its mode.
    let overlay = Rc::new(overlay);
    let weak = overlay.as_weak();

    // Starts hidden; lives on this stack frame, which outlasts the event loop.
    let mini = match MiniPlayerWindow::new(settings.mini_player_window, SettingsStore::new().ok())
    {
        Ok(mini) => Some(mini),
        Err(e) => {
            crate::log!("could not create mini-player, continuing without it: {e}");
            None
        }
    };
    let mini_weak = mini.as_ref().map(MiniPlayerWindow::as_weak).unwrap_or_default();

    // Cloned before the transport handlers take ownership: seeks and hotkey
    // transports travel the same channel to the same media thread, just from
    // the frame loop.
    let frame_tx = media_tx.clone();
    if let Some(mini) = &mini {
        let mini_tx = media_tx.clone();
        mini.on_media_command(move |command| {
            if mini_tx.send(MediaRequest::Command(command)).is_err() {
                crate::log!("media thread is gone, dropping {command:?}");
            }
        });
        let mini_seek_tx = seek_tx.clone();
        mini.on_seek(move |fraction| {
            let _ = mini_seek_tx.send(fraction);
        });
        // Expand: back to the full lyrics card.
        let overlay_weak = weak.clone();
        let expand_weak = mini_weak.clone();
        mini.on_expand(move || {
            set_mini_player_visible(&expand_weak, false);
            if let Some(overlay) = overlay_weak.upgrade()
                && let Err(e) = overlay.window().show()
            {
                crate::log!("could not show overlay: {e}");
            }
        });
    }
    // Collapse: the card's mini-player button, the mirror of expand.
    let collapse_mini = mini_weak.clone();
    let collapse_overlay = weak.clone();
    overlay.on_show_mini_player(move || {
        set_mini_player_visible(&collapse_mini, true);
        // Without a mini-player (it failed to start) keep the card, rather
        // than leaving nothing on screen.
        if mini_player_is_visible(&collapse_mini)
            && let Some(overlay) = collapse_overlay.upgrade()
            && let Err(e) = overlay.window().hide()
        {
            crate::log!("could not hide overlay: {e}");
        }
    });
    // Settings window: its changes come back over this channel and are
    // applied in the frame loop alongside the tray's.
    let (setting_tx, setting_rx) = mpsc::channel::<SettingChange>();
    let settings_window = SettingsWindowHandle::new()
        .inspect_err(|e| crate::log!("could not create the settings window, continuing without it: {e}"))
        .ok();
    if let Some(window) = &settings_window {
        window.on_change(move |change| {
            let _ = setting_tx.send(change);
        });
    }
    let mut hotkey_settings = settings.hotkeys.clone();
    // What the settings window last showed, so it's only rewritten on change.
    type SettingsShown = (
        AppearanceSettings,
        LinesOnScreen,
        KaraokeMode,
        ProviderOrder,
        Option<bool>,
        HotkeySettings,
        Vec<String>,
        BehaviourSettings,
    );
    let mut settings_shown: Option<SettingsShown> = None;

    let search = LyricsSearchWindow::new()
        .inspect_err(|e| crate::log!("could not create the lyrics search window, continuing without it: {e}"))
        .ok();
    if let Some(search) = &search {
        search.on_choose(move |track, text| {
            let _ = chosen_tx.send((track, text));
        });
        let search_load_tx = load_tx.clone();
        search.on_load_file(move || {
            let _ = search_load_tx.send(());
        });
    }
    overlay.on_load_lyrics_file(move || {
        let _ = load_tx.send(());
    });
    overlay.on_switch_mode(move |mode| {
        let _ = mode_tx.send(mode);
    });
    overlay.on_search_lyrics(move || {
        let _ = search_tx.send(());
    });
    overlay.on_media_command(move |command| {
        if media_tx.send(MediaRequest::Command(command)).is_err() {
            crate::log!("media thread is gone, dropping {command:?}");
        }
    });

    // Handed to the frame loop rather than acted on here: turning the clicked
    // fraction into a position needs the track duration, which the playback
    // controller owns.
    overlay.on_seek(move |fraction| {
        if seek_tx.send(fraction).is_err() {
            crate::log!("seek dropped: nothing is reading the seek channel");
        }
    });

    let mut provider_order = settings.lyrics.provider_order;
    let mut lines_on_screen = settings.lyrics.lines_on_screen;
    let mut karaoke = settings.lyrics.karaoke;
    // Colours, highlight, sizes and the like, as the presenters apply them.
    let mut look = settings.appearance.clone();
    let system = system::SystemEvents::new(&settings.hotkeys, settings.menu_choices());
    // Bindings that are set but couldn't be registered, for the settings window.
    let mut failed_hotkeys = system.failed_hotkeys();
    let mut playback = PlaybackController::new();
    playback.set_karaoke(karaoke);
    playback.set_saved_offsets(settings.lyrics.offsets.clone());
    let mut shown_offset = 0;
    let user_lyrics = UserLyrics::new()
        .inspect_err(|e| crate::log!("could not open user lyrics, loading files disabled: {e}"))
        .ok();
    let dialog_open = Rc::new(Cell::new(false));
    let mut presenter = OverlayPresenter::new(weak.clone());
    presenter.set_extra_lines(lines_on_screen.extra_per_side());
    presenter.set_look(&look);
    let mut mini_presenter = MiniPlayerPresenter::new(mini_weak.clone());
    mini_presenter.set_look(&look);
    let mut sources: Vec<MediaSource> = Vec::new();
    system.show_sources(&sources, selected_source.as_deref());

    let timer = slint::Timer::default();
    let mode_overlay = overlay.clone();
    // One switch per window; both follow the same setting.
    let mut snapping = settings.appearance.snap_to_edges;
    let mut click_through = settings.appearance.click_through;
    let mut behaviour = settings.behaviour.clone();
    // The song playing at launch gets no notification or pop-up: the card
    // is already showing it.
    let mut launch_track: Option<(String, String)> = None;
    let mut announced: Option<(String, String)> = None;
    // When a card shown for a new song hides itself again.
    let mut auto_hide_at: Option<Instant> = None;
    // Applied on the first frame: before the event loop runs there is no
    // native window to set it on.
    let mut click_through_applied = false;
    let snap_switches: Vec<Rc<Cell<bool>>> = std::iter::once(overlay.snapping())
        .chain(mini.as_ref().map(MiniPlayerWindow::snapping))
        .collect();
    for switch in &snap_switches {
        switch.set(snapping);
    }
    timer.start(slint::TimerMode::Repeated, FRAME_INTERVAL, move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };

        let mut requests = system.poll();

        // Settings window changes: those the tray also offers become the same
        // requests; the appearance-only ones are applied here.
        let mut look_changed = false;
        let mut behaviour_changed = false;
        for change in setting_rx.try_iter() {
            match change {
                SettingChange::Colours(m) => requests.colours = Some(m),
                SettingChange::Mode(m) => requests.mode = Some(m),
                SettingChange::Lines(l) => requests.lines_on_screen = Some(l),
                SettingChange::Karaoke(k) => requests.karaoke = Some(k),
                SettingChange::Sources(o) => requests.lyrics_order = Some(o),
                SettingChange::Snap(on) => requests.toggle_snapping |= on != snapping,
                SettingChange::ClickThrough(on) => requests.toggle_click_through |= on != click_through,
                SettingChange::NotifyOnNewSong(on) => {
                    behaviour.notify_on_new_song = on;
                    behaviour_changed = true;
                }
                SettingChange::ShowOnNewSong(on) => {
                    behaviour.show_on_new_song = on;
                    behaviour_changed = true;
                }
                SettingChange::Hotkey(row, keys) => {
                    let Some(slot) = hotkey_settings.slot(row) else {
                        continue;
                    };
                    *slot = keys.clone();
                    crate::log!("hotkeys: row {row} set to {keys:?}");
                    failed_hotkeys = system.rebind_hotkeys(&hotkey_settings);
                    if let Some(window) = &settings_window {
                        let taken = !keys.is_empty() && failed_hotkeys.contains(&keys);
                        window.hotkey_message(&if taken {
                            format!("{keys} couldn't be registered: another app probably uses it. Try another combination.")
                        } else {
                            String::new()
                        });
                    }
                    let saved = hotkey_settings.clone();
                    if let Some(store) = &source_store
                        && let Err(e) = store.update(|s| s.hotkeys = saved)
                    {
                        crate::log!("could not save hotkeys: {e}");
                    }
                }
                SettingChange::RunOnStartup(on) => system.set_run_on_startup(on),
                SettingChange::Highlight(h) => {
                    look.highlight = h;
                    look_changed = true;
                }
                SettingChange::LyricsSize(size) => {
                    look.lyrics_size = size;
                    look_changed = true;
                }
                SettingChange::Alignment(align) => {
                    look.alignment = align;
                    look_changed = true;
                }
                SettingChange::Font(font) => {
                    look.font = font;
                    look_changed = true;
                }
                SettingChange::Blur(on) => {
                    look.blur = on;
                    look_changed = true;
                    click_through_applied = false;
                }
                SettingChange::CardOpacity(percent) => {
                    look.card_opacity = percent;
                    look_changed = true;
                }
            }
        }
        if behaviour_changed {
            let saved = behaviour.clone();
            if let Some(store) = &source_store
                && let Err(e) = store.update(|s| s.behaviour = saved)
            {
                crate::log!("could not save behaviour settings: {e}");
            }
        }
        if look_changed {
            presenter.set_look(&look);
            mini_presenter.set_look(&look);
            let saved = look.clone();
            if let Some(store) = &source_store
                && let Err(e) = store.update(|s| {
                    s.appearance.highlight = saved.highlight;
                    s.appearance.lyrics_size = saved.lyrics_size;
                    s.appearance.alignment = saved.alignment;
                    s.appearance.card_opacity = saved.card_opacity;
                    s.appearance.font = saved.font;
                    s.appearance.blur = saved.blur;
                })
            {
                crate::log!("could not save appearance settings: {e}");
            }
        }
        if requests.open_settings
            && let Some(window) = &settings_window
        {
            settings_shown = None;
            window.open(&SettingsView {
                look: &look,
                lines: lines_on_screen,
                karaoke,
                sources: provider_order,
                run_on_startup: system.run_on_startup(),
                hotkeys: &hotkey_settings,
                failed_hotkeys: &failed_hotkeys,
                behaviour: &behaviour,
            });
        }
        if requests.quit {
            crate::log!("quit requested from tray");
            // Ends `run_event_loop_until_quit()`, so `run()` returns and the
            // process exits normally.
            slint::quit_event_loop().ok();
            return;
        }
        if requests.toggle_overlay {
            // The user took over: don't hide it on them later.
            auto_hide_at = None;
            let window = ui.window();
            let toggled = if window.is_visible() {
                window.hide()
            } else {
                window.show()
            };
            if let Err(e) = toggled {
                crate::log!("could not toggle overlay visibility: {e}");
            }
        }
        if requests.toggle_mini_player {
            let visible = mini_player_is_visible(&mini_weak);
            set_mini_player_visible(&mini_weak, !visible);
            // Its native window may only exist now.
            if let Some(mini) = mini_weak.upgrade() {
                set_window_blur(mini.window(), look.blur);
            }
        }
        for command in requests.media_commands {
            crate::log!("hotkey: {command:?}");
            if frame_tx.send(MediaRequest::Command(command)).is_err() {
                crate::log!("media thread is gone, dropping {command:?}");
            }
        }

        let mut sources_changed = false;
        if let Some(latest) = sources_rx.try_iter().last() {
            let names: Vec<_> = latest.iter().map(|s| format!("{} ({})", s.name, s.id)).collect();
            crate::log!("media sources: [{}]", names.join(", "));
            sources = latest;
            sources_changed = true;
        }
        if let Some(choice) = requests.select_source {
            crate::log!("source selected from tray: {choice:?}");
            let _ = frame_tx.send(MediaRequest::SelectSource(choice.clone()));
            if let Some(store) = &source_store
                && let Err(e) = store.update(|s| s.media.preferred_source = choice.clone())
            {
                crate::log!("could not save source preference: {e}");
            }
            selected_source = choice;
            sources_changed = true;
        }
        if sources_changed {
            system.show_sources(&sources, selected_source.as_deref());
        }

        while let Ok(np) = np_rx.try_recv() {
            if let Some(track_id) = playback.on_now_playing(np) {
                let song = (track_id.0.clone(), track_id.1.clone());
                if launch_track.is_none() {
                    launch_track = Some(song);
                } else if behaviour.show_on_new_song
                    && !ui.window().is_visible()
                    && !mini_player_is_visible(&mini_weak)
                {
                    match ui.window().show() {
                        Ok(()) => auto_hide_at = Some(Instant::now() + NEW_SONG_SHOW_FOR),
                        Err(e) => crate::log!("could not show the card for a new song: {e}"),
                    }
                }
                let _ = lyrics_req_tx.send(LyricsRequest {
                    track: track_id,
                    order: provider_order,
                    refresh: false,
                });
            }
        }

        // After now-playing, so a cover sent right after its track's first
        // reading finds that track already current.
        for update in art_rx.try_iter() {
            crate::log!(
                "artwork: {} for {} - {}",
                if update.artwork.is_some() { "found" } else { "none" },
                update.title,
                update.artist
            );
            playback.on_artwork(&update.title, &update.artist, update.artwork);
        }

        while let Ok((track_id, lines)) = lyrics_res_rx.try_recv() {
            let status = crate::notify::lyrics_status(&lines);
            let applied = playback.on_lyrics(&track_id, lines);
            let song = (track_id.0.clone(), track_id.1.clone());
            if applied
                && behaviour.notify_on_new_song
                && launch_track.as_ref() != Some(&song)
                && announced.as_ref() != Some(&song)
            {
                crate::notify::new_song(&track_id.0, &track_id.1, status);
                announced = Some(song);
            }
        }
        if let Some(at) = auto_hide_at
            && Instant::now() >= at
        {
            auto_hide_at = None;
            if ui.window().is_visible()
                && let Err(e) = ui.window().hide()
            {
                crate::log!("could not hide the card again: {e}");
            }
        }

        let now = Instant::now();

        if let Some(order) = requests.lyrics_order {
            system.show_provider_order(order);
        }
        if let Some(order) = requests.lyrics_order
            && order != provider_order
        {
            crate::log!("lyrics sources: {}", order.label());
            provider_order = order;
            system.show_provider_order(order);
            if let Some(store) = &source_store
                && let Err(e) = store.update(|s| s.lyrics.provider_order = order)
            {
                crate::log!("could not save lyrics sources: {e}");
            }
            // Ask again for the playing song, past the cache, so the change
            // shows now rather than on the next song.
            if let Some(track) = playback.current_track() {
                let _ = lyrics_req_tx.send(LyricsRequest {
                    track: track.clone(),
                    order,
                    refresh: true,
                });
            }
        }

        let load_clicked = load_rx.try_iter().count() > 0;
        if (requests.load_lyrics_file || load_clicked)
            && !dialog_open.get()
            && let Some(track) = playback.current_track().cloned()
        {
            open_lyrics_file_dialog(track, file_tx.clone(), dialog_open.clone());
        }
        let search_clicked = search_rx.try_iter().count() > 0;
        if (requests.search_lyrics || search_clicked)
            && let Some(search) = &search
            && let Some(track) = playback.current_track().cloned()
        {
            search.open(track);
        }
        for (track, text) in chosen_rx.try_iter() {
            let lines = match &user_lyrics {
                Some(store) => store.set(&track.0, &track.1, &text).unwrap_or_else(|e| {
                    crate::log!("lyrics: could not save the chosen lyrics: {e}");
                    Some(lines_from_text(&text))
                }),
                None => Some(lines_from_text(&text)),
            };
            if let Some(lines) = lines.filter(|lines| !lines.is_empty()) {
                crate::log!("lyrics: using searched lyrics for {} - {}", track.0, track.1);
                playback.on_lyrics(&track, lines);
            }
        }
        for (track, path) in file_rx.try_iter() {
            let Some(store) = &user_lyrics else {
                continue;
            };
            match std::fs::read_to_string(&path).map_err(anyhow::Error::from).and_then(|text| store.set(&track.0, &track.1, &text)) {
                Ok(Some(lines)) => {
                    crate::log!("lyrics: loaded {} for {} - {}", path.display(), track.0, track.1);
                    playback.on_lyrics(&track, lines);
                }
                Ok(None) => crate::log!("lyrics: {} holds no lyrics, ignored", path.display()),
                Err(e) => crate::log!("lyrics: could not load {}: {e}", path.display()),
            }
        }

        if requests.toggle_click_through {
            click_through = !click_through;
            look.click_through = click_through;
            click_through_applied = false;
            crate::log!("overlay: click-through {click_through}");
            system.show_click_through(click_through);
            if let Some(store) = &source_store
                && let Err(e) = store.update(|s| s.appearance.click_through = click_through)
            {
                crate::log!("could not save the click-through setting: {e}");
            }
        }
        // Window-level effects: need the native window, so they're (re)applied
        // from here rather than at startup.
        if !click_through_applied {
            mode_overlay.set_click_through(click_through, &unlock_hint(&hotkey_settings));
            set_window_blur(ui.window(), look.blur);
            if let Some(mini) = mini_weak.upgrade() {
                set_window_blur(mini.window(), look.blur);
            }
            click_through_applied = true;
        }

        if requests.toggle_snapping {
            snapping = !snapping;
            look.snap_to_edges = snapping;
            crate::log!("windows: snap to edges {snapping}");
            for switch in &snap_switches {
                switch.set(snapping);
            }
            system.show_snapping(snapping);
            if let Some(store) = &source_store
                && let Err(e) = store.update(|s| s.appearance.snap_to_edges = snapping)
            {
                crate::log!("could not save the snapping setting: {e}");
            }
        }

        // Mode: picked in the tray, or the next one from the hotkey.
        let picked_mode = requests
            .mode
            .or(mode_rx.try_iter().last())
            .or(requests.cycle_mode.then(|| mode.next()));
        if let Some(new_mode) = picked_mode {
            system.show_mode(new_mode);
        }
        if let Some(new_mode) = picked_mode
            && new_mode != mode
        {
            crate::log!("overlay: {} mode", new_mode.label());
            mode = new_mode;
            look.mode = new_mode;
            let saved = source_store.as_ref().and_then(|store| *mode.geometry(&mut store.load()));
            mode_overlay.set_mode(mode, saved);
            if let Some(store) = &source_store
                && let Err(e) = store.update(|s| s.appearance.mode = mode)
            {
                crate::log!("could not save the overlay mode: {e}");
            }
        }

        if let Some(mode) = requests.colours {
            system.show_colours(mode);
        }
        if let Some(mode) = requests.colours
            && mode != look.colours
        {
            look.colours = mode;
            crate::log!("appearance: {}", mode.label());
            presenter.set_look(&look);
            mini_presenter.set_look(&look);
            if let Some(store) = &source_store
                && let Err(e) = store.update(|s| s.appearance.colours = mode)
            {
                crate::log!("could not save the colours setting: {e}");
            }
        }

        // Re-check even when unchanged: clicking the checked item unchecks it.
        if let Some(mode) = requests.karaoke {
            system.show_karaoke(mode);
        }
        if let Some(mode) = requests.karaoke
            && mode != karaoke
        {
            karaoke = mode;
            crate::log!("lyrics: karaoke {}", mode.label());
            playback.set_karaoke(mode);
            if let Some(store) = &source_store
                && let Err(e) = store.update(|s| s.lyrics.karaoke = karaoke)
            {
                crate::log!("could not save the karaoke setting: {e}");
            }
        }

        if let Some(lines) = requests.lines_on_screen {
            system.show_lines_on_screen(lines);
        }
        if let Some(lines) = requests.lines_on_screen
            && lines != lines_on_screen
        {
            crate::log!("lyrics: {} lines on screen", lines.count());
            // Each extra pair of lines needs about one more line height on
            // each side, so the card grows (or shrinks) to keep them in view.
            // Compact mode shows one line whatever the setting, so it keeps
            // its size.
            let rows = (lines.extra_per_side() - lines_on_screen.extra_per_side()) as f32;
            if mode != OverlayMode::Compact {
                grow_overlay_height(&weak, rows * 2.0 * EXTRA_LINE_HEIGHT);
            }
            lines_on_screen = lines;
            presenter.set_extra_lines(lines.extra_per_side());
            system.show_lines_on_screen(lines);
            if let Some(store) = &source_store
                && let Err(e) = store.update(|s| s.lyrics.lines_on_screen = lines)
            {
                crate::log!("could not save lines on screen: {e}");
            }
        }

        for change in requests.lyrics_timing {
            if let Some((key, offset)) = playback.change_offset(change, now)
                && let Some(store) = &source_store
                && let Err(e) = store.update(|s| {
                    if offset == 0 {
                        s.lyrics.offsets.remove(&key);
                    } else {
                        s.lyrics.offsets.insert(key.clone(), offset);
                    }
                })
            {
                crate::log!("could not save lyrics timing: {e}");
            }
        }

        // Only the last click of a tick matters — an earlier one in the same
        // frame is already superseded.
        if let Some(fraction) = seek_rx.try_iter().last()
            && let Some(command) = playback.seek_to_fraction(fraction, now)
            && frame_tx.send(MediaRequest::Command(command)).is_err()
        {
            crate::log!("media thread is gone, dropping seek");
        }

        let state = playback.state(now);
        if state.offset_ms != shown_offset {
            shown_offset = state.offset_ms;
            system.show_lyrics_offset(shown_offset);
        }
        presenter.render(state);
        mini_presenter.render(state);

        // An open settings window follows changes from anywhere (the tray,
        // hotkeys) and previews the song playing.
        if let Some(window) = &settings_window
            && window.is_visible()
        {
            let startup = system.run_on_startup();
            let shown = (
                look.clone(),
                lines_on_screen,
                karaoke,
                provider_order,
                startup,
                hotkey_settings.clone(),
                failed_hotkeys.clone(),
                behaviour.clone(),
            );
            if settings_shown.as_ref() != Some(&shown) {
                window.sync(&SettingsView {
                    look: &look,
                    lines: lines_on_screen,
                    karaoke,
                    sources: provider_order,
                    run_on_startup: startup,
                    hotkeys: &hotkey_settings,
                    failed_hotkeys: &failed_hotkeys,
                    behaviour: &behaviour,
                });
                settings_shown = Some(shown);
            }
            window.show_preview(state, &look);
        }
    });

    if let Err(e) = overlay.run() {
        crate::log!("overlay window error: {e}");
    }
}

/// Opens the "choose a lyrics file" dialog without blocking the frame loop:
/// it runs as a future on Slint's event loop, and the picked file comes back
/// on `file_tx`, tagged with the song it was picked for.
fn open_lyrics_file_dialog(track: TrackId, file_tx: mpsc::Sender<(TrackId, PathBuf)>, dialog_open: Rc<Cell<bool>>) {
    dialog_open.set(true);
    let title = format!("Lyrics for {} – {}", track.0, track.1);
    let open = dialog_open.clone();
    let spawned = slint::spawn_local(async move {
        let picked = rfd::AsyncFileDialog::new()
            .set_title(title)
            .add_filter("Lyrics", &["lrc", "txt"])
            .pick_file()
            .await;
        open.set(false);
        if let Some(file) = picked {
            let _ = file_tx.send((track, file.path().to_path_buf()));
        }
    });
    if let Err(e) = spawned {
        crate::log!("could not open the lyrics file dialog: {e}");
        dialog_open.set(false);
    }
}
