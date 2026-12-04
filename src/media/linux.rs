//! Linux media backend (MPRIS).
//!
//! Placeholder so the crate builds on Linux: reports "nothing playing" and
//! ignores commands. The real MPRIS implementation (via the `mpris` crate)
//! lands in Phase 1 of `UPGRADE_PLAN.md`.

use crate::domain::NowPlaying;
use crate::media::{MediaCommand, MediaReader};

#[derive(Default)]
pub struct MprisReader;

impl MprisReader {
    pub fn new() -> Self {
        Self
    }
}

impl MediaReader for MprisReader {
    fn poll(&mut self) -> anyhow::Result<Option<NowPlaying>> {
        Ok(None)
    }

    fn execute(&mut self, _command: MediaCommand) -> anyhow::Result<()> {
        Ok(())
    }
}
