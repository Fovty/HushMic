// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What a local socket is on Linux: a line and its answer, or a stream of
//! lines, between two processes of this user. Here it is a named pipe.
//!
//! (Windows has `AF_UNIX` sockets too. They lose the end of a connection
//! now and then: the other end has closed, and the reader waits for ever.
//! One request in some hundred did, under load.)
//!
//! A pipe has no file. Its name comes from the path a socket would have, so
//! whatever keeps two instances apart on Linux does here as well, and
//! nothing is left behind when the owner ends. Only this user may open it,
//! and a pipe somebody else made under that name is not talked to.

use super::{checked, handle, wide};
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Pipes::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::IO::*;

/// What one end may have written before the other must read.
const BUFFER: u32 = 64 * 1024;
/// How long a client waits for its turn: the owner takes the connections
/// one after the other, at once.
const BUSY: Duration = Duration::from_secs(2);

fn code(e: &io::Error) -> u32 {
    e.raw_os_error().unwrap_or(0) as u32
}

/// The other end has closed.
fn is_end(e: &io::Error) -> bool {
    matches!(
        code(e),
        ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_NO_DATA
    )
}

/// The pipe that stands for the socket at `path`.
fn pipe_name(path: &Path) -> Vec<u16> {
    // FNV-1a: the same in every version, unlike the library's hashes. An
    // older copy of the program must find a newer one's pipe.
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in path.to_string_lossy().to_lowercase().bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    let what = path.file_stem().unwrap_or_default().to_string_lossy();
    wide(format!(r"\\.\pipe\{what}-{h:016x}"))
}

fn event() -> io::Result<OwnedHandle> {
    // SAFETY: a new event, set by hand and not set yet; checked, then owned.
    unsafe {
        let h = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
        if h.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(OwnedHandle::from_raw_handle(h as _))
    }
}

/// This user, as the text the system writes a SID in.
pub(super) fn own_sid() -> io::Result<String> {
    // SAFETY: the token is checked and closed; the buffer is as long as the
    // call asked for and aligned for the struct at its start; the text is
    // read up to its NUL and freed as the call says.
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        checked(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut token,
        ))?;
        let token = OwnedHandle::from_raw_handle(token as _);
        let mut n = 0u32;
        GetTokenInformation(handle(&token), TokenUser, std::ptr::null_mut(), 0, &mut n);
        let mut buf = vec![0u64; (n as usize).div_ceil(8)];
        checked(GetTokenInformation(
            handle(&token),
            TokenUser,
            buf.as_mut_ptr().cast(),
            n,
            &mut n,
        ))?;
        text_of((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

/// # Safety
/// `sid` is a valid SID.
unsafe fn text_of(sid: PSID) -> io::Result<String> {
    // SAFETY: as promised; the text ends with a NUL and is freed.
    unsafe {
        let mut text = std::ptr::null_mut();
        checked(ConvertSidToStringSidW(sid, &mut text))?;
        let n = (0..).take_while(|&i| *text.add(i) != 0).count();
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
        LocalFree(text as _);
        Ok(s)
    }
}

/// One more end to connect to. `first`: nobody else has the name.
fn instance(name: &[u16], first: bool) -> io::Result<OwnedHandle> {
    // The user's own, also when the program runs as administrator (whose
    // things belong to all of them otherwise, and are shut to the same
    // user's ordinary programs).
    let sid = own_sid()?;
    let sddl = wide(format!("O:{sid}D:P(A;;GA;;;{sid})"));
    // SAFETY: the descriptor is made here, used in the one call and freed;
    // the handle is checked and then owned.
    unsafe {
        let mut sd = std::ptr::null_mut();
        checked(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            std::ptr::null_mut(),
        ))?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        let only = if first {
            FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            0
        };
        let h = CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | only,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            BUFFER,
            BUFFER,
            0,
            &sa,
        );
        let e = io::Error::last_os_error();
        LocalFree(sd as _);
        if h != INVALID_HANDLE_VALUE {
            return Ok(OwnedHandle::from_raw_handle(h as _));
        }
        Err(if first && code(&e) == ERROR_ACCESS_DENIED {
            io::ErrorKind::AddrInUse.into()
        } else {
            e
        })
    }
}

