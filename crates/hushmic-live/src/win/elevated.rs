// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Another program with administrator rights: Windows asks the user first.

use super::com::{wide, At};
use super::Error;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{ERROR_CANCELLED, HANDLE, WAIT_TIMEOUT};
use windows::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
    SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, SetForegroundWindow, SW_SHOWNORMAL,
};

/// A process that runs with those rights. It cannot be ended from here.
pub struct Elevated(OwnedHandle);

impl Elevated {
    /// Asks, and starts it in the folder it lies in. Returns when the user
    /// has answered; without an answer that is a no after two minutes
    /// ([`declined`]).
    pub fn start(program: &Path, words: &str) -> Result<Elevated, Error> {
        // The shell works with parts that need an apartment of their own,
        // and the thread that calls this may be in the shared one.
        std::thread::scope(|scope| {
            let thread = std::thread::Builder::new().name("hushmic-ask".into());
            let asks = thread.spawn_scoped(scope, || ask(program, words));
            let asks = asks
                .map_err(windows::core::Error::from)
                .at("CreateThread")?;
            asks.join().unwrap_or(Err(Error {
                call: "ShellExecuteExW(runas)",
                code: 0,
            }))
        })
    }

    /// Its exit code; none while it runs.
    pub fn ended(&self) -> Option<u32> {
        let h = HANDLE(self.0.as_raw_handle());
        // SAFETY: a live handle that may be waited for, and an output number.
        unsafe {
            if WaitForSingleObject(h, 0) == WAIT_TIMEOUT {
                return None;
            }
            let mut code = 0;
            let _ = GetExitCodeProcess(h, &mut code);
            Some(code)
        }
    }
}

/// The user said no, or nothing at all.
pub fn declined(e: &Error) -> bool {
    e.code == ERROR_CANCELLED.to_hresult().0
}

fn ask(program: &Path, words: &str) -> Result<Elevated, Error> {
    // SAFETY: taken back below, on the same thread.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let started = execute(program, words);
    if com.is_ok() {
        // SAFETY: balances the successful call above.
        unsafe { CoUninitialize() };
    }
    started
}

fn execute(program: &Path, words: &str) -> Result<Elevated, Error> {
    const CALL: &str = "ShellExecuteExW(runas)";
    let (file, words) = (wide(program), wide(words));
    let folder = program.parent().map(wide);
    // SAFETY: a plain call; there may be none.
    let asking = unsafe { GetForegroundWindow() };
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        // Windows asks at once for a window in front, and only blinks in the
        // taskbar for others. The user has just clicked in this one.
        hwnd: asking,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(words.as_ptr()),
        lpDirectory: folder
            .as_ref()
            .map_or(PCWSTR::null(), |f| PCWSTR(f.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: a structure that says its size; its strings live longer than
    // the call.
    let answered = unsafe { ShellExecuteExW(&mut info) }.at(CALL);
    // The window is another process's. After the question, whatever the
    // answer, Windows puts the program before that one to the front, over
    // it, and the next key goes there.
    if !asking.is_invalid() {
        // SAFETY: a plain call; a window that has gone meanwhile is refused.
        let _ = unsafe { SetForegroundWindow(asking) };
    }
    answered?;
    if info.hProcess.is_invalid() {
        return Err(Error {
            call: CALL,
            code: 0,
        });
    }
    // SAFETY: a new handle, ours by `SEE_MASK_NOCLOSEPROCESS`.
    Ok(Elevated(unsafe {
        OwnedHandle::from_raw_handle(info.hProcess.0)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, WIN32_ERROR};

    #[test]
    fn a_no_is_no_failure() {
        let is_a_no = |e: WIN32_ERROR| {
            let code = e.to_hresult().0;
            declined(&Error { call: "", code })
        };
        assert!(is_a_no(WIN32_ERROR(1223)));
        assert!(!is_a_no(ERROR_ACCESS_DENIED) && !is_a_no(ERROR_FILE_NOT_FOUND));
    }
}
