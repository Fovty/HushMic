// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! HushMic's part of the Windows desktop, tried on a real one: the tray
//! icon and its menu, notifications, shortcuts, the theme, dialogs. Runs in
//! a user's session, says "ok" or "FAIL" for everything it can check by
//! itself, and takes pictures of what a person has to look at.
//!
//! `shell-lab all C:\shots`, or the parts by name (`shell-lab` lists them).
//! It uses the mouse, the keyboard and the user's settings, and puts back
//! what it changes.

#[cfg(not(windows))]
fn main() {
    eprintln!("shell-lab: only on Windows");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    lab::main();
}

#[cfg(windows)]
#[path = "shell-lab/mod.rs"]
mod lab;
