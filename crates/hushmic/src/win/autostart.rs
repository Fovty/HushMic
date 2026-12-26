// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Starting at sign-in on Windows: a value under the user's Run key, which
//! Windows lists under Settings › Apps › Startup. There the user can switch
//! it off as well; HushMic reads that switch and never touches it.

use super::reg::{self, Key, Value};
use super::run::{self, Origin, Step};
use super::{identity, registration};
use std::io;
use std::path::{Path, PathBuf};

pub const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const SWITCHES: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

/// No version of HushMic for Windows came before the one that keeps a state
/// file, so no entry tells of one.
pub fn desktop_path() -> PathBuf {
    PathBuf::new()
}

/// The user's word: start this copy at sign-in, or none.
pub fn set_autostart(enabled: bool) -> io::Result<()> {
    if !enabled {
        return reg::unset(RUN, &identity::names().name);
    }
    // The value has no place for the variable, so it would start the
    // installed HushMic's settings instead of these.
    if crate::dirs::home().is_some() {
        return Err(io::Error::other(
            "a HushMic with a folder of its own (HUSHMIC_HOME) can't start by itself",
        ));
    }
    write(&me()?)
}

/// Bring the value in line with the settings when the daemon starts: a
/// program that was moved, or a value somebody removed.
pub fn reconcile(enabled: bool) -> io::Result<()> {
    if crate::dirs::home().is_some() {
        return Ok(());
    }
    let me = me()?;
    let value = reg::get(RUN, &identity::names().name)?.and_then(|v| v.as_text());
    let there = |p: &str| Path::new(p).is_file();
    match run::at_start(enabled, origin(&me), value.as_deref(), &me, there) {
        Step::Leave => Ok(()),
        Step::Write => write(&me),
        Step::Remove => reg::unset(RUN, &identity::names().name),
    }
}

/// The value starts this copy: the user's word, when the settings can't say.
pub fn is_autostart_enabled() -> bool {
    let value = reg::get(RUN, &identity::names().name).ok().flatten();
    let value = value.and_then(|v| v.as_text());
    let starts = value.as_deref().and_then(run::program);
    starts.is_some_and(|p| me().is_ok_and(|me| run::same_path(p, &me)))
}

/// Windows' own switch for HushMic is off: it does not start it, whatever
/// the value says.
pub fn blocked() -> bool {
    let kept = reg::get(SWITCHES, &identity::names().name).ok().flatten();
    run::switched_off(kept.as_ref().map(|v| v.bytes.as_slice()))
}

fn write(me: &str) -> io::Result<()> {
    Key::create(RUN, true)?.set(&identity::names().name, &Value::text(&run::command(me)))
}

fn me() -> io::Result<String> {
    Ok(std::env::current_exe()?.to_string_lossy().into_owned())
}

fn origin(me: &str) -> Origin {
    if registration::is_installed(me) {
        Origin::Installed
    } else if Path::new(me).with_file_name("models").is_dir() {
        Origin::Portable
    } else {
        Origin::Tree
    }
}
