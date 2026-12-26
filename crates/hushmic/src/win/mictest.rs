// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The mic test's takes on Windows. Both come from the engine's tap, so
//! they are the same moment, and they stay in memory. The daemon keeps the
//! engine running meanwhile, whether or not a program uses HushMic.

use super::RECORD_SECS;
use crate::miccheck::take::FrozenTake;
use crate::miccheck::win::speakers::speakers;
use crate::miccheck::win::takes;
use crate::miccheck::Listen;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

/// Until the first sound: a Bluetooth headset takes some seconds to open
/// its microphone. With this and twice [`MARGIN`] a test is over before
/// `hushmic miccheck` stops waiting for it.
const OPENS: Duration = Duration::from_secs(8);
const MARGIN: Duration = Duration::from_secs(5);

/// Nothing to delete: a recording is never written to the disk here.
pub fn remove_recordings() {}

pub(super) struct Takes {
    meter: PathBuf,
    take: Option<Arc<FrozenTake>>,
}

impl Takes {
    /// `meter` is the running engine's.
    pub(super) fn new(meter: &str) -> Result<Takes, String> {
        Ok(Takes {
            meter: meter.into(),
            take: None,
        })
    }

    pub(super) fn record(&mut self, cancel: &AtomicBool) -> Result<(), String> {
        self.take = Some(takes::record(&self.meter, RECORD_SECS, OPENS, cancel)?);
        Ok(())
    }

    pub(super) fn play(&self, side: Listen, cancel: &AtomicBool) -> Result<(), String> {
        let take = self.take.as_ref().ok_or("nothing was recorded")?;
        takes::play(take, side, MARGIN, cancel, speakers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::miccheck::win::fake::Engine;

    #[test]
    fn a_test_records_and_is_over_before_nobody_waits_for_it() {
        let engine = Engine::start("test");
        let cancel = AtomicBool::new(false);
        let mut takes = Takes::new(engine.meter.to_str().unwrap()).unwrap();
        let nothing = takes.play(Listen::Original, &cancel);
        assert_eq!(nothing.unwrap_err(), "nothing was recorded");
        takes.record(&cancel).unwrap();
        let spoken = takes.take.unwrap().secs();
        assert!(spoken >= RECORD_SECS as f32);
        // `hushmic miccheck` waits so long.
        let replay = Duration::from_secs_f32(spoken) + MARGIN;
        assert!(OPENS + Duration::from_secs(RECORD_SECS) + 2 * replay < crate::mictest::LONGEST);
    }
}
