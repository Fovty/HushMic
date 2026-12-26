// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The sound thread: one thread reads what the driver asks, answers at the
//! time a microphone would, and asks the source for the sound just then.
//! While nobody listens it sleeps until something comes in: no timer runs.

use super::sys::{self, failed, now, Handle, Timer};
use crate::session::{Counts, Question, Session};
use crate::Source;
use std::io::{self, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::os::windows::io::AsRawSocket;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::thread::JoinHandle;
use windows::core::w;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Networking::WinSock::{
    WSAEnumNetworkEvents, WSAEventSelect, FD_CLOSE, FD_READ, FD_WRITE, SOCKET, WSAEVENT,
    WSANETWORKEVENTS,
};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW,
};

/// So much may wait to be sent. The driver takes everything at once; one
/// that does not is dead.
const UNSENT: usize = 1 << 20;

/// What others see of the thread.
#[derive(Default)]
pub struct Seen {
    /// The connection is over.
    pub over: AtomicBool,
    /// As in [`Counts`].
    transfers: AtomicU64,
    gaps: AtomicU64,
    restarts: AtomicU64,
    pub asked: AtomicU64,
    /// To the thread: how much the device's clock is off, ppm.
    pub ppm: AtomicI32,
}

impl Seen {
    fn tell(&self, c: Counts) {
        self.transfers.store(c.transfers, Relaxed);
        self.gaps.store(c.gaps, Relaxed);
        self.restarts.store(c.restarts, Relaxed);
        self.asked.store(c.asked, Relaxed);
    }

    pub fn counts(&self) -> Counts {
        Counts {
            transfers: self.transfers.load(Relaxed),
            gaps: self.gaps.load(Relaxed),
            restarts: self.restarts.load(Relaxed),
            asked: self.asked.load(Relaxed),
        }
    }
}

/// The device's side of a connection, served until the driver closes it or
/// the value goes.
pub struct Serving {
    thread: Option<JoinHandle<Vec<Question>>>,
    stop: Arc<Handle>,
    pub seen: Arc<Seen>,
}

impl Serving {
    pub fn start(
        stream: TcpStream,
        session: Session,
        source: Box<dyn Source>,
    ) -> io::Result<Serving> {
        let stop = Arc::new(sys::event()?);
        let seen = Arc::new(Seen::default());
        let line = Line::new(stream)?;
        let timer = Timer::new()?;
        let (s, t) = (stop.clone(), seen.clone());
        let thread = std::thread::Builder::new()
            .name("usb microphone".into())
            .spawn(move || {
                // Also when the source panics.
                struct Over(Arc<Seen>);
                impl Drop for Over {
                    fn drop(&mut self) {
                        self.0.over.store(true, Relaxed);
                    }
                }
                let _over = Over(t.clone());
                serve(&line, session, source, &timer, &s, &t)
            })?;
        Ok(Serving {
            thread: Some(thread),
            stop,
            seen,
        })
    }

    /// Ends it, if the driver did not, and says what Windows asked. None: the
    /// source panicked.
    pub fn stop(mut self) -> Option<Vec<Question>> {
        self.end()
    }

    fn end(&mut self) -> Option<Vec<Question>> {
        sys::set(&self.stop);
        self.thread.take()?.join().ok()
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        self.end();
    }
}

/// The connection, and the event that says something happened on it.
struct Line {
    stream: TcpStream,
    event: Handle,
}

impl Line {
    fn new(stream: TcpStream) -> io::Result<Line> {
        // An answer goes out when it is due, not when more came together.
        stream.set_nodelay(true)?;
        let line = Line {
            stream,
            event: sys::event()?,
        };
        // SAFETY: an open socket and an open event. From here on no call on
        // the socket waits.
        let r = unsafe {
            let happened = (FD_READ | FD_WRITE | FD_CLOSE) as i32;
            WSAEventSelect(line.socket(), Some(line.wsa_event()), happened)
        };
        if r != 0 {
            return Err(failed("WSAEventSelect", windows::core::Error::from_win32()));
        }
        Ok(line)
    }

    fn socket(&self) -> SOCKET {
        SOCKET(self.stream.as_raw_socket() as usize)
    }

    fn wsa_event(&self) -> WSAEVENT {
        WSAEVENT(self.event.0 .0 as isize)
    }

    /// Looks at the event and resets it. What happened is found out by
    /// reading and writing.
    fn seen(&self) {
        let mut events = WSANETWORKEVENTS::default();
        // SAFETY: an open socket, its event, a structure to write to.
        unsafe {
            WSAEnumNetworkEvents(self.socket(), self.wsa_event(), &mut events);
        }
    }
}

/// Multimedia priority for the thread that has it.
struct ProAudio(windows::core::Result<HANDLE>);

impl ProAudio {
    fn new() -> ProAudio {
        let mut task = 0;
        // SAFETY: a constant text; writes the one number.
        ProAudio(unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) })
    }
}

impl Drop for ProAudio {
    fn drop(&mut self) {
        if let Ok(h) = self.0 {
            // SAFETY: from the call above, on the same thread.
            unsafe {
                let _ = AvRevertMmThreadCharacteristics(h);
            }
        }
    }
}

fn serve(
    line: &Line,
    mut session: Session,
    mut source: Box<dyn Source>,
    timer: &Timer,
    stop: &Handle,
    seen: &Seen,
) -> Vec<Question> {
    let _priority = ProAudio::new();
    let mut buf = [0; 16 * 1024];
    let wakes: [HANDLE; 3] = [stop.0, line.event.0, timer.handle()];
    // An error on the line, or nonsense from it, is the end of the
    // connection, which the owner sees in `over`.
    let mut turn = |session: &mut Session, source: &mut dyn Source| -> io::Result<bool> {
        session.set_ppm(seen.ppm.load(Relaxed));
        loop {
            match (&line.stream).read(&mut buf) {
                Ok(0) => return Ok(false),
                Ok(n) if session.received(now(), &buf[..n]).is_err() => return Ok(false),
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        session.tick(now(), source);
        while !session.unsent().is_empty() {
            match (&line.stream).write(session.unsent()) {
                Ok(n) => session.sent(n),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        if session.unsent().len() > UNSENT {
            return Ok(false);
        }
        seen.tell(session.counts());
        // An old alarm that still goes off costs one more turn, nothing
        // else.
        if let Some(at) = session.wake() {
            timer.set(at.saturating_sub(now()))?;
        }
        match sys::wait(&wakes, None)? {
            Some(0) => return Ok(false),
            Some(1) => line.seen(),
            _ => {}
        }
        Ok(true)
    };
    while let Ok(true) = turn(&mut session, &mut *source) {}
    session.end(&mut *source);
    session.questions()
}
