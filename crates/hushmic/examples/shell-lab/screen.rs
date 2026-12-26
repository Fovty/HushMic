// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The screen, the mouse and the keyboard, as a user has them.

use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// A place on the desktop with nothing on it.
pub const ASIDE: POINT = POINT { x: 60, y: 480 };

pub fn size() -> (i32, i32) {
    // SAFETY: plain calls.
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

/// So many pixels at 100 % are how many now?
pub fn px(n: i32) -> i32 {
    let mut dpi = (96, 96);
    // SAFETY: plain calls; two numbers to write.
    unsafe {
        let first = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        GetDpiForMonitor(first, MDT_EFFECTIVE_DPI, &mut dpi.0, &mut dpi.1);
    }
    n * dpi.0 as i32 / 96
}

/// The pixels of a part of the screen, as RGB.
pub fn pixels(r: RECT) -> (u32, u32, Vec<u8>) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    // SAFETY: a drawing area and a bitmap of our own, both freed; the
    // buffer has room for every row of the stated size.
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let mine = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, w, h);
        let before = SelectObject(mine, bitmap);
        BitBlt(
            mine,
            0,
            0,
            w,
            h,
            screen,
            r.left,
            r.top,
            SRCCOPY | CAPTUREBLT,
        );
        SelectObject(mine, before);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        GetDIBits(
            mine,
            bitmap,
            0,
            h as u32,
            bgra.as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        );
        DeleteObject(bitmap);
        DeleteDC(mine);
        ReleaseDC(std::ptr::null_mut(), screen);
    }
    let rgb = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0]])
        .collect();
    (w as u32, h as u32, rgb)
}

/// Take a picture of a part of the screen, if pictures are wanted.
pub fn picture(name: &str, r: RECT) {
    keep(&pixels(r), name);
}

/// Keep what [`pixels`] saw.
pub fn keep((w, h, rgb): &(u32, u32, Vec<u8>), name: &str) {
    let Some(to) = super::shot(name) else { return };
    let file = std::fs::File::create(&to).expect("the picture's file");
    let mut png = png::Encoder::new(std::io::BufWriter::new(file), *w, *h);
    png.set_color(png::ColorType::Rgb);
    let mut png = png.write_header().expect("a picture");
    png.write_image_data(rgb).expect("the pixels");
    println!("      {}", to.display());
}

/// `r` with `by` pixels more on each side, within the screen.
pub fn wider(r: RECT, by: i32) -> RECT {
    let (w, h) = size();
    RECT {
        left: (r.left - by).max(0),
        top: (r.top - by).max(0),
        right: (r.right + by).min(w),
        bottom: (r.bottom + by).min(h),
    }
}

pub fn middle(r: RECT) -> POINT {
    POINT {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

fn send(inputs: &[INPUT]) {
    // SAFETY: the inputs with their number and size.
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        )
    };
    assert_eq!(sent as usize, inputs.len(), "SendInput was refused");
}

/// Something of the keyboard: a key by its number in Windows, or 0 and by
/// its number on the keyboard.
fn keyboard(key: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) {
    // SAFETY: plain data, zero is valid for every field.
    let mut i: INPUT = unsafe { std::mem::zeroed() };
    i.r#type = INPUT_KEYBOARD;
    i.Anonymous.ki.wVk = key;
    i.Anonymous.ki.wScan = scan;
    i.Anonymous.ki.dwFlags = flags;
    send(&[i]);
}

fn flags(scan: u16, down: bool) -> KEYBD_EVENT_FLAGS {
    let extended = match scan & 0xff00 {
        0xe000 => KEYEVENTF_EXTENDEDKEY,
        _ => 0,
    };
    extended | if down { 0 } else { KEYEVENTF_KEYUP }
}

/// Press (or let go of) a key, as the keyboard does.
pub fn key(vk: u16, down: bool) {
    // SAFETY: a plain call.
    let scan = unsafe { MapVirtualKeyW(vk.into(), MAPVK_VK_TO_VSC_EX) } as u16;
    keyboard(vk, scan, flags(scan, down));
}

/// The same with the key's number on the keyboard only: Windows says which
/// one that is.
pub fn scan(code: u16, down: bool) {
    keyboard(0, code & 0xff, KEYEVENTF_SCANCODE | flags(code, down));
}

/// Press all of them, in order.
pub fn hold(keys: &[u16]) {
    for k in keys {
        key(*k, true);
    }
}

/// Let go of all of them, the last first.
pub fn let_go(keys: &[u16]) {
    for k in keys.iter().rev() {
        key(*k, false);
    }
}

pub fn tap(keys: &[u16]) {
    hold(keys);
    let_go(keys);
}

