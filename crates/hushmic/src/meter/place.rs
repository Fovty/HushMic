// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Where the engine's shared files are on Linux: on a file system that is
//! kept in memory, or nowhere.

use super::sweep;
use crate::sys;
use std::path::{Path, PathBuf};

/// The directory the meter files, control files and tap requests live in.
/// The plugin's DSP worker writes the meter (and the tap) every hop and its
/// audio thread reads the control file every cycle: a page fault on a
/// disk-backed mapping under memory pressure would stall them. So: the
/// per-user runtime dir when it is memory-backed (logind makes it tmpfs;
/// inside Flatpak the sandbox's /run/user/<uid> is tmpfs too), else a
/// private directory in /dev/shm, else none: no meter, no Mic check tap, no
/// control file (mode and strength go to the ports, as in other hosts).
/// Memory-backed only rules out writeback and stable-page waits: tmpfs pages
/// can still be swapped out, so the audio thread's guarantee comes from the
/// reader's best-effort mlock of the control page, not from this choice.
/// Chosen once per process; a fallback is logged once.
pub fn dir() -> Option<PathBuf> {
    static CHOSEN: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    CHOSEN
        .get_or_init(|| {
            let runtime = runtime_base();
            match choose(
                runtime.as_deref(),
                Path::new(SHM),
                sys::uid(),
                &on_memory_fs,
            ) {
                Choice::Runtime(d) => Some(d),
                Choice::Shm(d) => {
                    eprintln!(
                        "[hushmic] XDG_RUNTIME_DIR is not memory-backed; the engine meter and \
                         control files live in {}",
                        d.display()
                    );
                    Some(d)
                }
                Choice::Off(why) => {
                    eprintln!(
                        "[hushmic] no memory-backed directory for the engine meter and control \
                         file ({why}): the level meter and Mic check's tap are off, mode and \
                         strength go through PipeWire"
                    );
                    None
                }
            }
        })
        .clone()
}

/// [`dir`] for the runtime dir `runtime`, not cached and not logged: what a
/// daemon started with it uses (tests).
pub fn dir_for(runtime: Option<&Path>) -> Option<PathBuf> {
    match choose(runtime, Path::new(SHM), sys::uid(), &on_memory_fs) {
        Choice::Runtime(d) | Choice::Shm(d) => Some(d),
        Choice::Off(_) => None,
    }
}

/// The per-user runtime dir's `hushmic` directory, whatever backs it:
/// where Mic check keeps its files (not mapped by the audio path).
pub fn runtime_dir() -> Option<PathBuf> {
    runtime_base().map(|b| b.join("hushmic"))
}

fn runtime_base() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty())?;
    let base = PathBuf::from(base);
    base.is_dir().then_some(base)
}

const SHM: &str = "/dev/shm";

#[derive(Debug, PartialEq)]
enum Choice {
    Runtime(PathBuf),
    Shm(PathBuf),
    Off(String),
}

/// See [`dir`]. `memory` tells a memory-backed file system.
fn choose(runtime: Option<&Path>, shm: &Path, uid: u32, memory: &dyn Fn(&Path) -> bool) -> Choice {
    if let Some(r) = runtime.filter(|r| memory(r)) {
        return Choice::Runtime(r.join("hushmic"));
    }
    if !(shm.is_dir() && memory(shm)) {
        return Choice::Off(match runtime {
            Some(_) => "the runtime dir is disk-backed and there is no /dev/shm".into(),
            None => "no runtime dir and no /dev/shm".into(),
        });
    }
    // One per runtime dir: two daemons of one user with different runtime
    // dirs (a container, a test) must not share chain files.
    let name = match runtime {
        Some(r) => {
            format!("hushmic-{uid}-{:016x}", fnv1a(sys::path_bytes(r)))
        }
        None => format!("hushmic-{uid}"),
    };
    let d = shm.join(name);
    match private_dir(&d, uid) {
        Ok(()) => Choice::Shm(d),
        Err(e) => Choice::Off(format!("{}: {e}", d.display())),
    }
}

