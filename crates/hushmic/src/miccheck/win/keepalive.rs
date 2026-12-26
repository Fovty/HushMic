// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What keeps the engine running while a page listens, on Windows: the
//! daemon is told so ([`listen`](super::win::listen)). That works before
//! there is a way out for the sound, and no program of ours shows up as one
//! that uses HushMic's microphone.

use super::win::listen::{self, Listeners, Looking};
use crate::appstate::Action;
use crate::control;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

/// A daemon that needs longer to answer is told again anyway.
const ANSWER: Duration = Duration::from_secs(1);

static LISTENERS: LazyLock<Arc<Listeners>> = LazyLock::new(|| {
    let tell = |on| {
        let _ = control::ask_within(&[&Action::Listen(on).request_line()], ANSWER);
    };
    Listeners::new(tell, away)
});

/// Whether nobody is at the computer to look at a page that began at `since`.
pub fn away(since: Instant) -> bool {
    listen::away(untouched(), since)
}

/// How long ago the last key, mouse move or touch was, in any program.
fn untouched() -> Duration {
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: the struct this call fills, with its size.
    if unsafe { GetLastInputInfo(&mut last) } == 0 {
        return Duration::ZERO;
    }
    // SAFETY: a plain call. Both are milliseconds in 32 bits and begin again
    // at 0 after 49 days.
    let now = unsafe { GetTickCount() };
    Duration::from_millis(now.wrapping_sub(last.dwTime).into())
}

/// The engine runs while one of these is there.
pub struct KeepAlive {
    _looking: Looking,
}

impl KeepAlive {
    pub fn start(_now: Instant) -> KeepAlive {
        KeepAlive {
            _looking: LISTENERS.look(),
        }
    }

    /// Nothing to start again here: it goes on until it is dropped.
    pub fn poll(&mut self, _now: Instant) {}
}