#[derive(Debug)]
struct End {
    pipe: OwnedHandle,
    /// This end took the connection (it did not ask for it).
    server: bool,
    /// Set by [`Stream::shutdown`]: what waits stops waiting.
    down: OwnedHandle,
    /// How long a read and a write wait.
    limits: Mutex<(Option<Duration>, Option<Duration>)>,
}

/// One end of a connection. A clone is the same end.
#[derive(Debug)]
pub struct Stream(Arc<End>);

impl Stream {
    fn new(pipe: OwnedHandle, server: bool) -> io::Result<Stream> {
        Ok(Stream(Arc::new(End {
            pipe,
            server,
            down: event()?,
            limits: Mutex::new((None, None)),
        })))
    }

    pub fn connect(path: impl AsRef<Path>) -> io::Result<Stream> {
        let name = pipe_name(path.as_ref());
        let until = Instant::now() + BUSY;
        let pipe = loop {
            // SAFETY: a NUL-terminated name; the handle is checked and then
            // owned. Its owner may see who we are, not act as us.
            let h = unsafe {
                CreateFileW(
                    name.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    std::ptr::null_mut(),
                )
            };
            if h != INVALID_HANDLE_VALUE {
                // SAFETY: just made, and nobody else's.
                break unsafe { OwnedHandle::from_raw_handle(h as _) };
            }
            let e = io::Error::last_os_error();
            let left = until.saturating_duration_since(Instant::now());
            match code(&e) {
                ERROR_FILE_NOT_FOUND => return Err(io::ErrorKind::ConnectionRefused.into()),
                ERROR_PIPE_BUSY if !left.is_zero() => {
                    // SAFETY: a NUL-terminated name. At least a millisecond:
                    // zero means a default.
                    unsafe { WaitNamedPipeW(name.as_ptr(), left.as_millis().max(1) as u32) };
                }
                _ => return Err(e),
            }
        };
        if owner(&pipe)? != own_sid()? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the pipe belongs to somebody else",
            ));
        }
        Stream::new(pipe, false)
    }

    /// Two ends of one connection.
    pub fn pair() -> io::Result<(Stream, Stream)> {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = format!("hushmic-pair-{}-{n}", std::process::id());
        let l = Listener::bind(&path)?;
        let a = Stream::connect(&path)?;
        Ok((a, l.accept()?.0))
    }

    pub fn try_clone(&self) -> io::Result<Stream> {
        Ok(Stream(self.0.clone()))
    }

    /// Hang up: a read or write under way in any clone ends, and so does
    /// every later one. The other end hears of it when the last clone is
    /// gone. (Closing one direction does nothing: a pipe cannot.)
    pub fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        if how == Shutdown::Both {
            // SAFETY: a live event.
            checked(unsafe { SetEvent(handle(&self.0.down)) })?;
        }
        Ok(())
    }

    pub fn set_read_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        self.limits().0 = t;
        Ok(())
    }

    pub fn set_write_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        self.limits().1 = t;
        Ok(())
    }

    fn limits(&self) -> std::sync::MutexGuard<'_, (Option<Duration>, Option<Duration>)> {
        self.0.limits.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn receive(&self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let limit = self.limits().0;
        let done = finish(&self.0, limit, |pipe, o| {
            // SAFETY: `finish` keeps the buffer and `o` until the system is
            // done with them.
            unsafe {
                ReadFile(
                    pipe,
                    buf.as_mut_ptr(),
                    buf.len().min(u32::MAX as usize) as u32,
                    std::ptr::null_mut(),
                    o,
                )
            }
        });
        match done {
            Err(e) if is_end(&e) => Ok(0),
            r => r,
        }
    }

    fn send(&self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let limit = self.limits().1;
        let done = finish(&self.0, limit, |pipe, o| {
            // SAFETY: as in `receive`.
            unsafe {
                WriteFile(
                    pipe,
                    buf.as_ptr(),
                    buf.len().min(u32::MAX as usize) as u32,
                    std::ptr::null_mut(),
                    o,
                )
            }
        });
        match done {
            Err(e) if is_end(&e) => Err(io::ErrorKind::BrokenPipe.into()),
            Ok(0) => Err(io::ErrorKind::BrokenPipe.into()),
            r => r,
        }
    }
}

