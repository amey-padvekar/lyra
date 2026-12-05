pub mod cache;
pub mod fetcher;
pub mod parser;
pub mod user;
pub mod words;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LyricLine {
    pub time_ms: u64,
    pub text: String,
    /// Per-word timings from enhanced LRC (`<mm:ss.xx>` tags), for karaoke.
    /// Empty for ordinary line-synced lyrics. Concatenated, the words' texts
    /// make up `text`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<LyricWord>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LyricWord {
    pub time_ms: u64,
    /// The word with the spacing that follows it, e.g. `"running "`.
    pub text: String,
}

impl LyricLine {
    /// A line with no word timings.
    pub fn new(time_ms: u64, text: String) -> Self {
        Self {
            time_ms,
            text,
            words: Vec::new(),
        }
    }
}
