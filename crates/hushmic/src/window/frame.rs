// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What Windows shows around the page: where the window opens, its icon in
//! the title bar and on the taskbar, and that title bar's theme.

use super::fit_to;
use eframe::egui::{Rect, Vec2};

/// A screen and a new window on it, in pixels.
struct Opening {
    screen: Vec2,
    /// The screen without the taskbar.
    free: Rect,
    /// Pixels in a point.
    scale: f32,
    /// The window's content, and what its title bar and borders add.
    content: Vec2,
    around: Vec2,
}

impl Opening {
    /// Where the window goes: in the middle of what the taskbar leaves free,
    /// and no larger than that.
    fn place(&self) -> Rect {
        let points = self.content / self.scale;
        let content = fit_to(Some(self.screen / self.scale), points.into()) * self.scale;
        let size = (content.round() + self.around).min(self.free.size());
        let margin = (self.free.size() - size) / 2.0;
        Rect::from_min_size(self.free.min + margin.floor(), size)
    }
}

#[cfg(windows)]
pub use system::{handle, keep_theme, open, Icons};

#[cfg(windows)]
mod system {
    use super::Opening;
    use eframe::egui::{pos2, Rect};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    pub fn handle(window: &impl HasWindowHandle) -> Option<HWND> {
        match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(w) => Some(w.hwnd.get() as HWND),
            _ => None,
        }
    }

    /// Put the new window, which is not shown yet, in its place. Left to
    /// itself, Windows opens each window a little below the one before, and
    /// its lower end lands behind the taskbar.
    pub fn open(window: &impl HasWindowHandle) {
        let Some(hwnd) = handle(window) else {
            return;
        };
        let rect = |r: &RECT| {
            let [left, top, right, bottom] = [r.left, r.top, r.right, r.bottom].map(|v| v as f32);
            Rect::from_min_max(pos2(left, top), pos2(right, bottom))
        };
        let mut on = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (mut outer, mut inner) = (RECT::default(), RECT::default());
        // SAFETY: plain calls on the live window of this thread, writing
        // into the three values above.
        let (dpi, known) = unsafe {
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            (
                GetDpiForWindow(hwnd),
                GetMonitorInfoW(monitor, &mut on) != 0
                    && GetWindowRect(hwnd, &mut outer) != 0
                    && GetClientRect(hwnd, &mut inner) != 0,
            )
        };
        if dpi == 0 || !known {
            return;
        }
        let content = rect(&inner).size();
        let at = Opening {
            screen: rect(&on.rcMonitor).size(),
            free: rect(&on.rcWork),
            scale: dpi as f32 / 96.0,
            content,
            around: rect(&outer).size() - content,
        }
        .place();
        // SAFETY: a plain call on the same window.
        unsafe {
            SetWindowPos(
                hwnd,
                null_mut(),
                at.left() as i32,
                at.top() as i32,
                at.width() as i32,
                at.height() as i32,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }

    /// The title bar keeps the theme the page asked for. winit does not
    /// remember it: with the next change of any of Windows' settings, such
    /// as the screen's scale, it gives the bar the system's theme again.
    pub fn keep_theme(window: &impl HasWindowHandle) {
        if let Some(hwnd) = handle(window) {
            // SAFETY: a plain call on the live window of this thread, with
            // a function of this program.
            unsafe { SetWindowSubclass(hwnd, Some(past_winit), 1, 0) };
        }
    }

    /// What the window is told goes on to winit, but that Windows' settings
    /// changed: the theme is all winit does with it, and the page has its
    /// own from the daemon.
    unsafe extern "system" fn past_winit(
        hwnd: HWND,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        // SAFETY: Windows' own values, handed on.
        unsafe {
            if msg == WM_SETTINGCHANGE {
                DefWindowProcW(hwnd, msg, w, l)
            } else {
                DefSubclassProc(hwnd, msg, w, l)
            }
        }
    }

    /// The first icon in hushmic.exe, which the desktop shows for it too.
    const OURS: u16 = 1;

    /// The window's icons, in the sizes its screen asks for. The program's
    /// file has a drawing for each; the large one made smaller, as eframe
    /// would do it, is a smudge at 16 pixels.
    #[derive(Default)]
    pub struct Icons {
        dpi: u32,
        shown: Vec<Icon>,
    }

    struct Icon(HICON);

    impl Drop for Icon {
        fn drop(&mut self) {
            // SAFETY: made by LoadImageW without LR_SHARED, and ours.
            unsafe { DestroyIcon(self.0) };
        }
    }

    impl Icons {
        /// Called every frame: the window can move to a screen of another
        /// scale.
        pub fn fit(&mut self, window: &impl HasWindowHandle) {
            let Some(hwnd) = handle(window) else {
                return;
            };
            // SAFETY: a plain call on the live window.
            let dpi = unsafe { GetDpiForWindow(hwnd) };
            if dpi == self.dpi {
                return;
            }
            self.dpi = dpi;
            let new = [
                (SM_CXICON, ICON_BIG, GCLP_HICON),
                (SM_CXSMICON, ICON_SMALL, GCLP_HICONSM),
            ]
            .into_iter()
            .filter_map(|(size, which, of_class)| {
                // SAFETY: plain calls; the number stands for a name.
                let icon = unsafe {
                    let size = GetSystemMetricsForDpi(size, dpi);
                    let name = usize::from(OURS) as *const u16;
                    LoadImageW(GetModuleHandleW(null()), name, IMAGE_ICON, size, size, 0)
                };
                if icon.is_null() {
                    return None;
                }
                // The taskbar asks the window for its icon but does not wait
                // for one that is busy drawing: it takes the icon of the
                // window's class then.
                // SAFETY: the icon lives until the next two are set, or as
                // long as the window.
                unsafe {
                    SendMessageW(hwnd, WM_SETICON, which as usize, icon as isize);
                    SetClassLongPtrW(hwnd, of_class, icon as isize);
                }
                Some(Icon(icon))
            })
            .collect();
            self.shown = new;
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use raw_window_handle::{Win32WindowHandle, WindowHandle};
        use std::num::NonZeroIsize;
        use std::sync::atomic::{AtomicUsize, Ordering};

        static SETTINGS: AtomicUsize = AtomicUsize::new(0);
        static OTHERS: AtomicUsize = AtomicUsize::new(0);

        /// In winit's place.
        unsafe extern "system" fn behind(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            match msg {
                WM_SETTINGCHANGE => SETTINGS.fetch_add(1, Ordering::Relaxed),
                WM_APP => OTHERS.fetch_add(1, Ordering::Relaxed),
                _ => 0,
            };
            // SAFETY: Windows' own values, handed on.
            unsafe { DefWindowProcW(h, msg, w, l) }
        }

        #[test]
        fn winit_is_not_told_that_the_settings_changed() {
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            // SAFETY: a hidden window of this thread, gone at the end.
            unsafe {
                let (name, none) = (class.as_ptr(), null_mut());
                let at = CW_USEDEFAULT;
                let hwnd = CreateWindowExW(
                    0,
                    name,
                    null(),
                    WS_OVERLAPPEDWINDOW,
                    at,
                    at,
                    200,
                    100,
                    none,
                    none,
                    none,
                    null(),
                );
                assert!(!hwnd.is_null());
                SetWindowLongPtrW(hwnd, GWLP_WNDPROC, behind as *const () as isize);
                let raw = Win32WindowHandle::new(NonZeroIsize::new(hwnd as isize).unwrap());
                keep_theme(&WindowHandle::borrow_raw(raw.into()));
                for msg in [WM_SETTINGCHANGE, WM_APP] {
                    SendMessageW(hwnd, msg, 0, 0);
                }
                DestroyWindow(hwnd);
            }
            assert_eq!(SETTINGS.load(Ordering::Relaxed), 0);
            assert_eq!(OTHERS.load(Ordering::Relaxed), 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::{DEFAULT_SIZE, SCREEN_ROOM};
    use eframe::egui::{pos2, vec2};

    /// The default window on a screen of `w` × `h` pixels with Windows 11's
    /// taskbar (48 points), title bar and borders.
    fn opening(w: f32, h: f32, scale: f32) -> Opening {
        Opening {
            screen: vec2(w, h),
            free: Rect::from_min_max(pos2(0.0, 0.0), pos2(w, h - 48.0 * scale)),
            scale,
            content: Vec2::from(DEFAULT_SIZE) * scale,
            around: (vec2(16.0, 39.0) * scale).round(),
        }
    }

    #[test]
    fn it_opens_in_the_middle_of_the_free_part() {
        let on = opening(1920.0, 1080.0, 1.0);
        let at = on.place();
        assert_eq!(at.size(), vec2(976.0, 679.0));
        assert_eq!(at.min, pos2(472.0, 176.0));
        // a second screen, left of the first
        let mut on = opening(1920.0, 1080.0, 1.0);
        on.free = Rect::from_min_max(pos2(-1920.0, 0.0), pos2(0.0, 1032.0));
        assert_eq!(on.place().center().x, -960.0);
    }

    #[test]
    fn it_never_reaches_behind_the_taskbar() {
        for (w, h) in [
            (1280.0, 800.0),
            (1366.0, 768.0),
            (1920.0, 1080.0),
            (2256.0, 1504.0),
            (3840.0, 2160.0),
        ] {
            for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
                let on = opening(w, h, scale);
                let at = on.place();
                assert!(on.free.contains_rect(at), "{w}x{h} at {scale}: {at:?}");
                // the first frame would bring the window to this size: there
                // is nothing left for it to change
                let content = (at.size() - on.around) / scale;
                let room = on.screen / scale - Vec2::from(SCREEN_ROOM);
                let own = Vec2::from(DEFAULT_SIZE).min(room);
                assert!((content - own).length() < 1.0, "{w}x{h} at {scale}");
            }
        }
    }

    /// Other programs can dock bars of their own: they leave less than
    /// [`SCREEN_ROOM`] counts on.
    #[test]
    fn it_fits_between_other_bars() {
        let mut on = opening(1280.0, 720.0, 1.0);
        on.free = Rect::from_min_max(pos2(400.0, 120.0), pos2(1280.0, 672.0));
        assert_eq!(on.place(), on.free);
    }
}