/// Type a text, whatever the keyboard's layout.
pub fn type_text(text: &str) {
    for unit in text.encode_utf16() {
        for flags in [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP] {
            keyboard(0, unit, flags);
        }
        super::pause(5);
    }
}

/// Move the mouse, as a hand does: programs hear of it.
pub fn move_to(p: POINT) {
    let (w, h) = size();
    // SAFETY: plain data, zero is valid for every field.
    let mut i: INPUT = unsafe { std::mem::zeroed() };
    i.r#type = INPUT_MOUSE;
    i.Anonymous.mi.dx = (p.x * 65536 + 32768) / w;
    i.Anonymous.mi.dy = (p.y * 65536 + 32768) / h;
    i.Anonymous.mi.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE;
    send(&[i]);
}

fn mouse(flags: MOUSE_EVENT_FLAGS) {
    // SAFETY: plain data, zero is valid for every field.
    let mut i: INPUT = unsafe { std::mem::zeroed() };
    i.r#type = INPUT_MOUSE;
    i.Anonymous.mi.dwFlags = flags;
    send(&[i]);
}

/// Press the left button where the mouse is, or let go of it.
pub fn press(down: bool) {
    mouse(if down {
        MOUSEEVENTF_LEFTDOWN
    } else {
        MOUSEEVENTF_LEFTUP
    });
}

/// Click with the left or the right button.
pub fn click(p: POINT, right: bool) {
    move_to(p);
    super::pause(60);
    let (down, up) = match right {
        false => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        true => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
    };
    for flags in [down, up] {
        mouse(flags);
        super::pause(30);
    }
}

pub fn rect_of(window: HWND) -> RECT {
    // SAFETY: plain data; one struct to write.
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(window, &mut r);
        r
    }
}

/// A window on the screen.
pub struct Shown {
    pub window: HWND,
    pub class: String,
    pub title: String,
}

/// All of them, the one in front first.
pub fn all() -> Vec<Shown> {
    let mut all = Vec::new();
    each(|window| {
        let mut cloak = 0u32;
        // SAFETY: plain calls, one number to write. (Windows' own programs
        // hide a window by a cloak, and it stays "visible".)
        let shown = unsafe {
            let to = (&raw mut cloak).cast();
            DwmGetWindowAttribute(window, DWMWA_CLOAKED as u32, to, 4);
            IsWindowVisible(window) != 0 && cloak == 0
        };
        if shown {
            all.push(Shown {
                window,
                class: class_of(window),
                title: text_of(window, GetWindowTextW),
            });
        }
    });
    all
}

/// Every window, shown or not. (Not `EnumWindows`, which leaves out those
/// of Windows' own programs.)
fn each(mut f: impl FnMut(HWND)) {
    let none = std::ptr::null_mut();
    let mut last: HWND = none;
    // The number is for windows that change places meanwhile.
    for _ in 0..5000 {
        // SAFETY: plain calls; no names.
        last = unsafe { FindWindowExW(none, last, std::ptr::null(), std::ptr::null()) };
        if last.is_null() {
            break;
        }
        f(last);
    }
}

/// One of a window's texts; empty for one that has gone.
fn text_of(window: HWND, ask: unsafe extern "system" fn(HWND, *mut u16, i32) -> i32) -> String {
    let mut text = [0u16; 256];
    // SAFETY: a buffer with its size.
    let len = unsafe { ask(window, text.as_mut_ptr(), text.len() as i32) };
    String::from_utf16_lossy(&text[..len as usize])
}

fn class_of(window: HWND) -> String {
    text_of(window, GetClassNameW)
}

/// HushMic's hidden window, which its icon belongs to: that of the process
/// `pid`, or of any.
pub fn hushmics(pid: Option<u32>) -> Option<HWND> {
    let mut found = None;
    each(|window| {
        let mut its = 0;
        // SAFETY: one number to write.
        unsafe { GetWindowThreadProcessId(window, &mut its) };
        let asked = pid.is_none_or(|p| p == its) && its != std::process::id();
        if asked && class_of(window).starts_with("org.hushmic.") {
            found = Some(window);
        }
    });
    found
}

/// The first shown window with this title.
pub fn titled(title: &str) -> Option<HWND> {
    let is = |w: &Shown| w.title == title;
    all().into_iter().find(is).map(|w| w.window)
}

/// The first shown window of this class.
pub fn window(class: &str) -> Option<HWND> {
    let is = |w: &Shown| w.class == class;
    all().into_iter().find(is).map(|w| w.window)
}

/// Say what is there.
pub fn list() {
    for w in all() {
        let r = rect_of(w.window);
        println!(
            "      {}, {} to {}, {}: {:?} ({})",
            r.left, r.top, r.right, r.bottom, w.title, w.class
        );
    }
}
