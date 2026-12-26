// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! [`super`] on Windows.

use super::{End, Lock};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, PipeWriter, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::{TOKEN_DUPLICATE, TOKEN_QUERY};
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Console::{SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_C_EVENT};
use windows_sys::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::IO::OVERLAPPED;

pub mod net;

/// Open an address with what the user has for it.
pub use crate::links::shell_open;

/// `s` as the NUL-terminated UTF-16 the system's calls take.
pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

/// `p` for a call that takes no more than 260 characters of a plain path.
/// Rust's own functions see to that themselves.
fn wide_path(p: &Path) -> Vec<u16> {
    use std::path::{Component, Prefix};
    let Ok(p) = std::path::absolute(p) else {
        return wide(p);
    };
    let (start, skip) = match p.components().next() {
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)) => (r"\\?\", 0),
        // \\server\share: one of its two backslashes stays
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::UNC(..)) => (r"\\?\UNC", 1),
        _ => ("", 0),
    };
    start
        .encode_utf16()
        .chain(wide(p).into_iter().skip(skip))
        .collect()
}

fn handle(h: &impl AsRawHandle) -> HANDLE {
    h.as_raw_handle() as HANDLE
}

/// Why `call` has just failed, with its name.
pub(crate) fn failed(call: &str) -> io::Error {
    let e = io::Error::last_os_error();
    io::Error::new(e.kind(), format!("{call}: {e}"))
}

fn checked(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

// --- processes ------------------------------------------------------------------

/// Start `c` so that it ends with this process, however this one ends: it
/// joins a job whose processes the system ends with the job's last handle,
/// which this process has. (Linux binds a child to the thread; nothing here
/// relies on more than the process.) No console window opens for it.
///
/// There is no polite way to end just any process: `end` only says what of
/// the child's own children. Those of one that is killed (an encoder behind
/// a stand-in for it) end too, those of one that would be asked go on.
pub fn spawn_bound(c: &mut Command, end: End) -> io::Result<Child> {
    spawn_with(c, CREATE_NO_WINDOW, end)
}

/// The same without any console, for a program of ours that starts none
/// which wants one. It saves the console host Windows runs beside a console,
/// 7 MB, also where there is no window.
pub fn spawn_bound_without_console(c: &mut Command) -> io::Result<Child> {
    spawn_with(c, DETACHED_PROCESS, End::Killed)
}

fn spawn_with(c: &mut Command, flags: PROCESS_CREATION_FLAGS, end: End) -> io::Result<Child> {
    c.creation_flags(flags);
    let mut child = c.spawn()?;
    if let Err(e) = bind(&child, end) {
        // One nobody would end must not run at all.
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }
    Ok(child)
}

fn bind(child: &Child, end: End) -> io::Result<()> {
    // The handles are never closed: the system does at the process's end.
    static ASKED: OnceLock<Option<OwnedHandle>> = OnceLock::new();
    static KILLED: OnceLock<Option<OwnedHandle>> = OnceLock::new();
    let job = match end {
        End::Asked => &ASKED,
        End::Killed => &KILLED,
    };
    let job = job
        .get_or_init(|| {
            make_job(end)
                .inspect_err(|e| eprintln!("[hushmic] no job: {e}"))
                .ok()
        })
        .as_ref()
        .ok_or_else(|| io::Error::other("no job object for child processes"))?;
    // SAFETY: two live handles.
    match unsafe { AssignProcessToJobObject(handle(job), handle(child)) } {
        0 => {
            let e = failed("AssignProcessToJobObject");
            // It may have ended already.
            has_ended(child).then_some(()).ok_or(e)
        }
        _ => Ok(()),
    }
}

fn make_job(end: End) -> io::Result<OwnedHandle> {
    // SAFETY: an unnamed job with default security; the handle is checked
    // and then owned.
    let job = unsafe {
        let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if h.is_null() {
            return Err(failed("CreateJobObjectW"));
        }
        OwnedHandle::from_raw_handle(h as _)
    };
    // SAFETY: plain data, zero is valid for every field.
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if end == End::Asked {
        // What the window starts is not in the job: the browser that a link
        // opened is the user's, and must not end with HushMic.
        info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
    }
    // SAFETY: the struct this class takes, with its size.
    let set = unsafe {
        SetInformationJobObject(
            handle(&job),
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        )
    };
    match set {
        0 => Err(failed("SetInformationJobObject")),
        _ => Ok(job),
    }
}

fn has_ended(child: &Child) -> bool {
    // SAFETY: the child's own handle, no waiting.
    unsafe { WaitForSingleObject(handle(child), 0) == WAIT_OBJECT_0 }
}

/// `c` will run on its own: no console of ours, and a Ctrl+C in ours does
/// not reach it. Nor does it stay in the folder we were started in, with
/// "Open with" that of the recording: nobody could move that folder or take
/// its disk out as long as `c` runs.
pub fn detach(c: &mut Command) {
    c.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    if let Some(ours) = std::env::current_exe()
        .ok()
        .as_deref()
        .and_then(Path::parent)
    {
        c.current_dir(ours);
    }
}

/// End a child (at once: see [`spawn_bound`]).
pub fn ask_to_end(child: &Child) {
    // SAFETY: the child's own handle; one that has ended refuses.
    unsafe { TerminateProcess(handle(child), 1) };
}

/// [`ask_to_end`] by pid, for a child another thread owns.
pub fn ask_pid_to_end(pid: u32) {
    // SAFETY: the handle is checked, and closed.
    unsafe {
        let p = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !p.is_null() {
            TerminateProcess(p, 1);
            CloseHandle(p);
        }
    }
}

/// The program file of a running process. None: there is none with this pid,
/// or nobody may ask it.
pub fn program_of(pid: u32) -> Option<PathBuf> {
    // The longest path Windows has.
    let mut path = vec![0u16; 32768];
    let mut len = path.len() as u32;
    // SAFETY: the handle is checked, used for one call with a buffer of the
    // length given, and closed.
    let ok = unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return None;
        }
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut len);
        CloseHandle(p);
        ok
    };
    checked(ok).ok()?;
    Some(OsString::from_wide(&path[..len as usize]).into())
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtSuspendProcess(process: HANDLE) -> i32;
    fn NtResumeProcess(process: HANDLE) -> i32;
}

