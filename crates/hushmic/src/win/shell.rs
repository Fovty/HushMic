// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The thread that hears what Windows tells programs. A click on the tray
//! icon, a shortcut's key, another theme, the session's end, sleep and the
//! lock screen all arrive as messages to a window: one hidden window takes
//! them all, on one thread that does nothing else.
//!
//! That thread waits for nobody. What it hears goes into channels that never
//! block, and calls that may take long (Explorer's) are made elsewhere
//! (`taskbar.rs`), so that the release of a held key and the end of the
//! session are heard in time. It is started by whoever needs it first and
//! ends with the process.

use super::{identity, shortcuts, taskbar};
use crate::sys::{self, failed, wide};
use crate::{desktop, session_end};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io;
use std::sync::mpsc::channel;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Power::RegisterSuspendResumeNotification;
use windows_sys::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows_sys::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// What the tray icon tells its window (`taskbar.rs`).
pub(super) const ICON: u32 = WM_APP + 1;
/// Work is waiting ([`Shell::run`]).
const WORK: u32 = WM_APP + 2;

/// The thread makes a window and is there: much longer than it ever takes.
const START_WITHIN: Duration = Duration::from_secs(10);

/// What happened to the computer that is more than the desktop's business.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    /// It goes to sleep, within two seconds.
    Sleep,
    /// It is back. Devices may follow only a little later.
    Wake,
    /// The screen is locked, or somebody else has it.
    Lock,
    /// The user is back at it.
    Unlock,
}

/// Whether the user is at this session, and when they last came back to it.
struct Seat {
    here: bool,
    back: Option<Instant>,
}

impl Seat {
    fn heard(&mut self, m: Moment, now: Instant) {
        match m {
            Moment::Lock => self.here = false,
            Moment::Unlock => (self.here, self.back) = (true, Some(now)),
            Moment::Sleep | Moment::Wake => {}
        }
    }

    fn here_for(&self, now: Instant) -> Option<Duration> {
        let since = |t| now.saturating_duration_since(t);
        self.here.then(|| self.back.map_or(Duration::MAX, since))
    }
}

static SEAT: Mutex<Seat> = Mutex::new(Seat {
    here: true,
    back: None,
});

fn seat() -> std::sync::MutexGuard<'static, Seat> {
    SEAT.lock().unwrap_or_else(|e| e.into_inner())
}

/// How long the user has been at this session. None: the screen is locked,
/// or somebody else has it. Nobody asks before the thread is there: until
/// then the user counts as at it.
pub fn here_for() -> Option<Duration> {
    seat().here_for(Instant::now())
}

type Job = Box<dyn FnOnce() + Send>;
type Hearer = Box<dyn Fn(Moment)>;

/// The way to the thread.
pub struct Shell {
    /// An `HWND`, which only its own thread may do more with than post.
    window: isize,
}

static JOBS: Mutex<VecDeque<Job>> = Mutex::new(VecDeque::new());

impl Shell {
    pub fn window(&self) -> isize {
        self.window
    }

    /// Run `f` on the thread, after what was asked before. Does not wait.
    pub fn run(&self, f: impl FnOnce() + Send + 'static) {
        jobs().push_back(Box::new(f));
        // SAFETY: a window that lives as long as the process; no pointers.
        unsafe { PostMessageW(self.window as HWND, WORK, 0, 0) };
    }
}

fn jobs() -> std::sync::MutexGuard<'static, VecDeque<Job>> {
    JOBS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The thread, started now if it is not there yet.
pub fn get() -> Result<&'static Shell, String> {
    static SHELL: OnceLock<Shell> = OnceLock::new();
    static STARTING: Mutex<()> = Mutex::new(());
    if let Some(s) = SHELL.get() {
        return Ok(s);
    }
    let _one = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = SHELL.get() {
        return Ok(s);
    }
    let (ready, started) = channel();
    std::thread::Builder::new()
        .name("hushmic-shell".into())
        .spawn(move || match window() {
            Ok(w) => {
                let _ = ready.send(Ok(w as isize));
                serve();
            }
            Err(e) => {
                let _ = ready.send(Err(e.to_string()));
            }
        })
        .map_err(|e| format!("no thread for Windows' messages: {e}"))?;
    let window = started
        .recv_timeout(START_WITHIN)
        .map_err(|_| "no window for Windows' messages in time".to_string())??;
    Ok(SHELL.get_or_init(|| Shell { window }))
}

