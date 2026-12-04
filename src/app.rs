//! Wiring: starts the worker threads, builds the overlay, and runs the frame
//! loop that moves data between them. Logic lives elsewhere —
//! `playback::PlaybackController` decides *what* to show,
//! `overlay::OverlayPresenter` decides *how*.

mod system;
mod workers;

use std::sync::mpsc;
use std::time::{Duration, Instant};

use slint::ComponentHandle;

use crate::domain::NowPlaying;
use crate::lyrics::LyricLine;
use crate::media::MediaCommand;
use crate::overlay::{OverlayPresenter, OverlayWindow};
use crate::playback::{PlaybackController, TrackId};
use crate::settings::{Settings, SettingsStore};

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
    let (cmd_tx, cmd_rx) = mpsc::channel::<MediaCommand>();
    let (lyrics_req_tx, lyrics_req_rx) = mpsc::channel::<TrackId>();
    let (lyrics_res_tx, lyrics_res_rx) = mpsc::channel::<(TrackId, Vec<LyricLine>)>();
    let (seek_tx, seek_rx) = mpsc::channel::<f32>();

    workers::spawn_media(np_tx, cmd_rx);
    workers::spawn_lyrics(lyrics_req_rx, lyrics_res_tx);

    let overlay = match OverlayWindow::new(settings.window, store) {
        Ok(overlay) => overlay,
        Err(e) => {
            crate::log!("could not create overlay window: {e}");
            return;
        }
    };
    let weak = overlay.as_weak();

    // Cloned before the transport handler takes ownership: seeks and hotkey
    // transports travel the same channel to the same media thread, just from
    // the frame loop.
    let frame_cmd_tx = cmd_tx.clone();
    overlay.on_media_command(move |command| {
        if cmd_tx.send(command).is_err() {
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

    let system = system::SystemEvents::new(&settings.hotkeys);
    let mut playback = PlaybackController::new();
    let mut presenter = OverlayPresenter::new(weak.clone());

    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, FRAME_INTERVAL, move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };

        let requests = system.poll();
        if requests.quit {
            crate::log!("quit requested from tray");
            // Ends `run_event_loop_until_quit()`, so `run()` returns and the
            // process exits normally.
            slint::quit_event_loop().ok();
            return;
        }
        if requests.toggle_overlay {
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
        for command in requests.media_commands {
            crate::log!("hotkey: {command:?}");
            if frame_cmd_tx.send(command).is_err() {
                crate::log!("media thread is gone, dropping {command:?}");
            }
        }

        while let Ok(np) = np_rx.try_recv() {
            if let Some(track_id) = playback.on_now_playing(np) {
                let _ = lyrics_req_tx.send(track_id);
            }
        }

        while let Ok((track_id, lines)) = lyrics_res_rx.try_recv() {
            playback.on_lyrics(&track_id, lines);
        }

        let now = Instant::now();

        // Only the last click of a tick matters — an earlier one in the same
        // frame is already superseded.
        if let Some(fraction) = seek_rx.try_iter().last()
            && let Some(command) = playback.seek_to_fraction(fraction, now)
            && frame_cmd_tx.send(command).is_err()
        {
            crate::log!("media thread is gone, dropping seek");
        }

        presenter.render(playback.state(now));
    });

    if let Err(e) = overlay.run() {
        crate::log!("overlay window error: {e}");
    }
}
