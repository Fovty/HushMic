// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The icon next to the clock: put there, kept up to date, brought back when
//! Explorer starts again, taken away at the end; and what a click on it
//! does.
//!
//! Each call about it waits for Explorer, which can be slow, hang or be
//! gone. So they are made on a thread of the icon's own: neither the main
//! loop nor the thread with Windows' messages (which also watches a held
//! key) waits for them.

use super::icon::{self, Set, Taskbar};
use super::menu::Menu;
use super::shell;
use crate::desktop;
use crate::tray::{HushMicTray, Pick, TrayStatus};
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetSystemMetricsForDpi, SetThreadDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NIM_SETFOCUS, NIM_SETVERSION, NINF_KEY, NIN_SELECT, NOTIFYICONDATAW,
    NOTIFYICON_VERSION_4, NOTIFY_ICON_MESSAGE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// How long after Windows refused the icon it is offered again: the first
/// time, and the longest (it doubles). At sign-in the taskbar may come after
/// HushMic; it then also says so, but not every shell does. One that hangs
/// says nothing when it goes on, and shows the state from before until the
/// next try.
const AGAIN: Duration = Duration::from_secs(1);
const AGAIN_MAX: Duration = Duration::from_secs(10);
/// At the end the icon goes within this, or by itself once the mouse is over
/// its place.
const GONE_WITHIN: Duration = Duration::from_secs(1);

/// The icon. It goes with the value.
pub struct Icon {
    tray: Arc<Mutex<HushMicTray>>,
    hand: Sender<Order>,
    there: Arc<AtomicBool>,
}

/// What the icon's thread is asked to do.
enum Order {
    /// Something it shows may have changed: the state, the theme, the scale.
    Look,
    /// Explorer has a new taskbar.
    Taskbar,
    /// The menu was left with the keyboard: the focus goes back to the
    /// taskbar.
    Focus,
    Gone(Sender<()>),
}

/// The same for the thread with the messages.
#[derive(Clone)]
struct Mine {
    tray: Arc<Mutex<HushMicTray>>,
    hand: Sender<Order>,
}

thread_local! {
    /// On the thread with the messages: the icon that is there.
    static MINE: RefCell<Option<Mine>> = const { RefCell::new(None) };
    /// On the same: the menu is open.
    static ASKING: Cell<bool> = const { Cell::new(false) };
}

fn lock(tray: &Mutex<HushMicTray>) -> MutexGuard<'_, HushMicTray> {
    tray.lock().unwrap_or_else(|e| e.into_inner())
}

impl Icon {
    /// Show `tray`'s icon from now on. There may be no taskbar yet: it
    /// appears as soon as there is one.
    pub fn show(tray: HushMicTray) -> Result<Icon, String> {
        let shell = shell::get()?;
        let tray = Arc::new(Mutex::new(tray));
        let (hand, orders) = channel();
        let mine = Mine {
            tray: tray.clone(),
            hand: hand.clone(),
        };
        let there = Arc::new(AtomicBool::new(false));
        let (window, shown) = (shell.window(), tray.clone());
        let mut on_taskbar = OnTaskbar {
            window,
            face: None,
            there: there.clone(),
            again: None,
        };
        std::thread::Builder::new()
            .name("hushmic-icon".into())
            .spawn(move || on_taskbar.keep(&shown, &orders))
            .map_err(|e| format!("no thread for the icon: {e}"))?;
        shell.run(move || MINE.set(Some(mine)));
        let _ = hand.send(Order::Look);
        Ok(Icon { tray, hand, there })
    }

    /// The taskbar has taken it. Otherwise it is offered again until one
    /// does.
    pub fn is_there(&self) -> bool {
        self.there.load(Ordering::Relaxed)
    }

    /// Change what it shows. Never waits for the taskbar.
    pub fn update<R>(&self, f: impl FnOnce(&mut HushMicTray) -> R) -> R {
        let r = f(&mut lock(&self.tray));
        let _ = self.hand.send(Order::Look);
        r
    }
}

impl Drop for Icon {
    fn drop(&mut self) {
        let (done, gone) = channel();
        if self.hand.send(Order::Gone(done)).is_ok() {
            let _ = gone.recv_timeout(GONE_WITHIN);
        }
        if let Ok(shell) = shell::get() {
            shell.run(|| MINE.set(None));
        }
    }
}

// --- the icon's own thread ----------------------------------------------------------

/// All that makes one icon different from another.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Face {
    status: TrayStatus,
    set: Set,
    size: u32,
    tip: String,
}

