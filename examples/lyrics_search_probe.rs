//! Runs the "Find lyrics" search against the real providers and prints the
//! ranked results.
//!
//! `cargo run --example lyrics_search_probe -- "Title" "Artist" [seconds] [search text]`

use lyra::lyrics::fetcher::{TrackQuery, default_search_text, search_all};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let title = args.first().map_or("Numb", String::as_str);
    let artist = args.get(1).map_or("Linkin Park", String::as_str);
    let seconds: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
    let text = args.get(3).cloned().unwrap_or_else(|| default_search_text(title, artist));
    let query = TrackQuery {
        title,
        artist,
        duration_ms: seconds * 1_000,
    };
    println!("searching for {text:?}");
    for candidate in search_all(&text, &query)? {
        println!(
            "{:?}\t{}\t{}\t{} ms\t{}",
            candidate.kind, candidate.provider, candidate.title, candidate.duration_ms, candidate.artist
        );
    }
    Ok(())
}
