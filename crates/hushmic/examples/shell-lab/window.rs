// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! A window of the lab's own, to be in front, to own dialogs, to be raised.

use super::{pause, screen, until};
use hushmic::sys::wide;
use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::sync::Mutex;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{GetStockObject, WHITE_BRUSH};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_LWIN;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const HANG: u32 = WM_APP + 1;
const PLAY: u32 = WM_APP + 2;
static DRAGGED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

pub struct Window(pub isize);

impl Window {
    /// Its left upper corner is at `x` and 60. It has a thread of its own,
    /// and is there until the program ends.
    pub fn show(title: &str, x: i32) -> Window {
        let (ready, there) = channel();
        let title = title.to_string();
        std::thread::spawn(move || {
            let (class, title) = (wide("shell-lab"), wide(&title));
            // SAFETY: plain data and NUL-terminated names that outlive the
            // calls; this thread serves the window's messages.
            unsafe {
                let mut c: WNDCLASSW = std::mem::zeroed();
                c.lpfnWndProc = Some(on_message);
                c.hInstance = GetModuleHandleW(std::ptr::null());
                c.lpszClassName = class.as_ptr();
                c.hbrBackground = GetStockObject(WHITE_BRUSH);
                c.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
                RegisterClassW(&c);
                let none = std::ptr::null_mut();
                let w = CreateWindowExW(
                    0,
                    class.as_ptr(),
                    title.as_ptr(),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    x,
                    60,
                    500,
                    300,
                    none,
                    none,
                    c.hInstance,
                    std::ptr::null(),
                );
                ready.send(w as isize).unwrap();
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, none, 0, 0) > 0 {
                    DispatchMessageW(&msg);
                }
            }
        });
        Window(there.recv().expect("a window"))
    }

    /// Its thread does nothing any more.
    pub fn hang(&self) {
        // SAFETY: our own message; no pointers.
        unsafe { PostMessageW(self.0 as HWND, HANG, 0, 0) };
    }

    /// Its thread looks at its messages only between two pictures, as a game
    /// does: the window takes that long to come to the front, and meanwhile
    /// none is there.
    pub fn play(&self) {
        // SAFETY: as above.
        unsafe { PostMessageW(self.0 as HWND, PLAY, 0, 0) };
    }

    /// Whoever presses the mouse button on a window of the lab from now on
    /// drags these.
    pub fn drags(&self, paths: &[PathBuf]) {
        *DRAGGED.lock().unwrap() = paths.to_vec();
    }

    /// It has not been closed.
    pub fn is_there(&self) -> bool {
        // SAFETY: a plain call.
        unsafe { IsWindow(self.0 as HWND) != 0 }
    }

    pub fn is_in_front(&self) -> bool {
        // SAFETY: a plain call.
        unsafe { GetForegroundWindow() as isize == self.0 }
    }

    /// Click on it, as a user does: as soon as one can, for another window
    /// that covers it may be about to go.
    pub fn bring_to_front(&self) {
        until("the window is in front", || self.click());
        pause(100);
    }

    /// The same for one of many times: without a word, and with no more than
    /// a second for it.
    pub fn swap_in(&self) -> bool {
        (0..5).any(|_| self.click())
    }

    /// Whether it is in front now.
    fn click(&self) -> bool {
        if let Some(at) = self.uncovered().filter(|_| !self.is_in_front()) {
            screen::click(at, false);
        }
        self.is_in_front()
    }

    /// A place in it that no other window covers.
    pub fn uncovered(&self) -> Option<POINT> {
        let r = screen::rect_of(self.0 as HWND);
        // below the title, with its buttons, and off the edges
        let across = (r.left + 20..r.right - 20).step_by(20);
        let points =
            across.flat_map(|x| (r.top + 50..r.bottom - 20).step_by(20).map(move |y| (x, y)));
        points
            .map(|(x, y)| POINT { x, y })
            // SAFETY: a plain call.
            .find(|p| unsafe { WindowFromPoint(*p) } as isize == self.0)
    }
}

/// Every window goes to the taskbar: the terminal this runs in covers the
/// screen.
pub fn clear() {
    screen::tap(&[VK_LWIN, b'M' as u16]);
    pause(700);
}

unsafe extern "system" fn on_message(w: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    if m == HANG {
        pause(3_600_000);
    }
    if m == PLAY {
        play();
    }
    if m == WM_LBUTTONDOWN {
        let paths = std::mem::take(&mut *DRAGGED.lock().unwrap());
        if !paths.is_empty() {
            println!("      dragged: {:?}", drag(w, &paths));
        }
    }
    // SAFETY: the message as it came.
    unsafe { DefWindowProcW(w, m, a, b) }
}

fn play() -> ! {
    loop {
        // SAFETY: plain data, and the messages of this thread.
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
        }
        pause(33);
    }
}

/// Drag files as File Explorer does, until the button is let go.
fn drag(from: HWND, paths: &[PathBuf]) -> windows::core::Result<u32> {
    use windows::core::HSTRING;
    use windows::Win32::System::Com::IDataObject;
    use windows::Win32::System::Ole::{OleInitialize, DROPEFFECT_COPY};
    use windows::Win32::UI::Shell::*;
    // SAFETY: plain calls on objects of this thread. The names' lists are
    // left to the end of the program.
    unsafe {
        OleInitialize(None)?;
        let mut items = Vec::new();
        for path in paths {
            let mut item = std::ptr::null_mut();
            SHParseDisplayName(&HSTRING::from(path.as_path()), None, &mut item, 0, None)?;
            items.push(item.cast_const());
        }
        let all: IShellItemArray = SHCreateShellItemArrayFromIDLists(&items)?;
        let data: IDataObject = all.BindToHandler(None, &BHID_DataObject)?;
        let from = windows::Win32::Foundation::HWND(from);
        Ok(SHDoDragDrop(Some(from), &data, None, DROPEFFECT_COPY)?.0)
    }
}