/// Hear of every [`Moment`] from now on. `f` runs on the thread with the
/// messages: it passes the word on and returns.
pub fn on_moment(f: impl Fn(Moment) + Send + 'static) -> Result<(), String> {
    get()?.run(move || HEARERS.with_borrow_mut(|h| h.push(Box::new(f))));
    Ok(())
}

// --- on the thread ------------------------------------------------------------------

thread_local! {
    static HEARERS: RefCell<Vec<Hearer>> = const { RefCell::new(Vec::new()) };
    static POWER: RefCell<Power> = const { RefCell::new(Power { asleep: false, woke: None }) };
    static SESSION: RefCell<Session> = const { RefCell::new(Session { locked: false, away: false }) };
    /// The number of the message a new taskbar is announced with.
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
}

/// Sleep and waking up. Windows tells the hidden window both twice: as every
/// window, and because it asked (which a laptop that only pretends to sleep
/// needs).
struct Power {
    asleep: bool,
    woke: Option<Instant>,
}

impl Power {
    fn heard(&mut self, event: u32, now: Instant) -> Option<Moment> {
        match event {
            PBT_APMSUSPEND if !self.asleep => {
                self.asleep = true;
                Some(Moment::Sleep)
            }
            // Also without a word before: an empty battery gives none.
            PBT_APMRESUMEAUTOMATIC => {
                let slept = std::mem::take(&mut self.asleep);
                let said = self
                    .woke
                    .is_some_and(|t| now.duration_since(t) < Duration::from_secs(2));
                (slept || !said).then(|| {
                    self.woke = Some(now);
                    Moment::Wake
                })
            }
            _ => None,
        }
    }
}

/// Whether the user is at this session. A lock screen, another user on the
/// same screen and a remote connection that ended are one to us: nobody
/// uses its keys.
struct Session {
    locked: bool,
    /// Without a screen.
    away: bool,
}

impl Session {
    fn heard(&mut self, event: u32) -> Option<Moment> {
        let here = !(self.locked || self.away);
        match event {
            WTS_SESSION_LOCK => self.locked = true,
            WTS_SESSION_UNLOCK => self.locked = false,
            WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => self.away = true,
            WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => self.away = false,
            _ => return None,
        }
        match (here, !(self.locked || self.away)) {
            (true, false) => Some(Moment::Lock),
            (false, true) => Some(Moment::Unlock),
            // Started behind the lock screen (Windows signs in by itself
            // after an update), nobody had heard of it.
            (true, true) if event == WTS_SESSION_UNLOCK => Some(Moment::Unlock),
            _ => None,
        }
    }
}

/// The hidden window. A real top-level one: windows made for messages only
/// get none of those that go to all.
fn window() -> io::Result<HWND> {
    let names = identity::names();
    let (class, title) = (wide(&names.app), wide(&names.name));
    // SAFETY: plain data, zero is valid for every field.
    let mut c: WNDCLASSW = unsafe { std::mem::zeroed() };
    c.lpfnWndProc = Some(on_message);
    c.lpszClassName = class.as_ptr();
    // SAFETY: plain calls with NUL-terminated names that outlive them; the
    // window is this thread's.
    unsafe {
        // Menus and sizes in real pixels, whatever the program says of
        // itself.
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        c.hInstance = GetModuleHandleW(std::ptr::null());
        // It is there already where an attempt before this one got no
        // window.
        if RegisterClassW(&c) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(failed("RegisterClassW"));
        }
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            c.hInstance,
            std::ptr::null(),
        );
        if window.is_null() {
            return Err(failed("CreateWindowExW"));
        }
        let created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        TASKBAR_CREATED.set(created);
        // Explorer may not send to a program that runs as administrator,
        // unless it says so.
        ChangeWindowMessageFilterEx(window, created, MSGFLT_ALLOW, std::ptr::null_mut());
        // Without these two the rest works all the same.
        if WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION) == 0 {
            let e = failed("WTSRegisterSessionNotification");
            eprintln!("[hushmic] the lock screen will not be heard of: {e}");
        }
        if RegisterSuspendResumeNotification(window as _, DEVICE_NOTIFY_WINDOW_HANDLE) == 0 {
            let e = failed("RegisterSuspendResumeNotification");
            eprintln!("[hushmic] sleep may not be heard of: {e}");
        }
        Ok(window)
    }
}