/// Start an operation and wait for its end, `limit` at most. 0: the
/// connection was shut down on this side.
fn finish(
    end: &End,
    limit: Option<Duration>,
    start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32,
) -> io::Result<usize> {
    let pipe = handle(&end.pipe);
    // SAFETY: a live event, no waiting.
    if unsafe { WaitForSingleObject(handle(&end.down), 0) } == WAIT_OBJECT_0 {
        return Ok(0);
    }
    let done = event()?;
    // SAFETY: plain data, zero is valid for every field.
    let mut o: OVERLAPPED = unsafe { std::mem::zeroed() };
    o.hEvent = handle(&done);
    if start(pipe, &mut o) == 0 {
        let e = io::Error::last_os_error();
        if code(&e) != ERROR_IO_PENDING {
            return Err(e);
        }
    }
    let ms = limit.map_or(INFINITE, |t| {
        t.as_millis().clamp(1, u128::from(INFINITE - 1)) as u32
    });
    let waits = [handle(&done), handle(&end.down)];
    // SAFETY: two live events.
    let woke = unsafe { WaitForMultipleObjects(2, waits.as_ptr(), 0, ms) };
    if woke != WAIT_OBJECT_0 {
        // SAFETY: the operation started above, which is still in `o`.
        unsafe { CancelIoEx(pipe, &o) };
    }
    let mut n = 0u32;
    // SAFETY: waits until the system lets go of `o` and the buffer, at once
    // after the event or the cancelling.
    let ok = unsafe { GetOverlappedResult(pipe, &o, &mut n, 1) };
    match checked(ok) {
        // It ended by itself, if only just.
        Ok(()) => Ok(n as usize),
        Err(e) if code(&e) == ERROR_OPERATION_ABORTED => match woke {
            WAIT_TIMEOUT => Err(io::ErrorKind::TimedOut.into()),
            _ => Ok(0),
        },
        Err(e) => Err(e),
    }
}

/// Whose pipe it is.
fn owner(pipe: &OwnedHandle) -> io::Result<String> {
    // SAFETY: a live handle; the SID points into the descriptor, which is
    // freed after its last use.
    unsafe {
        let (mut sid, mut sd) = (std::ptr::null_mut(), std::ptr::null_mut());
        let r = GetSecurityInfo(
            handle(pipe),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut sid,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut sd,
        );
        if r != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(r as i32));
        }
        let text = text_of(sid);
        LocalFree(sd as _);
        text
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.receive(buf)
    }
}

