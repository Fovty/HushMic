// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! HushMic on Windows: the backend and what the main loop decides for it; the
//! desktop (the thread that hears what Windows tells its programs, the tray
//! icon, notifications, global shortcuts, the theme, starting at sign-in, the
//! session's end, dialogs); and what `hushmic.exe` runs besides the app.
//!
//! What only thinks is compiled for the tests on every system.

pub mod alarm;
#[cfg(windows)]
pub mod autostart;
pub mod child;
pub mod cli;
pub mod crash;
#[cfg(windows)]
pub mod dialogs;
pub mod doctor;
#[cfg(windows)]
pub mod driver;
#[cfg(test)]
mod fake;
pub mod faults;
#[cfg(windows)]
pub mod front;
pub mod icon;
pub mod identity;
pub mod keeper;
pub mod known;
#[cfg(windows)]
pub(crate) mod layout;
pub mod live;
pub mod log;
#[cfg(windows)]
mod menu;
pub mod moved;
#[cfg(windows)]
pub mod notify;
pub mod path;
#[cfg(windows)]
pub mod reg;
#[cfg(windows)]
pub mod registration;
pub mod run;
pub mod setup;
#[cfg(windows)]
pub mod shell;
#[cfg(windows)]
pub mod shortcuts;
#[cfg(windows)]
pub mod sta;
#[cfg(windows)]
pub mod start_menu;
#[cfg(windows)]
pub mod taskbar;
pub mod toast;
pub mod ways;

/// Where the logs and the crash notes of all of HushMic's processes are.
pub fn logs() -> std::path::PathBuf {
    crate::dirs::state().join("logs")
}

/// The very first thing in every process of ours. `hushmic.exe` lies where
/// every program of the user can write, so no DLL beside it or in the
/// current folder is ever loaded, only Windows' own. (For those the program
/// is linked with, `.cargo/config.toml` sees to the same.)
#[cfg(windows)]
pub fn only_windows_own_libraries() {
    use windows_sys::Win32::System::LibraryLoader::{
        SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    // SAFETY: a plain call about this process.
    if unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) } == 0 {
        eprintln!(
            "hushmic: SetDefaultDllDirectories: {}",
            std::io::Error::last_os_error()
        );
    }
    #[cfg(any(debug_assertions, feature = "test-seams"))]
    and_those_of_a_test();
}

/// A computer without a graphics driver shows the window only with an OpenGL
/// that somebody brings along: the tests say in `HUSHMIC_TEST_DLLS` in which
/// folder it is. Never in a release build.
#[cfg(all(windows, any(debug_assertions, feature = "test-seams")))]
fn and_those_of_a_test() {
    use windows_sys::Win32::System::LibraryLoader::{
        AddDllDirectory, SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
        LOAD_LIBRARY_SEARCH_USER_DIRS,
    };
    let Some(folder) = std::env::var_os("HUSHMIC_TEST_DLLS") else {
        return;
    };
    let folder = crate::sys::wide(folder);
    // SAFETY: a text with its end, and a plain call about this process.
    unsafe {
        AddDllDirectory(folder.as_ptr());
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS);
    }
}

/// The words that make this program something else than the app: not in the
/// help, only for its own processes and its setup. Returns the exit code;
/// None: it is the app.
#[cfg(windows)]
pub fn hidden_verb(args: &[String]) -> Option<i32> {
    let rest = args.get(1..).unwrap_or_default();
    Some(match args.first()?.as_str() {
        "live-engine" => {
            crash::watch("sound process", true, logs());
            hushmic_live::win::process::run()
        }
        "driver" => driver::run(rest),
        "shell-integration" => registration::run(rest),
        _ => return None,
    })
}
