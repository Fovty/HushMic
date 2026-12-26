// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Bringing HushMic's window to the front. Windows lets only the program the
//! user is just using put a window there; it can hand that right on.

use std::time::{Duration, Instant};
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// How long a new process may take to show its window.
pub const SHOWN_WITHIN: Duration = Duration::from_secs(10);
/// How often it is looked for.
const LOOK: Duration = Duration::from_millis(20);

/// Whoever puts a window to the front next may: the user has just clicked
/// on us, or started us a second time, and what they want to see is
/// another process of ours.
pub fn pass_on() {
    // SAFETY: a plain call; without the right it does nothing.
    unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

/// The process `pid` was started to show a window: that comes up in front.
/// By [`pass_on`] alone it does not when the user clicks twice on the icon,
/// as many do on every icon. The second click makes the taskbar the program
/// in use, which hands the right on to this process and to no other.
pub fn expect(pid: u32) {
    pass_on();
    let follow = move || {
        let start = Instant::now();
        while !raise(pid) && start.elapsed() < SHOWN_WITHIN {
            std::thread::sleep(LOOK);
        }
    };
    let thread = std::thread::Builder::new().name("hushmic-front".into());
    if let Err(e) = thread.spawn(follow) {
        eprintln!("[hushmic] the window may stay behind others: {e}");
    }
}

/// Bring the window of the process `pid` to the front, out of the taskbar
/// too. False: it shows none, or one that hangs.
pub fn raise(pid: u32) -> bool {
    let mut search = Search {
        pid,
        found: std::ptr::null_mut(),
    };
    // SAFETY: the function gets the struct behind the pointer, which
    // outlives the call. The rest are plain calls, and refuse a window that
    // has gone meanwhile.
    unsafe {
        EnumWindows(Some(look_at), (&raw mut search) as LPARAM);
        if search.found.is_null() || IsHungAppWindow(search.found) != 0 {
            return false;
        }
        if IsIconic(search.found) != 0 {
            // Its own thread does it: this one does not wait.
            ShowWindowAsync(search.found, SW_RESTORE);
        }
        // A file dialog that is open over it, or itself.
        SetForegroundWindow(GetLastActivePopup(search.found));
    }
    true
}

struct Search {
    pid: u32,
    found: HWND,
}

/// Take the first window the user would call one: shown, on the taskbar.
/// (The toolkit has others that nobody sees.)
unsafe extern "system" fn look_at(window: HWND, search: LPARAM) -> BOOL {
    // SAFETY: the pointer `raise` handed over.
    let search = unsafe { &mut *(search as *mut Search) };
    let mut pid = 0;
    // SAFETY: plain calls, one number to write.
    let (visible, kind, owner) = unsafe {
        GetWindowThreadProcessId(window, &mut pid);
        (
            IsWindowVisible(window) != 0,
            GetWindowLongPtrW(window, GWL_EXSTYLE) as u32,
            GetWindow(window, GW_OWNER),
        )
    };
    let hidden_kind = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    if pid == search.pid && visible && kind & hidden_kind == 0 && owner.is_null() {
        search.found = window;
        return 0;
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_without_a_window_is_not_raised() {
        assert!(!raise(std::process::id()));
        assert!(!raise(0));
    }
}
