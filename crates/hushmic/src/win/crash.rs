// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Crash notes: when HushMic or its sound process breaks, a small text file
//! in the state folder's `logs` says where. Nobody sees what a program
//! without a console prints, and Windows' own reports hold a memory dump and
//! no message. `--doctor` names the newest.

use std::any::Any;
use std::backtrace::Backtrace;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The oldest ones go.
const KEPT: usize = 10;
const START: &str = "crash-";
const END: &str = ".txt";

/// From now on a panic of this process leaves a note. `who`: "app", "sound
/// process", "window". `any`: whichever thread it is ends the process, not
/// only the main one.
pub fn watch(who: &'static str, any: bool, logs: PathBuf) {
    let next = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("without a name");
        let what = match any || name == "main" {
            true => format!("the {who} ended unexpectedly"),
            false => format!("a part of the {who} broke off, the rest goes on"),
        };
        let text = format!(
            "thread: {name}\nwhere: {}\nwhat: {}\n{}backtrace:\n{:#}\n",
            info.location().map_or("unknown".into(), |l| l.to_string()),
            message(info.payload()),
            loaded_at(),
            Backtrace::force_capture(),
        );
        if let Err(e) = note(&logs, &what, &text) {
            eprintln!("hushmic: no crash note: {e}");
        }
        // Prints it. (Where the window lost its display, it ends the
        // process.)
        next(info);
    }));
}

/// What a panic says.
pub fn message(p: &(dyn Any + Send)) -> &str {
    p.downcast_ref::<&str>()
        .copied()
        .or_else(|| p.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("no message")
}

/// The addresses in the backtrace of a release build mean something only
/// with the address the program was loaded at.
#[cfg(windows)]
fn loaded_at() -> String {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    // SAFETY: null asks for the program itself, which stays loaded.
    let at = unsafe { GetModuleHandleW(std::ptr::null()) };
    format!("loaded at: {at:p}\n")
}

#[cfg(not(windows))]
fn loaded_at() -> String {
    String::new()
}

/// Writes a note, with what happened in its first line, and lets the oldest
/// go.
pub fn note(logs: &Path, what: &str, text: &str) -> io::Result<PathBuf> {
    std::fs::create_dir_all(logs)?;
    let now = utc(SystemTime::now());
    let head = format!(
        "HushMic {}: {what}\nwhen: {now}\n",
        env!("CARGO_PKG_VERSION")
    );
    // Colons are not allowed in a name; the number keeps two apart that
    // break in the same second.
    let name = |n: u32| {
        let time = now.replace(':', "-");
        logs.join(format!("{START}{time}-{n:05}{END}"))
    };
    let mut n = std::process::id();
    let file = loop {
        let file = name(n);
        match std::fs::File::create_new(&file) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
            Ok(mut f) => {
                use std::io::Write;
                f.write_all((head + text).as_bytes())?;
                break file;
            }
        }
    };
    let all = notes(logs);
    for old in all.iter().rev().skip(KEPT) {
        let _ = std::fs::remove_file(old);
    }
    Ok(file)
}

/// All there are, the oldest first.
fn notes(logs: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(logs)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with(START) && name.ends_with(END)
        })
        .collect();
    // Their names begin with the time.
    all.sort();
    all
}

/// The newest one.
pub fn newest(logs: &Path) -> Option<PathBuf> {
    notes(logs).pop()
}

/// `2027-01-01T00:00:00Z`.
pub fn utc(t: SystemTime) -> String {
    let s = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (days, s) = (s / 86_400, s % 86_400);
    // Days since the first of March of the year 0, in eras of 400 years,
    // so that a leap day is the last of its year.
    let z = days + 719_468;
    let (era, day) = (z / 146_097, z % 146_097);
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + u64::from(month <= 2);
    let (h, m, s) = (s / 3_600, s / 60 % 60, s % 60);
    format!("{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hm-crash-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_panic_leaves_a_note_with_what_is_needed() {
        let logs = folder("panic");
        let hook = std::panic::take_hook();
        // One after the other: the hook is the whole process's.
        let noted = |who, any, name: &str| {
            watch(who, any, logs.clone());
            let broken = std::thread::Builder::new()
                .name(name.into())
                .spawn(|| panic!("no {} left", "sound"))
                .unwrap()
                .join()
                .unwrap_err();
            let _ = std::panic::take_hook();
            assert_eq!(message(&*broken), "no sound left");
            // (Other tests may panic on purpose meanwhile.)
            let mut texts = notes(&logs)
                .into_iter()
                .map(|f| std::fs::read_to_string(f).unwrap());
            let mine = format!("thread: {name}\n");
            texts.find(|t| t.contains(&mine)).unwrap()
        };
        let version = env!("CARGO_PKG_VERSION");
        let text = noted("sound process", true, "some-thread");
        let head = format!("HushMic {version}: the sound process ended unexpectedly\nwhen: 2");
        assert!(text.starts_with(&head), "{text}");
        let of_the_app = noted("app", false, "main");
        let head = format!("HushMic {version}: the app ended unexpectedly\nwhen: 2");
        assert!(of_the_app.starts_with(&head), "{of_the_app}");
        // The app lives on without one of its other threads.
        let of_a_part = noted("app", false, "a-part");
        let head = format!("HushMic {version}: a part of the app broke off, the rest goes on\n");
        assert!(of_a_part.starts_with(&head), "{of_a_part}");
        std::panic::set_hook(hook);
        assert!(text.contains("\nwhat: no sound left\n"), "{text}");
        assert!(text.contains("crash.rs:"), "{text}");
        assert!(text.contains("\nbacktrace:\n"), "{text}");
        std::fs::remove_dir_all(&logs).unwrap();
    }

    #[test]
    fn only_the_newest_ten_are_kept() {
        let logs = folder("ten");
        assert_eq!(newest(&logs), None);
        std::fs::create_dir_all(&logs).unwrap();
        for day in 1..=12 {
            std::fs::write(
                logs.join(format!("crash-2020-01-{day:02}T00-00-00Z-1.txt")),
                "old",
            )
            .unwrap();
        }
        std::fs::write(logs.join("hushmic.log"), "").unwrap();
        // Many in one second, by one process.
        let mine: Vec<PathBuf> = (0..3)
            .map(|i| note(&logs, "it broke", &format!("what: {i}\n")).unwrap())
            .collect();
        let all = notes(&logs);
        assert_eq!(all.len(), KEPT);
        assert!(all[0].ends_with("crash-2020-01-06T00-00-00Z-1.txt"));
        assert!(mine.iter().all(|m| all.contains(m)));
        assert_eq!(newest(&logs), all.last().cloned());
        assert!(logs.join("hushmic.log").exists());
        std::fs::remove_dir_all(&logs).unwrap();
    }

    #[test]
    fn the_time_is_right_on_days_that_are_special() {
        for (s, text) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_400, "2000-02-29T00:00:00Z"),
            (951_868_799, "2000-02-29T23:59:59Z"),
            (951_868_800, "2000-03-01T00:00:00Z"),
            (1_798_761_599, "2026-12-31T23:59:59Z"),
            (1_798_761_600, "2027-01-01T00:00:00Z"),
            (4_107_542_400, "2100-03-01T00:00:00Z"),
        ] {
            assert_eq!(utc(UNIX_EPOCH + Duration::from_secs(s)), text);
        }
    }
}