/// Stop a child where it is, or let it go on. Stops count: every stop
/// needs its own go.
pub fn hold(child: &Child, on: bool) {
    // SAFETY: the child's own handle.
    let status = unsafe {
        if on {
            NtSuspendProcess(handle(child))
        } else {
            NtResumeProcess(handle(child))
        }
    };
    if status != 0 && !has_ended(child) {
        eprintln!("[hushmic] could not stop or resume a worker: status {status:#x}");
    }
}

/// This process only gets the processor when nothing else wants it.
pub fn only_when_idle() {
    // SAFETY: the pseudo handle of this process.
    unsafe { SetPriorityClass(GetCurrentProcess(), IDLE_PRIORITY_CLASS) };
}

/// End this process without running anything more: no atexit handlers, no
/// destructors.
pub fn exit_at_once(code: i32) -> ! {
    // SAFETY: the pseudo handle of this process. The loop is never reached.
    unsafe { TerminateProcess(GetCurrentProcess(), code as u32) };
    loop {
        std::thread::park();
    }
}

// --- being told to end ------------------------------------------------------------

/// Written to when something asks this process to end.
static END: OnceLock<PipeWriter> = OnceLock::new();

/// Ask this process to end, as Ctrl+C does (the session's end, which a
/// window hears of). False: it does not listen to that.
pub fn request_end() -> bool {
    END.get().is_some_and(|mut w| w.write_all(b"x").is_ok())
}

unsafe extern "system" fn on_console_event(event: u32) -> i32 {
    request_end();
    if event != CTRL_C_EVENT && event != CTRL_BREAK_EVENT {
        // The console closes, or the session ends: the system ends the
        // process when this returns, at the latest after 5 s. The teardown
        // ends it before that.
        loop {
            std::thread::park();
        }
    }
    1
}

