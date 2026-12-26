// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! [`super`] on Linux.

use super::{End, Lock};
use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicI32, Ordering};

pub use std::os::unix::fs::FileExt;

// --- processes ----------------------------------------------------------------

/// Start `c` bound to this thread (PR_SET_PDEATHSIG): it ends as `end` says
/// when the thread does, so also when this process is killed.
pub fn spawn_bound(c: &mut Command, end: End) -> io::Result<Child> {
    let signal = match end {
        End::Asked => libc::SIGTERM,
        End::Killed => libc::SIGKILL,
    } as libc::c_ulong;
    // SAFETY: prctl is async-signal-safe; nothing else runs in the hook.
    unsafe {
        c.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, signal) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    c.spawn()
}

/// `c` will run in a session of its own: it outlives this process and its
/// terminal.
pub fn detach(c: &mut Command) {
    // SAFETY: one plain syscall between fork and exec.
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
}

/// Ask a child to end (SIGTERM).
pub fn ask_to_end(child: &Child) {
    // SAFETY: a signal to our own child, not yet reaped.
    unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
}

/// [`ask_to_end`] by pid, for a child another thread owns. The caller
/// knows it is not reaped yet.
pub fn ask_pid_to_end(pid: u32) {
    // SAFETY: kill(2) on an unreaped child.
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
}

/// Stop a child where it is (SIGSTOP), or let it go on.
pub fn hold(child: &Child, on: bool) {
    let sig = if on { libc::SIGSTOP } else { libc::SIGCONT };
    // SAFETY: a signal to our own child, not yet reaped.
    unsafe { libc::kill(child.id() as libc::pid_t, sig) };
}

/// End this process without running anything more: no atexit handlers, no
/// destructors.
pub fn exit_at_once(code: i32) -> ! {
    // SAFETY: _exit(2) has no preconditions.
    unsafe { libc::_exit(code) }
}

// --- being told to end ----------------------------------------------------------

/// Written to when a signal asks this process to end.
static SHUTDOWN_FD: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_term_signal(_sig: libc::c_int) {
    // signal-safety(7): write(2) may set errno (e.g. EPIPE once the watcher
    // thread has closed the read end); save/restore it so a signal landing
    // between a syscall and the interrupted thread's errno read can't corrupt
    // that thread's error reporting.
    unsafe {
        let saved_errno = *libc::__errno_location();
        let fd = SHUTDOWN_FD.load(Ordering::Relaxed);
        if fd >= 0 {
            libc::write(fd, b"x".as_ptr().cast(), 1);
        }
        *libc::__errno_location() = saved_errno;
    }
}

/// From now on SIGTERM, SIGINT and SIGHUP (session logout, Ctrl+C, kill)
/// don't end the process: each makes a byte readable in the file this
/// returns (None if that could not be set up).
///
/// Without this they end the process before `Controller::drop` runs: the
/// previous default mic is never restored and the config key stays pointed
/// at the dying `hushmic_source`. The handler is async-signal-safe (a single
/// write(2) to a pre-created pipe).
pub fn end_requests() -> Option<File> {
    use std::os::unix::io::FromRawFd;
    let mut fds = [0i32; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        eprintln!(
            "hushmic: could not set up signal handling: {}",
            io::Error::last_os_error()
        );
        return None;
    }
    SHUTDOWN_FD.store(fds[1], Ordering::Relaxed);
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        // fn item -> pointer -> address (a direct fn-to-integer cast trips
        // clippy's function_casts_as_integer on newer toolchains)
        sa.sa_sigaction = on_term_signal as *const () as usize;
        libc::sigemptyset(&mut sa.sa_mask);
        sa.sa_flags = libc::SA_RESTART;
        for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::sigaction(sig, &sa, std::ptr::null_mut());
        }
    }
    Some(unsafe { File::from_raw_fd(fds[0]) })
}

// --- files --------------------------------------------------------------------

/// Lock `f` (flock). `Ok(false)`: someone else holds it (never with
/// [`Lock::Wait`]). It goes with the file, so also with a crash.
pub fn lock(f: &File, how: Lock) -> io::Result<bool> {
    let op = match how {
        Lock::Wait => libc::LOCK_EX,
        Lock::Try => libc::LOCK_EX | libc::LOCK_NB,
        Lock::Shared => libc::LOCK_SH | libc::LOCK_NB,
    };
    // SAFETY: flock on a descriptor `f` owns.
    if unsafe { libc::flock(f.as_raw_fd(), op) } == 0 {
        return Ok(true);
    }
    let e = io::Error::last_os_error();
    match e.raw_os_error() {
        Some(libc::EWOULDBLOCK) => Ok(false),
        _ => Err(e),
    }
}

/// `f` is still the file at `path` (not one that was removed or replaced
/// there since).
pub fn is_at(f: &File, path: &Path) -> io::Result<bool> {
    let mine = f.metadata()?;
    Ok(std::fs::metadata(path).is_ok_and(|m| m.dev() == mine.dev() && m.ino() == mine.ino()))
}

