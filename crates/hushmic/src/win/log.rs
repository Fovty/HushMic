// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What HushMic prints while it runs, in the state folder's
//! `logs\hushmic.log`: started from the Start menu or at sign-in it has no
//! console, and Windows keeps nothing like a journal.
//!
//! The lines go straight into the file, so none is lost when the process
//! ends right after one. They carry no time; the main loop's tick writes one
//! below what was new.

use super::crash::utc;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A log this large becomes the old one, and a new one begins.
const LIMIT: u64 = 1024 * 1024;

/// The log of the app itself.
pub fn file(logs: &Path) -> PathBuf {
    logs.join("hushmic.log")
}

/// What was in it before the last new beginning.
fn old(logs: &Path) -> PathBuf {
    logs.join("hushmic.old.log")
}

pub struct Log {
    logs: PathBuf,
    file: File,
    /// Its size at the last time written into it.
    timed: u64,
}

impl Log {
    /// Goes on where the last run ended. `what`: what HushMic does now.
    pub fn open(logs: &Path, what: &str) -> io::Result<Log> {
        std::fs::create_dir_all(logs)?;
        let mut log = Log {
            logs: logs.to_path_buf(),
            file: File::options().create(true).append(true).open(file(logs))?,
            timed: 0,
        };
        let head = format!("== HushMic {} {what}", env!("CARGO_PKG_VERSION"));
        writeln!(log.file, "{head}, {}", utc(SystemTime::now()))?;
        log.timed = log.size();
        Ok(log)
    }

    fn size(&self) -> u64 {
        self.file.metadata().map_or(0, |m| m.len())
    }

    /// Every few seconds: the time, if something was written since the last
    /// one. True: a new file began, which `self` writes to now.
    pub fn tick(&mut self) -> bool {
        let size = self.size();
        if size == self.timed {
            return false;
        }
        let _ = writeln!(self.file, "-- {}", utc(SystemTime::now()));
        self.timed = self.size();
        if size < LIMIT {
            return false;
        }
        // Whoever still writes to the old one (a window of ours) can.
        let renewed = std::fs::rename(file(&self.logs), old(&self.logs)).and_then(|()| {
            File::options()
                .create(true)
                .append(true)
                .open(file(&self.logs))
        });
        match renewed {
            Ok(f) => {
                self.file = f;
                self.timed = 0;
                true
            }
            // It grows on; the next tick tries again.
            Err(_) => false,
        }
    }
}

/// The last `n` lines there are, also from before the last new beginning.
pub fn tail(logs: &Path, n: usize) -> Option<String> {
    let read = |p: PathBuf| std::fs::read(p).ok();
    let now = read(file(logs))?;
    let now = String::from_utf8_lossy(&now);
    let lines = now.lines().count();
    let before = (lines < n).then(|| read(old(logs))).flatten();
    let before = before.unwrap_or_default();
    let all = String::from_utf8_lossy(&before) + now;
    Some(crate::diagnostics::tail(&all, n))
}

/// Everything this process and the ones it starts print from now on goes to
/// the log, unless somebody reads it: a terminal, a test.
#[cfg(windows)]
pub fn begin(logs: &Path) -> Printed {
    let mut printed = Printed {
        logs: logs.to_path_buf(),
        log: None,
    };
    if !somebody_reads() {
        printed.take_over("starts");
    }
    printed
}

#[cfg(windows)]
pub struct Printed {
    logs: PathBuf,
    /// None: somebody reads it.
    log: Option<Log>,
}

#[cfg(windows)]
impl Printed {
    fn take_over(&mut self, what: &str) {
        let log = Log::open(&self.logs, what).ok();
        self.log = log.filter(|log| print_to(log).is_some());
    }

    pub fn tick(&mut self) {
        match &mut self.log {
            Some(log) => {
                if log.tick() {
                    print_to(log);
                }
            }
            None if hushmic_live::print::lost() => {
                self.take_over("goes on; nobody reads any more what it prints");
            }
            None => {}
        }
    }
}

#[cfg(windows)]
fn somebody_reads() -> bool {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{GetFileType, FILE_TYPE_UNKNOWN};
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE};
    // SAFETY: plain calls; a handle that is none is an answer too.
    unsafe {
        let h = GetStdHandle(STD_ERROR_HANDLE);
        !h.is_null() && h != INVALID_HANDLE_VALUE && GetFileType(h) != FILE_TYPE_UNKNOWN
    }
}

/// The handle is this process's own and stays open for its life: another
/// thread may be printing.
#[cfg(windows)]
fn print_to(log: &Log) -> Option<()> {
    use std::os::windows::io::IntoRawHandle;
    use windows_sys::Win32::System::Console::{SetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
    let mine = log.file.try_clone().ok()?.into_raw_handle();
    // SAFETY: an open handle that nobody closes.
    let ok = unsafe {
        SetStdHandle(STD_OUTPUT_HANDLE, mine) != 0 && SetStdHandle(STD_ERROR_HANDLE, mine) != 0
    };
    ok.then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hm-log-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn text(logs: &Path) -> Vec<String> {
        let text = std::fs::read_to_string(file(logs)).unwrap();
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn the_time_stands_below_what_was_new() {
        let logs = folder("time");
        let mut log = Log::open(&logs, "starts").unwrap();
        // Another handle on the same file, as the one the process prints to.
        let mut printed = log.file.try_clone().unwrap();
        assert!(!log.tick());
        assert_eq!(text(&logs).len(), 1, "nothing new, no time");
        writeln!(printed, "[hushmic] the sound process ended").unwrap();
        assert!(!log.tick());
        assert!(!log.tick());
        let lines = text(&logs);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[0].starts_with("== HushMic ") && lines[0].contains(" starts, 2"));
        assert_eq!(lines[1], "[hushmic] the sound process ended");
        assert!(lines[2].starts_with("-- 2") && lines[2].ends_with('Z'));

        // The next run goes on in the same file.
        drop((log, printed));
        let _next = Log::open(&logs, "starts").unwrap();
        assert_eq!(text(&logs).len(), 4);
        assert_eq!(tail(&logs, 2).unwrap().lines().count(), 2);
        std::fs::remove_dir_all(&logs).unwrap();
    }

    #[test]
    fn it_does_not_grow_for_ever() {
        let logs = folder("limit");
        assert_eq!(tail(&logs, 5), None, "no log yet");
        let mut log = Log::open(&logs, "starts").unwrap();
        let mut printed = log.file.try_clone().unwrap();
        let much = "x".repeat(99) + "\n";
        for _ in 0..LIMIT / 100 + 1 {
            printed.write_all(much.as_bytes()).unwrap();
        }
        assert!(log.tick());
        assert!(std::fs::metadata(old(&logs)).unwrap().len() >= LIMIT);
        assert_eq!(std::fs::metadata(file(&logs)).unwrap().len(), 0);
        // One that still has the old file can write to it.
        printed.write_all(b"late\n").unwrap();
        writeln!(log.file, "first").unwrap();
        assert!(!log.tick());
        // The end of the old one is still read with it.
        let last = tail(&logs, 4).unwrap();
        let last: Vec<&str> = last.lines().collect();
        assert_eq!(&last[1..3], ["late", "first"], "{last:?}");
        std::fs::remove_dir_all(&logs).unwrap();
    }
}