/// From now on Ctrl+C, a console that closes, and [`request_end`] don't end
/// the process: each makes a byte readable in the file this returns (None if
/// that could not be set up).
pub fn end_requests() -> Option<File> {
    let (r, w) = match std::io::pipe() {
        Ok(ends) => ends,
        Err(e) => {
            eprintln!("hushmic: could not set up the handling of Ctrl+C: {e}");
            return None;
        }
    };
    let _ = END.set(w);
    // SAFETY: a function that lives as long as the program.
    unsafe { SetConsoleCtrlHandler(Some(on_console_event), 1) };
    Some(OwnedHandle::from(r).into())
}

// --- files ----------------------------------------------------------------------

/// `std::os::unix::fs::FileExt` by what Windows has: these also move the
/// file's own position.
pub trait FileExt {
    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<usize>;
    fn write_all_at(&self, buf: &[u8], offset: u64) -> io::Result<()>;
}

impl FileExt for File {
    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<usize> {
        std::os::windows::fs::FileExt::seek_read(self, buf, offset)
    }

    fn write_all_at(&self, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
        while !buf.is_empty() {
            match std::os::windows::fs::FileExt::seek_write(self, buf, offset)? {
                0 => return Err(io::ErrorKind::WriteZero.into()),
                n => {
                    buf = &buf[n..];
                    offset += n as u64;
                }
            }
        }
        Ok(())
    }
}

/// Lock `f`. `Ok(false)`: someone else holds it (never with
/// [`Lock::Wait`]). It goes with the file, so also with a crash.
///
/// Windows' locks keep others from reading and writing what is locked. What
/// is locked is one byte far behind any content, so the file stays readable.
pub fn lock(f: &File, how: Lock) -> io::Result<bool> {
    // SAFETY: plain data, zero is valid for every field.
    let mut at: OVERLAPPED = unsafe { std::mem::zeroed() };
    at.Anonymous.Anonymous.OffsetHigh = 0x4000_0000;
    let flags = match how {
        Lock::Wait => LOCKFILE_EXCLUSIVE_LOCK,
        Lock::Try => LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
        Lock::Shared => LOCKFILE_FAIL_IMMEDIATELY,
    };
    // SAFETY: a live handle opened for waiting calls, so `at` is not used
    // after the call.
    let done = checked(unsafe { LockFileEx(handle(f), flags, 0, 1, 0, &mut at) });
    match done {
        Ok(()) => Ok(true),
        Err(e) if e.raw_os_error() == Some(ERROR_LOCK_VIOLATION as i32) => Ok(false),
        Err(e) => Err(e),
    }
}

fn file_id(f: &File) -> io::Result<(u64, [u8; 16])> {
    // SAFETY: plain data, zero is valid for every field.
    let mut i: FILE_ID_INFO = unsafe { std::mem::zeroed() };
    // SAFETY: a live handle and the struct this class fills, with its size.
    checked(unsafe {
        GetFileInformationByHandleEx(
            handle(f),
            FileIdInfo,
            (&raw mut i).cast(),
            size_of_val(&i) as u32,
        )
    })?;
    Ok((i.VolumeSerialNumber, i.FileId.Identifier))
}

/// `f` is still the file at `path` (not one that was removed or replaced
/// there since).
pub fn is_at(f: &File, path: &Path) -> io::Result<bool> {
    let mine = file_id(f)?;
    Ok(File::open(path)
        .and_then(|o| file_id(&o))
        .is_ok_and(|id| id == mine))
}

/// Rename, but never over an existing file. Fails between two volumes, as
/// on Linux.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    // SAFETY: two NUL-terminated paths.
    checked(unsafe { MoveFileExW(wide_path(from).as_ptr(), wide_path(to).as_ptr(), 0) })
}

