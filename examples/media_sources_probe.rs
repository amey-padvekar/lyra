// Probe for multi-session support: lists the platform's media sources, then
// polls once while following each of them in turn, and once on automatic.
// Run with: cargo run --example media_sources_probe
//
// Read-only — it never sends a transport command. Start two players (e.g.
// Music and Spotify, or Spotify and a browser tab) before running it; with a
// single player there is nothing to choose between.

use std::thread;
use std::time::Duration;

use lyra::media::{MediaReader, PlatformReader};

fn show(reader: &mut PlatformReader, label: &str) {
    match reader.poll() {
        Ok(Some(np)) => println!(
            "{label}: {} - {} [{}] @ {}ms/{}ms playing={} volume={:?}",
            np.artist,
            np.title,
            np.source.as_deref().unwrap_or("?"),
            np.position_ms,
            np.duration_ms,
            np.is_playing,
            np.volume,
        ),
        Ok(None) => println!("{label}: (nothing playing)"),
        Err(e) => println!("{label}: error: {e}"),
    }
}

fn main() {
    let mut reader = PlatformReader::new();
    // The macOS reader's `media-control` stream needs a moment to report the
    // system session after spawning.
    thread::sleep(Duration::from_millis(1500));

    let sources = match reader.sources() {
        Ok(sources) => sources,
        Err(e) => {
            println!("sources: error: {e}");
            return;
        }
    };
    println!("sources ({}):", sources.len());
    for source in &sources {
        println!("  {} ({})", source.name, source.id);
    }

    show(&mut reader, "automatic");
    for source in &sources {
        reader.set_preferred_source(Some(source.id.clone()));
        show(&mut reader, &format!("following {}", source.name));
    }

    reader.set_preferred_source(Some("com.example.not-running".to_string()));
    show(&mut reader, "following an absent source");
}