impl Read for &Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.receive(buf)
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.send(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Write for &Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.send(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// What others connect to.
#[derive(Debug)]
pub struct Listener {
    name: Vec<u16>,
    /// The end the next one gets. One at a time, so connections come in the
    /// order they were asked for.
    next: Mutex<Option<OwnedHandle>>,
}

impl Listener {
    pub fn bind(path: impl AsRef<Path>) -> io::Result<Listener> {
        let name = pipe_name(path.as_ref());
        let next = instance(&name, true)?;
        Ok(Listener {
            name,
            next: Mutex::new(Some(next)),
        })
    }

    /// The next connection. (Its address, which has nothing to say, is left
    /// out.)
    pub fn accept(&self) -> io::Result<(Stream, ())> {
        let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
        let pipe = match next.take() {
            Some(p) => p,
            None => instance(&self.name, false)?,
        };
        let end = Stream::new(pipe, true)?;
        // SAFETY: `finish` keeps `o` until the system is done with it.
        let came = finish(&end.0, None, |pipe, o| unsafe { ConnectNamedPipe(pipe, o) });
        match came {
            Ok(_) => {}
            // It was there already, or has been and is gone: what it said
            // can still be read.
            Err(e) if matches!(code(&e), ERROR_PIPE_CONNECTED | ERROR_NO_DATA) => {}
            Err(e) => return Err(e),
        }
        // Before this one is handed out: while it is open a client that
        // finds no free end waits for one, and is not told there is none.
        *next = instance(&self.name, false).ok();
        Ok((end, ()))
    }

    /// The connections, one after the other, without end.
    pub fn incoming(&self) -> impl Iterator<Item = io::Result<Stream>> + '_ {
        std::iter::repeat_with(|| self.accept().map(|(s, _)| s))
    }
}

/// The pid on the other end. That it is one of our user's is what the
/// pipe's own list says: nobody else may open it.
pub fn peer_of_ours(stream: &Stream) -> Option<u32> {
    let mut pid = 0u32;
    let pipe = handle(&stream.0.pipe);
    // SAFETY: a live pipe and one u32 to fill.
    let ok = unsafe {
        if stream.0.server {
            GetNamedPipeClientProcessId(pipe, &mut pid)
        } else {
            GetNamedPipeServerProcessId(pipe, &mut pid)
        }
    };
    (ok != 0 && pid != 0).then_some(pid)
}

/// The request is written. (Nothing to do: a pipe has no half that could
/// be closed, and the end of the line says enough.)
pub fn asked(_: &Stream) {}

/// The other end is gone (a client that gave up), and what it said has been
/// read.
pub fn hung_up(stream: &Stream) -> bool {
    // SAFETY: a live pipe, only looked at.
    let ok = unsafe {
        PeekNamedPipe(
            handle(&stream.0.pipe),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    checked(ok).is_err_and(|e| is_end(&e))
}

/// The other end has nothing more to say: here, it is gone.
pub fn ended(stream: &Stream) -> bool {
    hung_up(stream)
}

/// The listener at `path` has just taken a connection, and does nothing
/// about it for as long as `within`. (Else it makes the end for the next one
/// at once: [`Listener::accept`].)
pub fn stands_still(path: &Path, within: Duration) -> bool {
    let name = pipe_name(path);
    let ms = within.as_millis().clamp(1, u128::from(INFINITE - 1)) as u32;
    // SAFETY: a NUL-terminated name.
    let free = unsafe { WaitNamedPipeW(name.as_ptr(), ms) };
    checked(free).is_err_and(|e| code(&e) == ERROR_SEM_TIMEOUT)
}

/// Somebody listens there. ([`Stream::connect`] looks whether it is us.)
pub fn is_ours(path: &Path) -> bool {
    let name = pipe_name(path);
    // SAFETY: a NUL-terminated name. It waits a millisecond at most, when
    // every end is taken.
    let free = unsafe { WaitNamedPipeW(name.as_ptr(), 1) };
    checked(free).map_or_else(|e| code(&e) != ERROR_FILE_NOT_FOUND, |()| true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("hm-net-{tag}-{}.sock", std::process::id()))
    }

    #[test]
    fn a_request_is_answered_and_the_answer_ends() {
        let p = path("ask");
        let l = Listener::bind(&p).unwrap();
        let at = p.clone();
        let client = std::thread::spawn(move || {
            let mut s = Stream::connect(at).unwrap();
            assert_eq!(peer_of_ours(&s), Some(std::process::id()));
            s.write_all(b"status\n").unwrap();
            asked(&s);
            let mut answer = String::new();
            s.read_to_string(&mut answer).unwrap();
            answer
        });
        let (mut s, _) = l.accept().unwrap();
        assert_eq!(peer_of_ours(&s), Some(std::process::id()));
        let mut line = [0u8; 7];
        s.read_exact(&mut line).unwrap();
        assert_eq!(&line, b"status\n");
        assert!(!hung_up(&s), "it waits for the answer");
        s.write_all(b"fine").unwrap();
        drop(s);
        assert_eq!(client.join().unwrap(), "fine");
    }

    /// Over Windows' sockets the end of the answer never reached some
    /// readers: many short connections, two at a time.
    #[test]
    fn no_end_is_lost() {
        let p = path("ends");
        let l = Listener::bind(&p).unwrap();
        const ROUNDS: usize = 1000;
        std::thread::spawn(move || {
            for s in l.incoming().take(2 * ROUNDS) {
                let mut s = s.unwrap();
                let mut b = [0u8; 8];
                let n = s.read(&mut b).unwrap();
                let held = s.try_clone().unwrap();
                std::thread::spawn(move || {
                    if &b[..n] == b"slow\n" {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    s.write_all(b"ok").unwrap();
                    drop(s);
                    drop(held);
                });
            }
        });
        let ask = |line: &[u8]| {
            let mut s = Stream::connect(&p).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            s.write_all(line).unwrap();
            s
        };
        for k in 0..ROUNDS {
            let (mut a, mut b) = (ask(b"slow\n"), ask(b"fast\n"));
            for s in [&mut b, &mut a] {
                let mut out = Vec::new();
                s.read_to_end(&mut out)
                    .unwrap_or_else(|e| panic!("round {k}: {e}"));
                assert_eq!(out, b"ok", "round {k}");
            }
        }
    }

    #[test]
    fn what_a_client_said_is_there_when_it_is_gone() {
        let p = path("said");
        let l = Listener::bind(&p).unwrap();
        // Gone before anybody looked.
        let mut c = Stream::connect(&p).unwrap();
        c.write_all(b"show\n").unwrap();
        drop(c);
        let (mut s, _) = l.accept().unwrap();
        assert!(!hung_up(&s), "something to read first");
        let mut said = String::new();
        s.read_to_string(&mut said).unwrap();
        assert_eq!(said, "show\n");
        assert!(hung_up(&s));
        assert_eq!(
            s.write_all(b"answer").unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
    }

    #[test]
    fn a_name_is_one_owners_and_free_when_it_ends() {
        let p = path("owner");
        assert!(!is_ours(&p));
        assert_eq!(
            Stream::connect(&p).unwrap_err().kind(),
            io::ErrorKind::ConnectionRefused
        );
        let l = Listener::bind(&p).unwrap();
        assert!(is_ours(&p));
        assert_eq!(
            Listener::bind(&p).unwrap_err().kind(),
            io::ErrorKind::AddrInUse
        );
        drop(l);
        assert!(!is_ours(&p), "nothing is left behind");
        drop(Listener::bind(&p).unwrap());
    }

    #[test]
    fn a_pair_says_when_the_other_end_is_done() {
        let (mut a, b) = Stream::pair().unwrap();
        assert!(!ended(&b));
        a.write_all(b"x").unwrap();
        assert!(!ended(&b), "something to read first");
        drop(a);
        assert!(!ended(&b), "still");
        let mut one = [0u8; 1];
        (&b).read_exact(&mut one).unwrap();
        assert!(ended(&b));
        assert_eq!((&b).read(&mut one).unwrap(), 0);
    }

    #[test]
    fn a_wait_ends_in_time_or_with_a_shutdown() {
        let (a, b) = Stream::pair().unwrap();
        a.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        let e = (&a).read(&mut [0u8; 1]).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
        a.set_read_timeout(None).unwrap();
        // Another thread reads; hanging up ends its wait, and the other end
        // hears of it once the thread's clone is gone too.
        let reader = a.try_clone().unwrap();
        let t = std::thread::spawn(move || (&reader).read(&mut [0u8; 1]).unwrap());
        std::thread::sleep(Duration::from_millis(50));
        a.shutdown(Shutdown::Both).unwrap();
        assert_eq!(t.join().unwrap(), 0);
        assert_eq!((&a).read(&mut [0u8; 1]).unwrap(), 0, "and later ones");
        drop(a);
        assert!(hung_up(&b));
    }

    #[test]
    fn a_reader_that_does_not_read_holds_nobody_up_for_ever() {
        let (a, b) = Stream::pair().unwrap();
        a.set_write_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let big = vec![7u8; 3 * BUFFER as usize];
        assert_eq!(
            (&a).write_all(&big).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        drop(b);
        // One that reads gets all of it.
        let (a, b) = Stream::pair().unwrap();
        let t = std::thread::spawn(move || {
            let mut out = Vec::new();
            (&b).read_to_end(&mut out).unwrap();
            out.len()
        });
        (&a).write_all(&big).unwrap();
        drop(a);
        assert_eq!(t.join().unwrap(), 3 * BUFFER as usize);
    }
}