/// Rename, but never over an existing file (RENAME_NOREPLACE; a file
/// system without it gets a check first).
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let c = |p: &Path| {
        CString::new(p.as_os_str().as_bytes())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))
    };
    let (f, t) = (c(from)?, c(to)?);
    // SAFETY: two valid C strings; AT_FDCWD for relative paths.
    let r = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            f.as_ptr(),
            libc::AT_FDCWD,
            t.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if r == 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    match e.raw_os_error() {
        Some(libc::EINVAL) | Some(libc::ENOSYS) => {
            if to.symlink_metadata().is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            std::fs::rename(from, to)
        }
        _ => Err(e),
    }
}

/// Free bytes for an unprivileged writer on the filesystem holding `dir`.
pub fn free_bytes(dir: &Path) -> io::Result<u64> {
    let c = CString::new(dir.as_os_str().as_bytes())
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let mut st = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: a valid C string and an out-pointer to a zeroed statvfs.
    if unsafe { libc::statvfs(c.as_ptr(), st.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: statvfs succeeded, the struct is filled.
    let st = unsafe { st.assume_init() };
    #[allow(clippy::unnecessary_cast)] // u32 on some targets
    Ok(st.f_bavail as u64 * st.f_frsize as u64)
}

/// The disk (or the user's share of it) is full.
pub fn is_disk_full(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(libc::ENOSPC) | Some(libc::EDQUOT))
}

/// A write was refused: permissions, or a read-only file system.
pub fn is_refused(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(libc::EACCES) | Some(libc::EPERM) | Some(libc::EROFS)
    )
}

/// Nobody but the user may look into the folder `d` (0700).
pub fn make_private(d: &Path) -> io::Result<()> {
    std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700))
}

/// A new file only the user can read (0600); an existing one, or a link in
/// its place, is an error.
pub fn create_private(path: &Path) -> io::Result<File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

/// Whether `p` may be run.
pub fn is_executable(p: &Path) -> bool {
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The file name of the program `name` (`ffmpeg`).
pub fn program(name: &str) -> String {
    name.to_string()
}

/// A path for a file, as [`path_from_bytes`] reads it back.
pub fn path_bytes(p: &Path) -> &[u8] {
    p.as_os_str().as_bytes()
}

/// The path [`path_bytes`] gave.
pub fn path_from_bytes(b: Vec<u8>) -> PathBuf {
    PathBuf::from(std::ffi::OsString::from_vec(b))
}

// --- local sockets --------------------------------------------------------------

pub mod net {
    //! Sockets in the file system, and who is on the other end.

    use super::*;
    pub use std::os::unix::net::{UnixListener as Listener, UnixStream as Stream};

    /// The pid on the other end, if it runs as our user (SO_PEERCRED).
    pub fn peer_of_ours(stream: &Stream) -> Option<u32> {
        // SAFETY: a zeroed ucred for getsockopt to fill.
        let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: a live socket and an out-pointer of the stated size.
        let rc = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut cred as *mut libc::ucred).cast(),
                &mut len,
            )
        };
        (rc == 0 && cred.uid == super::uid()).then_some(cred.pid as u32)
    }

    /// The request is written: nothing more comes from this end.
    pub fn asked(stream: &Stream) {
        let _ = stream.shutdown(std::net::Shutdown::Write);
    }

    /// The other end closed the connection (a client that gave up), not
    /// only its writing half.
    pub fn hung_up(stream: &Stream) -> bool {
        let mut p = libc::pollfd {
            fd: stream.as_raw_fd(),
            events: 0,
            revents: 0,
        };
        // SAFETY: one valid pollfd, zero timeout.
        let n = unsafe { libc::poll(&mut p, 1, 0) };
        n > 0 && p.revents & (libc::POLLHUP | libc::POLLERR) != 0
    }

    /// The other end has nothing more to say: it closed its writing half,
    /// or all of it (a peek that never waits reads end-of-stream).
    pub fn ended(stream: &Stream) -> bool {
        let mut b = [0u8; 1];
        // SAFETY: a live socket and a buffer of one byte.
        let n = unsafe {
            libc::recv(
                stream.as_raw_fd(),
                b.as_mut_ptr().cast(),
                1,
                libc::MSG_PEEK | libc::MSG_DONTWAIT,
            )
        };
        n == 0
    }

    /// The socket at `path` is ours to talk to: our uid, a real socket (no
    /// symlink). In the /tmp fallback the predictable path could be
    /// squatted by another local user.
    pub fn is_ours(path: &Path) -> bool {
        use std::os::unix::fs::FileTypeExt;
        matches!(std::fs::symlink_metadata(path),
            Ok(md) if md.uid() == super::uid() && md.file_type().is_socket())
    }
}

// --- the user -------------------------------------------------------------------

/// The user's number.
pub fn uid() -> u32 {
    // SAFETY: getuid has no preconditions.
    unsafe { libc::getuid() }
}
