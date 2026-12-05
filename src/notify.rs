//! New-song notifications, through the OS's own notification system.

use crate::lyrics::LyricLine;

/// What a notification says about a song's lyrics.
pub fn lyrics_status(lines: &[LyricLine]) -> &'static str {
    match lines {
        [] => "No lyrics found",
        [only] if only.text.contains('\n') => "Lyrics found, not synced",
        lines if lines.iter().any(|line| !line.words.is_empty()) => "Word-synced lyrics",
        _ => "Synced lyrics",
    }
}

/// Shows "Now playing" for a song. Sent from a short-lived thread, so a
/// slow notification service never holds up the card.
pub fn new_song(title: &str, artist: &str, status: &str) {
    let summary = title.to_string();
    let body = if artist.is_empty() {
        status.to_string()
    } else {
        format!("{artist} · {status}")
    };
    let spawned = std::thread::Builder::new().name("notification".into()).spawn(move || {
        let result = notify_rust::Notification::new()
            .appname("Lyra")
            .summary(&summary)
            .body(&body)
            .show();
        if let Err(e) = result {
            crate::log!("could not show a notification: {e}");
        }
    });
    if let Err(e) = spawned {
        crate::log!("could not start the notification thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::LyricWord;

    #[test]
    fn statuses_describe_the_lyrics() {
        assert_eq!(lyrics_status(&[]), "No lyrics found");
        assert_eq!(lyrics_status(&[LyricLine::new(0, "a\nb".into())]), "Lyrics found, not synced");
        assert_eq!(lyrics_status(&[LyricLine::new(0, "a".into()), LyricLine::new(9, "b".into())]), "Synced lyrics");
        let mut line = LyricLine::new(0, "a b".into());
        line.words = vec![LyricWord { time_ms: 0, text: "a ".into() }];
        assert_eq!(lyrics_status(&[line]), "Word-synced lyrics");
    }
}