/// `d` exists as a directory of ours that nobody else may enter (made here
/// if missing). /dev/shm is world-writable: a name someone else made first,
/// a symlink, or a looser mode is refused, never repaired.
fn private_dir(d: &Path, uid: u32) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    if let Err(e) = std::fs::DirBuilder::new().mode(0o700).create(d) {
        if e.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(e);
        }
    }
    let m = std::fs::symlink_metadata(d)?;
    if !m.file_type().is_dir() {
        return Err(std::io::Error::other("not a directory"));
    }
    if m.uid() != uid {
        return Err(std::io::Error::other(format!("owned by uid {}", m.uid())));
    }
    if m.mode() & 0o077 != 0 {
        return Err(std::io::Error::other(format!(
            "mode {:o}",
            m.mode() & 0o777
        )));
    }
    Ok(())
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// `path` is on a file system kept in memory (tmpfs, ramfs).
fn on_memory_fs(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: a valid C string and an out-pointer to a zeroed statfs.
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return false;
    }
    // linux/magic.h; libc has no RAMFS_MAGIC.
    const RAMFS_MAGIC: u32 = 0x8584_58f6;
    st.f_type == libc::TMPFS_MAGIC || st.f_type as u32 == RAMFS_MAGIC
}

/// At quit, with the chain gone: the private /dev/shm directory goes too
/// when nothing of anyone's is left in it. The runtime dir's `hushmic`
/// stays: Mic check keeps files there and logind empties it at logout.
pub fn leave() {
    if let Some(d) = dir().filter(|d| d.starts_with(SHM)) {
        sweep(&d);
        let _ = std::fs::remove_dir(&d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_files_live_only_on_a_memory_backed_file_system() {
        use std::os::unix::fs::PermissionsExt;
        let me = sys::uid();
        let base = hushmic_shm::test_dir_base()
            .join(format!("hushmic-meter-choose-{me}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let runtime = base.join("run");
        let shm = base.join("shm");
        std::fs::create_dir_all(&runtime).unwrap();
        std::fs::create_dir_all(&shm).unwrap();
        let only =
            |memory: &'static [&'static str]| move |p: &Path| memory.iter().any(|m| p.ends_with(m));
        // A memory-backed runtime dir: as before.
        assert_eq!(
            choose(Some(&runtime), &shm, me, &only(&["run", "shm"])),
            Choice::Runtime(runtime.join("hushmic"))
        );
        // A disk-backed one: a private directory in /dev/shm, one per
        // runtime dir, made 0700 and reused.
        let fallback = match choose(Some(&runtime), &shm, me, &only(&["shm"])) {
            Choice::Shm(d) => d,
            other => panic!("{other:?}"),
        };
        assert!(fallback.starts_with(&shm));
        let mode = std::fs::metadata(&fallback).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        assert_eq!(
            choose(Some(&runtime), &shm, me, &only(&["shm"])),
            Choice::Shm(fallback.clone())
        );
        let other_runtime = base.join("run2");
        std::fs::create_dir_all(&other_runtime).unwrap();
        assert_ne!(
            choose(Some(&other_runtime), &shm, me, &only(&["shm"])),
            Choice::Shm(fallback.clone()),
            "another runtime dir, another directory"
        );
        assert_eq!(
            choose(None, &shm, me, &only(&["shm"])),
            Choice::Shm(shm.join(format!("hushmic-{me}")))
        );
        // Someone loosened it, or put something else under the name: off,
        // never repaired or followed.
        std::fs::set_permissions(&fallback, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(
            choose(Some(&runtime), &shm, me, &only(&["shm"])),
            Choice::Off(_)
        ));
        assert_eq!(
            std::fs::metadata(&fallback).unwrap().permissions().mode() & 0o777,
            0o755,
            "not repaired"
        );
        std::fs::remove_dir(&fallback).unwrap();
        std::os::unix::fs::symlink(&runtime, &fallback).unwrap();
        assert!(matches!(
            choose(Some(&runtime), &shm, me, &only(&["shm"])),
            Choice::Off(_)
        ));
        std::fs::remove_file(&fallback).unwrap();
        // Another user's: off.
        assert!(matches!(
            choose(Some(&runtime), &shm, me + 1, &only(&["shm"])),
            Choice::Off(_)
        ));
        // Nothing memory-backed: off.
        assert!(matches!(
            choose(Some(&runtime), &shm, me, &only(&[])),
            Choice::Off(_)
        ));
        assert!(matches!(
            choose(Some(&runtime), &base.join("absent"), me, &only(&["absent"])),
            Choice::Off(_)
        ));
        // The real check: procfs is not memory-backed storage.
        assert!(!on_memory_fs(Path::new("/proc")));
        let _ = std::fs::remove_dir_all(&base);
    }
}