impl Face {
    fn of(tray: &Mutex<HushMicTray>) -> Face {
        let taskbar = Taskbar {
            light: desktop::taskbar_is_light(),
            contrast: desktop::contrast_theme(),
        };
        let size = size();
        let tray = lock(tray);
        Face {
            status: tray.shown_status(),
            set: icon::set(tray.cfg.tray_icon, tray.icon_style, taskbar),
            size,
            tip: icon::tooltip(&tray.tip()),
        }
    }
}

/// How large the taskbar draws an icon, in pixels. The icons are on the
/// primary screen, whatever the others' scales are.
fn size() -> u32 {
    let mut dpi = (96, 96);
    // SAFETY: plain calls; two numbers to write.
    let size = unsafe {
        let screen = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        GetDpiForMonitor(screen, MDT_EFFECTIVE_DPI, &mut dpi.0, &mut dpi.1);
        GetSystemMetricsForDpi(SM_CXSMICON, dpi.0)
    };
    size.max(16) as u32
}

/// A drawing as the system takes it.
struct Drawing(HICON);

impl Drawing {
    fn of(face: &Face) -> Option<Drawing> {
        let png = icon::picture(icon::file(face.status, face.set), face.size)?;
        let px = face.size as i32;
        // SAFETY: the bytes of a PNG with their number, which it copies;
        // the version every caller gives.
        let icon = unsafe {
            CreateIconFromResourceEx(
                png.as_ptr(),
                png.len() as u32,
                1,
                0x0003_0000,
                px,
                px,
                LR_DEFAULTCOLOR,
            )
        };
        if icon.is_null() {
            eprintln!(
                "[hushmic] tray icon: CreateIconFromResourceEx: {}",
                std::io::Error::last_os_error()
            );
            return None;
        }
        Some(Drawing(icon))
    }
}

impl Drop for Drawing {
    fn drop(&mut self) {
        // SAFETY: made by us; the taskbar has a copy of its own.
        unsafe { DestroyIcon(self.0) };
    }
}

/// What the taskbar has.
struct OnTaskbar {
    /// The window its events go to.
    window: isize,
    /// None: no icon there (that we know of).
    face: Option<Face>,
    there: Arc<AtomicBool>,
    /// Refused: when to try again.
    again: Option<Duration>,
}

/// How long to wait for the next try after one that was refused: longer each
/// time the wait was over (`waited`). A change of the state is a try as well,
/// but no reason to wait longer.
fn next_try(before: Option<Duration>, waited: bool) -> Duration {
    match before {
        None => AGAIN,
        Some(wait) if waited => (wait * 2).min(AGAIN_MAX),
        Some(wait) => wait,
    }
}

impl OnTaskbar {
    fn keep(&mut self, tray: &Mutex<HushMicTray>, orders: &Receiver<Order>) {
        // Real pixels, whatever the program says about itself.
        // SAFETY: a plain call about this thread.
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        loop {
            let first = match self.again {
                None => orders.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(wait) => orders.recv_timeout(wait),
            };
            let (mut next, waited) = match first {
                Ok(order) => (Some(order), false),
                Err(RecvTimeoutError::Timeout) => (Some(Order::Look), true),
                Err(RecvTimeoutError::Disconnected) => return,
            };
            // Several changes at once are one look.
            let (mut new_taskbar, mut focus) = (false, false);
            while let Some(order) = next {
                match order {
                    Order::Look => {}
                    Order::Taskbar => new_taskbar = true,
                    Order::Focus => focus = true,
                    Order::Gone(done) => {
                        self.tell(NIM_DELETE, &self.about());
                        let _ = done.send(());
                        return;
                    }
                }
                next = orders.try_recv().ok();
            }
            self.look(Face::of(tray), new_taskbar, waited);
            if focus {
                self.tell(NIM_SETFOCUS, &self.about());
            }
        }
    }

    fn look(&mut self, face: Face, new_taskbar: bool, waited: bool) {
        if self.face.as_ref() == Some(&face) && !new_taskbar {
            return;
        }
        if self.put(&face, new_taskbar) {
            self.face = Some(face);
            self.again = None;
        } else {
            if self.again.is_none() {
                eprintln!("[hushmic] tray icon: no taskbar takes it yet");
            }
            self.face = None;
            self.again = Some(next_try(self.again, waited));
        }
        self.there.store(self.face.is_some(), Ordering::Relaxed);
    }

