// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! See `shell-lab.rs`.

mod app;
mod files;
mod installed;
mod keys;
mod looks;
mod screen;
mod toasts;
mod tray;
mod window;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

static FAILED: AtomicU32 = AtomicU32::new(0);
static SHOTS: OnceLock<PathBuf> = OnceLock::new();

/// Say how it went.
pub fn check(what: &str, ok: bool) -> bool {
    println!("{}  {what}", if ok { "ok  " } else { "FAIL" });
    if !ok {
        FAILED.fetch_add(1, Ordering::Relaxed);
    }
    ok
}

/// Wait until `holds`, 10 s at most; how long it took.
pub fn until(what: &str, holds: impl FnMut() -> bool) -> Duration {
    within(10, what, holds)
}

/// The same with `seconds` at most.
pub fn within(seconds: u64, what: &str, mut holds: impl FnMut() -> bool) -> Duration {
    let (start, longest) = (Instant::now(), Duration::from_secs(seconds));
    while !holds() && start.elapsed() < longest {
        std::thread::sleep(Duration::from_millis(10));
    }
    let took = start.elapsed();
    check(
        &format!("{what} (after {} ms)", took.as_millis()),
        took < longest,
    );
    took
}

pub fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// Where the picture `name` goes; None: none are wanted.
pub fn shot(name: &str) -> Option<PathBuf> {
    SHOTS.get().map(|d| d.join(format!("{name}.png")))
}

/// The parts with the whole of HushMic take the `hushmic.exe` beside this
/// program, or the one `SHELL_LAB_APP` names.
pub fn the_program() -> PathBuf {
    let me = std::env::current_exe().expect("the lab's own path");
    let beside = || me.with_file_name("hushmic.exe");
    std::env::var_os("SHELL_LAB_APP").map_or_else(beside, PathBuf::from)
}

const PARTS: [(&str, fn()); 11] = [
    ("icon", tray::icon),
    ("menu", tray::menu),
    ("explorer", tray::explorer),
    ("theme", tray::theme),
    ("looks", looks::all),
    ("keys", keys::all),
    ("toasts", toasts::all),
    ("dialogs", files::dialogs),
    ("reveal", files::reveal),
    ("settings", files::settings),
    ("raise", files::raise),
];

/// Not among `all`: they need something from outside, or are the other half
/// of a part.
const MORE: [(&str, fn()); 17] = [
    ("app", app::all),
    ("away", keys::away),
    ("closed", keys::closed),
    ("contrast", looks::contrast),
    ("installed", installed::all),
    ("link", files::link),
    ("looks-now", looks::now),
    ("over-stronger", keys::over_stronger),
    ("stronger", keys::stronger),
    ("there", tray::there),
    ("toast-and-die", toasts::and_die),
    ("toast-and-quit", toasts::and_quit),
    ("toast-off-and-quit", toasts::off_and_quit),
    ("toasts-nowhere", toasts::nowhere),
    ("windows", screen::list),
    ("window", files::plain),
    ("window-hangs", files::hangs),
];

pub fn main() {
    let mut wanted: Vec<String> = std::env::args().skip(1).collect();
    if let Some(i) = wanted.iter().position(|w| w.contains('\\')) {
        let dir = PathBuf::from(wanted.remove(i));
        std::fs::create_dir_all(&dir).expect("a folder for the pictures");
        let _ = SHOTS.set(dir);
    }
    let all = wanted.iter().any(|w| w == "all");
    let every = || PARTS.iter().chain(&MORE);
    let known = |w: &String| w == "all" || every().any(|(name, _)| name == w);
    if wanted.is_empty() || !wanted.iter().all(known) {
        let names: Vec<&str> = every().map(|(name, _)| *name).collect();
        eprintln!("shell-lab [FOLDER] all|{}", names.join("|"));
        std::process::exit(2);
    }
    // Real pixels, for the mouse and the pictures.
    // SAFETY: a plain call, before the first window.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    hushmic::win::identity::set_for_this_process();
    for (i, (name, run)) in every().enumerate() {
        if (all && i < PARTS.len()) || wanted.iter().any(|w| w == name) {
            println!("--- {name}");
            run();
        }
    }
    let failed = FAILED.load(Ordering::Relaxed);
    println!("--- {failed} failed");
    std::process::exit(i32::from(failed != 0));
}