fn serve() {
    // SAFETY: plain data, zero is valid for every field.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: one message to write, handed on as it is.
        unsafe {
            match GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) {
                // Nobody here asks the loop to end: it is how somebody
                // outside asks a program to.
                0 => {
                    sys::request_end();
                }
                -1 => std::thread::sleep(Duration::from_millis(10)),
                _ => {
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}

/// Go on hearing messages until `until`: for one that must not be answered
/// before.
pub(crate) fn serve_until(until: Instant) {
    // SAFETY: plain data, zero is valid for every field.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        // SAFETY: no handles to wait for; one message to write.
        unsafe {
            MsgWaitForMultipleObjectsEx(
                0,
                std::ptr::null(),
                left.as_millis() as u32 + 1,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
        }
    }
}

fn run_jobs() {
    loop {
        // Not held while it runs: a job may ask for another.
        let Some(job) = jobs().pop_front() else {
            return;
        };
        job();
    }
}

fn tell(m: Option<Moment>) {
    let Some(m) = m else { return };
    seat().heard(m, Instant::now());
    shortcuts::on_moment(m);
    HEARERS.with_borrow(|all| {
        for f in all {
            f(m);
        }
    });
}

unsafe extern "system" fn on_message(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WORK => run_jobs(),
        ICON => taskbar::on_event(window, w, l),
        WM_HOTKEY => shortcuts::on_key(w, l),
        WM_TIMER => shortcuts::on_time(w),
        // The theme, the animations, the contrast; the screens and their
        // scale.
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE | WM_DISPLAYCHANGE
        | WM_DPICHANGED => {
            desktop::look_again();
            taskbar::look();
        }
        WM_QUERYENDSESSION => {
            // Nobody waits for HushMic.
            session_end::asked();
            return 1;
        }
        WM_ENDSESSION => session_end::answered(w != 0),
        WM_POWERBROADCAST => {
            tell(POWER.with_borrow_mut(|p| p.heard(w as u32, Instant::now())));
            return 1;
        }
        WM_WTSSESSION_CHANGE => tell(SESSION.with_borrow_mut(|s| s.heard(w as u32))),
        // How programs are asked to end from outside (`taskkill`, a setup
        // that replaces files).
        WM_CLOSE => {
            sys::request_end();
        }
        m if m != 0 && m == TASKBAR_CREATED.get() => taskbar::new_taskbar(),
        // SAFETY: the message as it came.
        _ => return unsafe { DefWindowProcW(window, message, w, l) },
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_and_waking_up_are_said_once() {
        let mut p = Power {
            asleep: false,
            woke: None,
        };
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        assert_eq!(p.heard(PBT_APMSUSPEND, t), Some(Moment::Sleep));
        assert_eq!(p.heard(PBT_APMSUSPEND, ms(1)), None);
        assert_eq!(
            p.heard(PBT_APMRESUMEAUTOMATIC, ms(5000)),
            Some(Moment::Wake)
        );
        assert_eq!(p.heard(PBT_APMRESUMEAUTOMATIC, ms(5010)), None);
        // the user moved the mouse: not another waking up
        assert_eq!(p.heard(PBT_APMRESUMESUSPEND, ms(5020)), None);
        // asleep again at once
        assert_eq!(p.heard(PBT_APMSUSPEND, ms(5500)), Some(Moment::Sleep));
        assert_eq!(
            p.heard(PBT_APMRESUMEAUTOMATIC, ms(6000)),
            Some(Moment::Wake)
        );
        // the battery ran out: no word before
        assert_eq!(
            p.heard(PBT_APMRESUMEAUTOMATIC, ms(90_000)),
            Some(Moment::Wake)
        );
    }

    #[test]
    fn who_is_not_at_the_screen_has_locked_it() {
        let run = |events: &[u32]| -> Vec<Moment> {
            let mut s = Session {
                locked: false,
                away: false,
            };
            events.iter().filter_map(|e| s.heard(*e)).collect()
        };
        let both = [Moment::Lock, Moment::Unlock];
        assert_eq!(run(&[WTS_SESSION_LOCK, WTS_SESSION_UNLOCK]), both);
        // another user signs in and out meanwhile
        assert_eq!(
            run(&[
                WTS_SESSION_LOCK,
                WTS_CONSOLE_DISCONNECT,
                WTS_CONSOLE_CONNECT,
                WTS_SESSION_UNLOCK
            ]),
            both
        );
        // taken over from another computer
        assert_eq!(run(&[WTS_CONSOLE_DISCONNECT, WTS_REMOTE_CONNECT]), both);
        assert_eq!(run(&[WTS_SESSION_UNLOCK]), [Moment::Unlock]);
        assert_eq!(run(&[WTS_CONSOLE_CONNECT, WTS_SESSION_LOGON]), []);
    }

    #[test]
    fn how_long_the_user_is_back() {
        let mut s = Seat {
            here: true,
            back: None,
        };
        let t = Instant::now();
        let at = |n| t + Duration::from_secs(n);
        assert_eq!(s.here_for(t), Some(Duration::MAX), "never away");
        // The computer sleeps and wakes up behind the lock screen.
        for m in [Moment::Sleep, Moment::Lock, Moment::Wake] {
            s.heard(m, at(1));
        }
        assert_eq!(s.here_for(at(60)), None);
        s.heard(Moment::Unlock, at(60));
        assert_eq!(s.here_for(at(67)), Some(Duration::from_secs(7)));
        // Without a lock screen nobody was away.
        s.heard(Moment::Sleep, at(70));
        s.heard(Moment::Wake, at(90));
        assert_eq!(s.here_for(at(91)), Some(Duration::from_secs(31)));
    }

    #[test]
    fn a_window_can_be_made_after_an_attempt_that_failed() {
        for _ in 0..2 {
            let w = window().unwrap();
            // SAFETY: this thread's own window.
            assert_ne!(unsafe { DestroyWindow(w) }, 0);
        }
    }

    #[test]
    fn work_runs_in_its_order_on_the_shells_thread() {
        let (tx, rx) = channel();
        let shell = get().unwrap();
        for i in 0..100 {
            let tx = tx.clone();
            shell.run(move || {
                // one more from inside, which comes after the others
                if i == 0 {
                    let tx = tx.clone();
                    get().unwrap().run(move || tx.send(100).unwrap());
                }
                tx.send(i).unwrap();
            });
        }
        let ran: Vec<i32> = (0..101)
            .map(|_| rx.recv_timeout(Duration::from_secs(20)).unwrap())
            .collect();
        assert_eq!(ran.iter().filter(|i| **i < 100).count(), 100);
        assert!(ran.iter().filter(|i| **i < 100).is_sorted());
        assert!(ran.contains(&100));
    }

    #[test]
    fn what_windows_sends_is_passed_on() {
        let (tx, rx) = channel();
        on_moment(move |m| tx.send(m).unwrap()).unwrap();
        let shell = get().unwrap();
        // what is sent overtakes what is posted: the hearer is to be there
        let (ready, there) = channel();
        shell.run(move || ready.send(()).unwrap());
        there.recv_timeout(Duration::from_secs(20)).unwrap();
        for (message, w) in [
            (WM_POWERBROADCAST, PBT_APMSUSPEND),
            (WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC),
            (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK),
            (WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK),
        ] {
            // SAFETY: our own window; no pointers.
            unsafe { SendMessageW(shell.window() as HWND, message, w as usize, 0) };
        }
        let heard: Vec<Moment> = (0..4)
            .map(|_| rx.recv_timeout(Duration::from_secs(20)).unwrap())
            .collect();
        assert_eq!(
            heard,
            [Moment::Sleep, Moment::Wake, Moment::Lock, Moment::Unlock]
        );
    }
}
