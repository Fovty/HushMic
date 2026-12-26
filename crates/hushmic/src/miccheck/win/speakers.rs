// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The output everything here plays on: the one the user hears Windows on,
//! and the next one when that changes.

use super::feeder::{Failure, Fill, Output};
use hushmic_live::win::play::Player;
use hushmic_live::win::{wasapi, Error};
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};

/// Opens it for the feeder, on the feeder's thread.
pub fn speakers(channels: u16, mut fill: Fill) -> Result<Box<dyn Output>, Failure> {
    // That one has little to do and must not come late for it, also beside
    // programs that keep every processor busy.
    // SAFETY: a plain call for this very thread.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
    let player = Player::start(channels, move |out| fill.fill(out)).map_err(|e| failure(&e))?;
    Ok(Box::new(player))
}

fn failure(e: &Error) -> Failure {
    if wasapi::is_busy(e) {
        let why = "another app keeps the sound output for itself";
        return Failure::Other(format!("{why}; {e}"));
    }
    Failure::Output(e.to_string())
}

impl Output for Player {
    fn heard(&self) -> u64 {
        Player::heard(self)
    }

    fn finished(&self) -> bool {
        Player::finished(self)
    }

    fn lost(&self) -> Option<Failure> {
        Player::lost(self).map(failure)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_output_that_is_taken_is_not_asked_for() {
        let e = |code: u32| Error {
            call: "IAudioClient::Initialize",
            code: code as i32,
        };
        let busy = "another app keeps the sound output for itself; \
                    IAudioClient::Initialize: 0x8889000a";
        assert_eq!(failure(&e(0x8889_000a)), Failure::Other(busy.into()));
        let gone = "IAudioClient::Initialize: 0x88890004";
        assert_eq!(failure(&e(0x8889_0004)), Failure::Output(gone.into()));
    }
}
