// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Crash-safe small-file writes.

use std::io::Write;
use std::path::Path;

/// Write `contents` to `path` such that a crash can never leave a truncated
/// file: write a sibling temp file, fsync it, then rename over the target.
///
/// The classic zero-length-file-after-power-cut happens because plain
/// `fs::write` is open(TRUNC)+write — the truncation hits the journal while
/// the data is still in the page cache (observed live: a hard reset right
/// after toggling "Start on login" left a 0-byte hushmic.desktop, so nothing
/// autostarted). The fsync before the rename matters: without it the rename
/// can become durable before the data, reintroducing the empty-file window.
///
/// Deliberately no fsync on the parent directory: if the rename itself is
/// lost to a crash, the previous file survives untouched — stale-but-intact
/// beats empty.
pub fn atomic_write(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    write_renamed(path, contents, true)
}

/// Replace `path` with `contents` by a rename, without the fsync: for
/// state where a write lost to a crash costs nothing worth the disk
/// flush, but a half-written file would still be wrong.
pub fn replace(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    write_renamed(path, contents, false)
}

fn write_renamed(path: &Path, contents: &[u8], sync: bool) -> std::io::Result<()> {
    if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d)?;
    }
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .ok_or_else(|| std::io::Error::other("atomic_write: path has no file name"))?;
    name.push(".tmp");
    let tmp = path.with_file_name(&name);
    let write = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(contents)?;
        if sync {
            f.sync_all()?;
        }
        Ok(())
    })();
    if let Err(e) = write {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    patiently(|| std::fs::rename(&tmp, path)).inspect_err(|_| {
        #[cfg(windows)]
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Does `f` to a file; on Windows again and again for up to a second while
/// another program keeps the file to itself. A virus scanner or a backup
/// may, for some milliseconds.
#[cfg(windows)]
pub fn patiently<T>(f: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    within(std::time::Duration::from_secs(1), f)
}

/// [`patiently`] for ten seconds: for the settings, whose loss is worse than
/// a late start.
#[cfg(windows)]
pub fn very_patiently<T>(f: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    within(std::time::Duration::from_secs(10), f)
}

#[cfg(windows)]
fn within<T>(
    limit: std::time::Duration,
    mut f: impl FnMut() -> std::io::Result<T>,
) -> std::io::Result<T> {
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
    let taken = |e: &std::io::Error| {
        // A file cannot be renamed over one that is open: that is "denied".
        let code = e.raw_os_error().map(|c| c as u32);
        matches!(code, Some(ERROR_SHARING_VIOLATION | ERROR_ACCESS_DENIED))
    };
    let end = Instant::now() + limit;
    loop {
        match f() {
            Err(e) if taken(&e) && Instant::now() < end => {
                std::thread::sleep(Duration::from_millis(20));
            }
            done => return done,
        }
    }
}

#[cfg(unix)]
pub fn patiently<T>(f: impl FnOnce() -> std::io::Result<T>) -> std::io::Result<T> {
    f()
}

#[cfg(unix)]
pub fn very_patiently<T>(f: impl FnOnce() -> std::io::Result<T>) -> std::io::Result<T> {
    f()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_overwrites_without_leftovers() {
        let dir = std::env::temp_dir().join(format!("hushmic-fsutil-{}", std::process::id()));
        let p = dir.join("sub").join("file.desktop");
        atomic_write(&p, b"first").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"first");
        atomic_write(&p, b"second, longer content").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"second, longer content");
        // No temp file may survive a successful write.
        let names: Vec<_> = std::fs::read_dir(p.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("file.desktop")]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Another program has the file open, and then lets go of it.
    #[cfg(windows)]
    #[test]
    fn a_file_that_is_taken_is_waited_for() {
        use std::os::windows::fs::OpenOptionsExt;
        use std::time::Duration;
        let dir = std::env::temp_dir().join(format!("hushmic-fsutil-w-{}", std::process::id()));
        let p = dir.join("config.toml");
        atomic_write(&p, b"first").unwrap();
        let take = || {
            let alone = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&p);
            let alone = alone.unwrap();
            assert!(std::fs::read(&p).is_err(), "it is taken");
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(150));
                drop(alone);
            })
        };
        let other = take();
        assert_eq!(patiently(|| std::fs::read(&p)).unwrap(), b"first");
        other.join().unwrap();
        let other = take();
        atomic_write(&p, b"second").unwrap();
        other.join().unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"second");
        // One that is not let go of: it says so, and leaves nothing behind.
        let alone = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&p);
        assert!(atomic_write(&p, b"third").is_err());
        drop(alone);
        assert_eq!(std::fs::read(&p).unwrap(), b"second");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        assert!(patiently(|| std::fs::read(dir.join("none"))).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rejects_pathless_target() {
        assert!(atomic_write(Path::new("/"), b"x").is_err());
        assert!(replace(Path::new("/"), b"x").is_err());
    }
}
