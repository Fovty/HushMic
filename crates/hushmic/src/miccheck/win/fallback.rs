// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! There is nothing but the engine's tap to listen to on Windows: before
//! there is a way out nothing could be recorded, and with one HushMic would
//! count as a program that listens to itself. So Mic check waits here and
//! asks for the tap again while the page looks. What keeps the engine from
//! running is the daemon's to say.

use crate::miccheck::take::{ColumnStats, FrozenTake, Rolling};
use crate::miccheck::types::{Column, EngineInfo};
use std::time::{Duration, Instant};

/// The microphone may only just open: ask again after this.
const AGAIN: Duration = Duration::from_millis(500);
/// Another mic check has the tap (`hushmic miccheck` for its few seconds,
/// or a second window). Asked for at once, it would go back and forth.
const TAKEN: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FallbackPoll {
    Waiting,
    Running,
    Died {
        unsupported: bool,
    },
    /// The tap should be asked for again.
    AskAgain,
}

/// See the module docs.
pub struct Fallback {
    again: Instant,
}

impl Fallback {
    /// `taken`: another check took the tap.
    pub fn start(_info: &EngineInfo, now: Instant, taken: bool) -> Option<Fallback> {
        Some(Fallback {
            again: now + if taken { TAKEN } else { AGAIN },
        })
    }

    pub fn poll(
        &mut self,
        now: Instant,
        _rolling: &mut Rolling,
        _done: &mut Vec<(Column, ColumnStats)>,
    ) -> FallbackPoll {
        if now < self.again {
            FallbackPoll::Waiting
        } else {
            FallbackPoll::AskAgain
        }
    }

    /// It has no sound of its own.
    pub fn freeze(&mut self, _frames: usize) -> Option<(FrozenTake, bool, bool)> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::miccheck::types::Engine;

    #[test]
    fn it_asks_again_soon_and_later_when_another_check_has_the_tap() {
        let info = EngineInfo {
            engine: Engine::Filtering,
            meter: None,
            model: String::new(),
            strength_db: 100.0,
            mic_node: None,
            mic_name: String::new(),
            pipewire: true,
        };
        let now = Instant::now();
        for (taken, wait) in [(false, AGAIN), (true, TAKEN)] {
            let mut f = Fallback::start(&info, now, taken).unwrap();
            let mut poll = |after| f.poll(now + after, &mut Rolling::new(), &mut Vec::new());
            assert_eq!(poll(Duration::ZERO), FallbackPoll::Waiting);
            assert_eq!(poll(wait - Duration::from_millis(1)), FallbackPoll::Waiting);
            assert_eq!(poll(wait), FallbackPoll::AskAgain);
            assert!(f.freeze(48_000).is_none(), "nothing to replay");
        }
    }
}
