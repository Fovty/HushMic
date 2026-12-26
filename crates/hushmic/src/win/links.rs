// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! `links.rs` on Windows: the shell opens what the user has for it.

use crate::sys::{failed, wide};
use crate::win::sta::Sta;
use std::io;
use windows_sys::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Open `url`: a web address, or a page of Windows' settings
/// (`ms-settings:…`). Never blocks the caller.
pub fn open(url: &str) {
    let url = url.to_owned();
    std::thread::spawn(move || {
        if let Err(e) = shell_open(&url) {
            eprintln!("[hushmic] could not open {url}: {e}");
        }
    });
}

/// Open `url` on this thread: it returns once the browser starts.
pub fn shell_open(url: &str) -> io::Result<()> {
    if !is_address(url) {
        return Err(io::Error::other("not an address"));
    }
    let _com = Sta::enter().map_err(io::Error::other)?;
    let (verb, file) = (wide("open"), wide(url));
    // SAFETY: plain data, zero is valid for every field.
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = size_of_val(&info) as u32;
    // This thread may end right after: whatever starts must have started.
    info.fMask = SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.nShow = SW_SHOWNORMAL;
    // SAFETY: the struct with its size; its texts live until the call is over.
    match unsafe { ShellExecuteExW(&mut info) } {
        0 => Err(failed("ShellExecuteExW")),
        _ => Ok(()),
    }
}

/// Windows' call for addresses also runs programs, which no address of ours
/// means.
fn is_address(what: &str) -> bool {
    ["https://", "http://", "ms-settings:"]
        .iter()
        .any(|p| what.starts_with(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_are_opened() {
        assert!(is_address("https://hushmic.org"));
        assert!(is_address("ms-settings:startupapps"));
        for no in [
            "calc.exe",
            r"C:\Windows\System32\calc.exe",
            "file:///C:/",
            "",
        ] {
            assert!(!is_address(no), "{no}");
            assert!(shell_open(no).is_err());
        }
    }
}
