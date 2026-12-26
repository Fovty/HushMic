// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Small things of Windows the other files here share.

use std::io::{self, ErrorKind};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WIN32_ERROR};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{
    CreateEventW, CreateWaitableTimerExW, SetEvent, SetWaitableTimerEx, WaitForMultipleObjects,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE, TIMER_ALL_ACCESS,
};
use windows::Win32::System::WindowsProgramming::QueryInterruptTimePrecise;

/// An error of a call, with its name.
pub fn failed(call: &str, e: windows::core::Error) -> io::Error {
    // Rust knows the kinds of Windows' plain error numbers only.
    let plain = WIN32_ERROR::from_error(&e).map(|w| io::Error::from_raw_os_error(w.0 as i32));
    let kind = plain.map_or(ErrorKind::Other, |p| p.kind());
    io::Error::new(kind, format!("{call}: 0x{:08x}", e.code().0 as u32))
}

/// A text as Windows wants it, with its end.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// A text from Windows, up to its end.
pub fn text(units: &[u16]) -> String {
    let end = units.iter().position(|u| *u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// Windows' interrupt time in ticks of 100 ns. It goes on while the computer
/// sleeps, and usbip-win2 counts the bus' frames by it.
pub fn now() -> u64 {
    // SAFETY: only reads the clock.
    unsafe { QueryInterruptTimePrecise() }
}

/// COM on this thread, for as long as the value lives.
pub struct Com(bool);

impl Com {
    pub fn new() -> Com {
        // SAFETY: balanced in Drop. On a thread that chose the other model
        // it fails, and COM works all the same.
        Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: the counterpart of the call above, on the same thread.
            unsafe { CoUninitialize() };
        }
    }
}

/// A handle to a kernel object, closed with the value.
#[derive(Debug)]
pub struct Handle(pub HANDLE);

// SAFETY: a handle is a number that every thread of the process may use; the
// calls that take it are safe to use from several threads.
unsafe impl Send for Handle {}
// SAFETY: as above.
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: owned by this value, and closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// An event that stays set until somebody resets it.
pub fn event() -> io::Result<Handle> {
    // SAFETY: a new object without a name.
    unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
        .map(Handle)
        .map_err(|e| failed("CreateEvent", e))
}

pub fn set(event: &Handle) {
    // SAFETY: the handle is open as long as it is borrowed.
    unsafe {
        let _ = SetEvent(event.0);
    }
}

/// Waits for the first of `handles`, which one it is, or None after `ms`.
pub fn wait(handles: &[HANDLE], ms: Option<u32>) -> io::Result<Option<usize>> {
    // SAFETY: the caller keeps the handles open.
    let r = unsafe { WaitForMultipleObjects(handles, false, ms.unwrap_or(INFINITE)) };
    match r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize {
        n if n < handles.len() => Ok(Some(n)),
        _ if r == windows::Win32::Foundation::WAIT_TIMEOUT => Ok(None),
        _ => Err(io::Error::last_os_error()),
    }
}

/// A timer that is exact to about half a millisecond without making the
/// whole system tick faster.
pub struct Timer(Handle);

impl Timer {
    pub fn new() -> io::Result<Timer> {
        // SAFETY: a new object without a name.
        unsafe {
            CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
        }
        .map(|h| Timer(Handle(h)))
        .map_err(|e| failed("CreateWaitableTimerEx", e))
    }

    pub fn handle(&self) -> HANDLE {
        self.0 .0
    }

    /// Goes off once, in `ticks` of 100 ns.
    pub fn set(&self, ticks: u64) -> io::Result<()> {
        // Below zero: from now on, rather than a time of day.
        let due = -(ticks.clamp(1, i64::MAX as u64) as i64);
        // SAFETY: an open handle and a number that lives through the call.
        unsafe { SetWaitableTimerEx(self.handle(), &due, 0, None, None, None, 0) }
            .map_err(|e| failed("SetWaitableTimerEx", e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, E_FAIL};

    #[test]
    fn an_error_keeps_its_kind_and_says_the_call() {
        let e = failed("Some::Call", ERROR_ACCESS_DENIED.into());
        assert_eq!(e.kind(), ErrorKind::PermissionDenied);
        assert_eq!(e.to_string(), "Some::Call: 0x80070005");
        let e = failed("Some::Call", E_FAIL.into());
        assert_eq!(e.kind(), ErrorKind::Other);
        assert_eq!(e.to_string(), "Some::Call: 0x80004005");
    }
}