/// Gives `file` the rights of the folder it is in, as a file has that is made
/// there. One that was linked there from another folder of the disk keeps
/// those it had: out of HushMic's own, nobody but the user can open it.
pub fn take_rights_of_folder(file: &Path) -> io::Result<()> {
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SetNamedSecurityInfoW,
        SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        GetSecurityDescriptorDacl, DACL_SECURITY_INFORMATION, UNPROTECTED_DACL_SECURITY_INFORMATION,
    };
    // The user's own entry stays: a folder may hand nothing on, and a file
    // without an entry is shut to everybody.
    let mine = wide(format!("D:(A;;FA;;;{})", net::own_sid()?));
    let path = wide_path(file);
    let mut sd = std::ptr::null_mut();
    let (mut there, mut entries, mut usual) = (0, std::ptr::null_mut(), 0);
    // SAFETY: NUL-terminated texts. The descriptor is made here, and freed
    // after the last call that reads its list.
    let r = unsafe {
        checked(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            mine.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            std::ptr::null_mut(),
        ))?;
        GetSecurityDescriptorDacl(sd, &mut there, &mut entries, &mut usual);
        // No list at all would let everybody in.
        let r = if entries.is_null() {
            ERROR_INVALID_ACL
        } else {
            SetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | UNPROTECTED_DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                entries,
                std::ptr::null(),
            )
        };
        LocalFree(sd);
        r
    };
    match r {
        0 => Ok(()),
        e => Err(io::Error::from_raw_os_error(e as i32)),
    }
}

/// Free bytes for this user on the volume holding `dir`.
pub fn free_bytes(dir: &Path) -> io::Result<u64> {
    let mut free = 0u64;
    // SAFETY: a NUL-terminated path and one u64 to write.
    checked(unsafe {
        GetDiskFreeSpaceExW(
            wide_path(dir).as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    })?;
    Ok(free)
}

/// The disk (or the user's share of it) is full.
pub fn is_disk_full(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error().map(|c| c as u32),
        Some(
            ERROR_DISK_FULL
                | ERROR_HANDLE_DISK_FULL
                | ERROR_DISK_QUOTA_EXCEEDED
                | ERROR_NOT_ENOUGH_QUOTA
        )
    )
}

/// A write was refused: permissions, "controlled folder access", or a
/// write-protected medium.
pub fn is_refused(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error().map(|c| c as u32),
        Some(ERROR_ACCESS_DENIED | ERROR_WRITE_PROTECT | ERROR_VIRUS_INFECTED)
    )
}

/// Nothing to do: what the program keeps private is in the user's profile,
/// which other users cannot read, or in the `HUSHMIC_HOME` folder, which is
/// as private as its place is.
pub fn make_private(_d: &Path) -> io::Result<()> {
    Ok(())
}

/// Whether `p` may be run: its name says so.
pub fn is_executable(p: &Path) -> bool {
    p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe"))
}

/// The file name of the program `name` (`ffmpeg`).
pub fn program(name: &str) -> String {
    format!("{name}.exe")
}

/// The PATH a program gets that starts now. What was installed while this
/// process runs is in it.
pub fn path_now() -> Option<OsString> {
    #[cfg(any(debug_assertions, feature = "test-seams"))]
    if std::env::var_os("HUSHMIC_TEST_PATH_ONLY").is_some() {
        return None;
    }
    struct Block(*mut core::ffi::c_void);
    impl Drop for Block {
        fn drop(&mut self) {
            // SAFETY: from CreateEnvironmentBlock, and given back once.
            unsafe { DestroyEnvironmentBlock(self.0) };
        }
    }
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: a pseudo handle, and room for the token's.
    checked(unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY | TOKEN_DUPLICATE,
            &mut token,
        )
    })
    .ok()?;
    // SAFETY: just opened, and nobody else's.
    let token = unsafe { OwnedHandle::from_raw_handle(token as _) };
    let mut block = Block(std::ptr::null_mut());
    // SAFETY: a live token, and room for the block's address.
    checked(unsafe { CreateEnvironmentBlock(&mut block.0, token.as_raw_handle() as _, 0) }).ok()?;
    let mut at = block.0 as *const u16;
    loop {
        // SAFETY: the block holds NUL-terminated texts one behind the other
        // and ends with an empty one, where this ends too.
        let entry = unsafe {
            let n = (0..).take_while(|&i| *at.add(i) != 0).count();
            std::slice::from_raw_parts(at, n)
        };
        if entry.is_empty() {
            return None;
        }
        let name = String::from_utf16_lossy(&entry[..entry.len().min(5)]);
        if name.eq_ignore_ascii_case("path=") {
            return Some(OsString::from_wide(&entry[5..]));
        }
        // SAFETY: behind this text's NUL, still in the block.
        at = unsafe { at.add(entry.len() + 1) };
    }
}

