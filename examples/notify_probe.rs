//! Sends one "Now playing" notification, as Lyra does on a new song, to
//! check the platform's notification service works from this build.
//!
//! `cargo run --example notify_probe`

fn main() {
    let result = notify_rust::Notification::new()
        .appname("Lyra")
        .summary("Test song")
        .body("Test artist · Synced lyrics")
        .show();
    match result {
        Ok(_) => println!("notification sent"),
        Err(e) => println!("notification failed: {e}"),
    }
}
