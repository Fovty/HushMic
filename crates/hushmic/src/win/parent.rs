// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! `window/parent.rs` on Windows: the window a file dialog opens over, as
//! `hwnd:<handle in hex>`.

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawWindowHandle};
use std::sync::OnceLock;

static PARENT: OnceLock<String> = OnceLock::new();

/// The window's identifier, or "" when there is none.
pub fn get() -> String {
    PARENT.get().cloned().unwrap_or_default()
}

/// Take the identifier from the window just created (once per process).
pub fn set_from(window: &(impl HasWindowHandle + HasDisplayHandle)) {
    if let Ok(RawWindowHandle::Win32(w)) = window.window_handle().map(|h| h.as_raw()) {
        let _ = PARENT.set(format!("hwnd:{:x}", w.hwnd));
    }
}

/// The handle in an identifier; None for "" and what is none.
pub fn handle(id: &str) -> Option<isize> {
    isize::from_str_radix(id.strip_prefix("hwnd:")?, 16)
        .ok()
        .filter(|h| *h != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_identifier_names_its_window() {
        assert_eq!(handle("hwnd:1a03f2"), Some(0x1a03f2));
        for none in ["", "hwnd:", "hwnd:0", "hwnd:x", "x11:400003"] {
            assert_eq!(handle(none), None, "{none}");
        }
        assert_eq!(get(), "", "no window, no parent");
    }
}