/// A path for a file, as [`path_from_bytes`] reads it back.
pub fn path_bytes(p: &Path) -> &[u8] {
    p.as_os_str().as_encoded_bytes()
}

/// The path [`path_bytes`] gave. A name that is not proper Unicode comes
/// back as another one, so what it is for (cleaning up) leaves it alone.
pub fn path_from_bytes(b: Vec<u8>) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(&b).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hushmic-sys-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn what_runs_on_its_own_does_not_keep_the_folder_we_are_in() {
        let mut c = Command::new("cmd.exe");
        c.args(["/c", "cd"]).current_dir(std::env::temp_dir());
        detach(&mut c);
        let said = c.output().unwrap().stdout;
        let ours = std::env::current_exe().unwrap();
        assert_eq!(
            Path::new(String::from_utf8_lossy(&said).trim()),
            ours.parent().unwrap()
        );
    }

    /// The one Windows puts together anew, not this process's own.
    #[test]
    fn the_path_of_a_program_that_starts_now() {
        let path = path_now().unwrap().to_string_lossy().to_lowercase();
        let system = std::env::var("SystemRoot").unwrap() + r"\System32";
        assert!(
            path.split(';').any(|d| d == system.to_lowercase()),
            "{path} has no {system}"
        );
    }

    #[test]
    fn a_locked_file_stays_readable_and_the_lock_goes_with_it() {
        let d = scratch("lock");
        let path = d.join("a");
        std::fs::write(&path, "who").unwrap();
        let open = || {
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&path)
                .unwrap()
        };
        let (a, b) = (open(), open());
        assert!(lock(&a, Lock::Try).unwrap());
        assert!(!lock(&b, Lock::Try).unwrap());
        assert!(!lock(&b, Lock::Shared).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "who");
        drop(a);
        assert!(lock(&b, Lock::Shared).unwrap());
        assert!(lock(&open(), Lock::Shared).unwrap(), "shared with others");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_replaced_file_is_not_the_one_held() {
        let d = scratch("same");
        let path = d.join("a");
        let f = File::create(&path).unwrap();
        assert!(is_at(&f, &path).unwrap());
        std::fs::remove_file(&path).unwrap();
        assert!(!is_at(&f, &path).unwrap(), "removed");
        std::fs::write(&path, "new").unwrap();
        assert!(!is_at(&f, &path).unwrap(), "replaced");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_rename_never_replaces() {
        let d = scratch("rename");
        let (a, b) = (d.join("a"), d.join("b"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        let e = rename_new(&a, &b).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "b");
        std::fs::remove_file(&b).unwrap();
        rename_new(&a, &b).unwrap();
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "a");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_path_may_be_longer_than_260_characters() {
        let d = scratch("long");
        let deep = (0..6).fold(d.clone(), |d, _| d.join("Recordings ".repeat(6) + "ü"));
        std::fs::create_dir_all(&deep).unwrap();
        let (a, b) = (deep.join("a"), deep.join("b"));
        assert!(a.as_os_str().len() > 300);
        std::fs::write(&a, "a").unwrap();
        rename_new(&a, &b).unwrap();
        assert!(b.exists() && !a.exists());
        assert!(free_bytes(&deep).unwrap() > 0);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_wide_path_is_whole_and_without_a_limit() {
        let of = |p: &str| {
            let w = wide_path(Path::new(p));
            String::from_utf16(&w[..w.len() - 1]).unwrap()
        };
        assert_eq!(of(r"C:\a\b c"), r"\\?\C:\a\b c");
        assert_eq!(of(r"\\server\share\a"), r"\\?\UNC\server\share\a");
        assert_eq!(of(r"\\?\C:\a"), r"\\?\C:\a");
        let here = std::env::current_dir().unwrap();
        assert_eq!(of("a"), format!(r"\\?\{}\a", here.display()));
    }

    #[test]
    fn a_bound_child_can_be_held_and_ended() {
        // `ping` prints a line a second
        let mut c = Command::new("ping.exe");
        c.args(["-n", "30", "127.0.0.1"]).stdout(Stdio::null());
        let mut child = spawn_bound(&mut c, End::Killed).unwrap();
        hold(&child, true);
        hold(&child, false);
        assert!(child.try_wait().unwrap().is_none());
        ask_to_end(&child);
        assert!(!child.wait().unwrap().success());
        // one that ended before it could join is no error
        let mut c = Command::new("where.exe");
        c.arg("ping.exe").stdout(Stdio::null());
        spawn_bound(&mut c, End::Asked).unwrap().wait().unwrap();
    }

    /// This test program once more, for one test alone.
    fn again(test: &str) -> Command {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.arg(format!("sys::windows::tests::{test}"))
            .args(["--exact", "--ignored", "--nocapture"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        c
    }

    /// The number of a process that a child names in a line `label N`.
    fn told(out: &mut impl io::BufRead, label: &str) -> u32 {
        loop {
            let mut line = String::new();
            assert!(out.read_line(&mut line).unwrap() > 0, "no {label}");
            if let Some((_, n)) = line.trim().split_once(label) {
                return n.trim().parse().unwrap();
            }
        }
    }

    #[test]
    #[ignore = "the other starts it"]
    fn a_window_with_a_link() {
        // (The shell starts the browser as an ordinary child of its caller.)
        let mut browser = Command::new("ping.exe");
        browser.args(["-n", "60", "127.0.0.1"]).stdin(Stdio::null());
        browser
            .stdout(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        println!("\nbrowser: {}", browser.spawn().unwrap().id());
        std::thread::sleep(std::time::Duration::from_secs(60));
    }

    #[test]
    #[ignore = "the other starts it"]
    #[expect(clippy::zombie_processes, reason = "it is to end with its window")]
    fn an_app_with_a_window() {
        let mut window = spawn_bound(&mut again("a_window_with_a_link"), End::Asked).unwrap();
        let mut out = io::BufReader::new(window.stdout.take().unwrap());
        println!("\nwindow: {}", window.id());
        println!("browser: {}", told(&mut out, "browser:"));
        // until the test says so
        let _ = io::stdin().read_line(&mut String::new());
    }

    #[test]
    fn the_window_ends_with_the_app_and_the_browser_it_opened_does_not() {
        let mut c = again("an_app_with_a_window");
        let mut app = c.creation_flags(CREATE_NO_WINDOW).spawn().unwrap();
        let mut out = io::BufReader::new(app.stdout.take().unwrap());
        let [window, browser] = ["window:", "browser:"].map(|label| {
            let pid = told(&mut out, label);
            // SAFETY: the handle is checked, and then owned.
            unsafe {
                let h = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, pid);
                assert!(!h.is_null(), "{label} is gone already");
                OwnedHandle::from_raw_handle(h as _)
            }
        });
        drop(app.stdin.take());
        app.wait().unwrap();
        // SAFETY: two live handles.
        let (window, went_on) = unsafe {
            let window = WaitForSingleObject(handle(&window), 10_000);
            // (one after the other: the window may be gone first)
            let went_on = WaitForSingleObject(handle(&browser), 1000) == WAIT_TIMEOUT;
            TerminateProcess(handle(&browser), 0);
            (window, went_on)
        };
        assert_eq!(window, WAIT_OBJECT_0, "the window outlived HushMic");
        assert!(went_on, "the browser ended with HushMic");
    }

    #[test]
    fn free_space_is_known() {
        assert!(free_bytes(&std::env::temp_dir()).unwrap() > 0);
    }
}
