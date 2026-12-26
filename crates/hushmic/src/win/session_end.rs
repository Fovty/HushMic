// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! `session_end.rs` on Windows: the user signs out, or the computer shuts
//! down or restarts. Every window is asked first and then told; HushMic's
//! hidden one answers at once ([`crate::win::shell`]). A setup that
//! replaces HushMic's files asks in the same way.

use crate::win::shell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Threading::SetProcessShutdownParameters;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SHUTTINGDOWN};

/// Windows ends a program 5 s after telling it. The answer is held back
/// this long at most: until it is given the program has its time, and
/// normally it has ended itself by then.
const HOLD: Duration = Duration::from_millis(4500);

/// Later than the programs that use the microphone, which have 0x280.
const AFTER_THE_OTHERS: u32 = 0x180;

static WATCHING: AtomicBool = AtomicBool::new(false);
static ENDING: AtomicBool = AtomicBool::new(false);

/// Hear of the session's end from now on (the daemon, once).
pub fn spawn() {
    match shell::get() {
        Ok(_) => WATCHING.store(true, Ordering::Relaxed),
        Err(e) => eprintln!("[hushmic] session end: {e}"),
    }
    // SAFETY: a plain call about this process.
    unsafe { SetProcessShutdownParameters(AFTER_THE_OTHERS, 0) };
}

/// [`ending`] would know.
pub fn watching() -> bool {
    WATCHING.load(Ordering::Relaxed)
}

/// The session is ending (signing out, or a shutdown under way).
pub fn ending() -> bool {
    // SAFETY: a plain call. It also knows when others were asked first.
    ENDING.load(Ordering::Relaxed) || unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) } != 0
}

/// Windows asks whether the session may end.
pub(crate) fn asked() {
    ENDING.store(true, Ordering::Relaxed);
}

/// Windows says what became of it: it ends, or somebody was against it.
pub(crate) fn answered(ends: bool) {
    ENDING.store(ends, Ordering::Relaxed);
    if ends && crate::sys::request_end() {
        // The rest of the teardown needs this thread, so it goes on hearing
        // messages.
        shell::serve_until(Instant::now() + HOLD);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageW, WM_ENDSESSION, WM_QUERYENDSESSION,
    };

    /// The only test that touches the flags.
    #[test]
    fn an_end_that_was_called_off_is_none() {
        spawn();
        assert!(watching());
        assert!(!ending());
        let window = shell::get().unwrap().window() as HWND;
        // SAFETY: our own window; no pointers.
        let say = |message, w| unsafe { SendMessageW(window, message, w, 0) };
        assert_eq!(say(WM_QUERYENDSESSION, 0), 1, "nobody waits for HushMic");
        assert!(ending());
        say(WM_ENDSESSION, 0);
        assert!(!ending(), "another program was against it");
        say(WM_QUERYENDSESSION, 0);
        let before = Instant::now();
        say(WM_ENDSESSION, 1);
        assert!(ending());
        // nobody in this process ends it, so there is nothing to wait for
        assert!(before.elapsed() < HOLD);
        // Other tests of this process ask as well.
        ENDING.store(false, Ordering::Relaxed);
    }
}