    fn put(&self, face: &Face, new_taskbar: bool) -> bool {
        let drawing = Drawing::of(face);
        let mut data = self.about();
        data.uFlags = NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = shell::ICON;
        if let Some(d) = &drawing {
            data.uFlags |= NIF_ICON;
            data.hIcon = d.0;
        }
        let says = |data: &mut NOTIFYICONDATAW, tip: &str| {
            for (to, unit) in data.szTip.iter_mut().zip(tip.encode_utf16()) {
                *to = unit;
            }
        };
        says(&mut data, &face.tip);
        // Windows announces a "new" taskbar also when only the scale has
        // changed, and an answer can get lost: so it may be there although
        // nobody here knows, and cannot be added twice.
        let known = self.face.is_some() && !new_taskbar;
        let there = self.tell(NIM_MODIFY, &data);
        if there && known {
            return true;
        }
        if !there {
            // As long as the icon is there, a screen reader reads the tip it
            // came with before the present one. That is the name alone, not
            // the state HushMic was in then.
            let mut new = data;
            new.szTip = [0; 128];
            says(&mut new, "HushMic");
            if !self.tell(NIM_ADD, &new) || !self.tell(NIM_MODIFY, &data) {
                return false;
            }
        }
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        self.tell(NIM_SETVERSION, &data)
    }

    /// Which icon a call is about.
    fn about(&self) -> NOTIFYICONDATAW {
        // SAFETY: plain data, zero is valid for every field.
        let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        data.cbSize = size_of_val(&data) as u32;
        data.hWnd = self.window as HWND;
        // One icon by its window and number, not by a GUID: Windows ties a
        // GUID to the program's path, and a moved copy would get no icon.
        data.uID = 1;
        data
    }

    fn tell(&self, what: NOTIFY_ICON_MESSAGE, data: &NOTIFYICONDATAW) -> bool {
        // SAFETY: the struct with its size; what it points to outlives the
        // call.
        unsafe { Shell_NotifyIconW(what, data) != 0 }
    }
}

// --- on the thread with the messages ------------------------------------------------

fn order(order: Order) {
    MINE.with_borrow(|m| {
        if let Some(m) = m {
            let _ = m.hand.send(order);
        }
    });
}

/// The theme or the scale may be another one.
pub(super) fn look() {
    order(Order::Look);
}

/// Explorer has started again, or drew its taskbar anew.
pub(super) fn new_taskbar() {
    order(Order::Taskbar);
}

/// Something happened with the icon (`NOTIFYICON_VERSION_4`: the event in
/// the low half of `l`, the place in `w`).
pub(super) fn on_event(window: HWND, w: WPARAM, l: LPARAM) {
    let half = |v: usize, at: u32| i32::from((v >> at) as u16 as i16);
    match (l & 0xffff) as u32 {
        // A double click comes as two clicks, and Enter as two as well. The
        // second one gave the front to the taskbar: the window that opens
        // or is open needs it back.
        NIN_SELECT | NIN_KEYSELECT => pick(Pick::Open),
        WM_CONTEXTMENU => ask(window, (half(w, 0), half(w, 16))),
        _ => {}
    }
}

/// Selected with the keyboard.
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;

fn pick(pick: Pick) {
    let Some(mine) = MINE.with_borrow(Clone::clone) else {
        return;
    };
    // The user clicked on us, so we may come to the front; what comes there
    // is another process of ours, though.
    super::front::pass_on();
    lock(&mine.tray).pick(pick);
    let _ = mine.hand.send(Order::Look);
}

fn ask(window: HWND, at: (i32, i32)) {
    // Its own messages are handled while the menu is open: a second click
    // closes it and must not open another one inside.
    if ASKING.get() {
        return;
    }
    let Some(mine) = MINE.with_borrow(Clone::clone) else {
        return;
    };
    let entries = lock(&mine.tray).entries();
    let menu = match Menu::of(&entries) {
        Ok(m) => m,
        Err(e) => return eprintln!("[hushmic] tray menu: {e}"),
    };
    ASKING.set(true);
    let picked = menu.ask(window, at);
    ASKING.set(false);
    match picked {
        Some(p) => pick(p),
        // Closed by a click elsewhere, the focus is there already.
        // SAFETY: a plain call.
        None if unsafe { GetForegroundWindow() } == window => order(Order::Focus),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_icon_is_offered_again_soon_whatever_changes_meanwhile() {
        let mut wait = None;
        let mut again = |waited| {
            wait = Some(next_try(wait, waited));
            wait.unwrap().as_secs()
        };
        assert_eq!(again(false), 1);
        for _ in 0..20 {
            assert_eq!(again(false), 1, "the state changed");
        }
        let each = [(); 6].map(|()| again(true));
        assert_eq!(each, [2, 4, 8, 10, 10, 10]);
        assert_eq!(again(false), 10);
    }
}
