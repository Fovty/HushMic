// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! `desktop.rs` on Windows: dark or light (Settings › Personalization ›
//! Colors), less motion (Accessibility › Visual effects), contrast themes.
//! All of it can be read at any time, and Windows tells every window when
//! something changed ([`crate::win::shell`]).

use crate::win::{reg, shell};
use std::cell::RefCell;
use std::time::Duration;
use windows_sys::Win32::Graphics::Gdi::{GetSysColor, COLOR_WINDOW};
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST,
};

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

/// The style the desktop prefers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    NoPreference,
    Dark,
    Light,
}

/// What Windows said; None = it did not say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub scheme: Option<Scheme>,
    pub reduced_motion: Option<bool>,
}

/// Who follows the look, on the thread that hears of its changes.
struct Follower {
    told: Look,
    report: Box<dyn Fn(Look)>,
}

thread_local! {
    static FOLLOWER: RefCell<Option<Follower>> = const { RefCell::new(None) };
}

/// The running reader: its first answer, and a way to have it read again.
#[derive(Clone, Default)]
pub struct Reader;

impl Reader {
    /// The look, read now: there is nothing to wait for.
    pub fn first(&self, _budget: Duration) -> Option<Look> {
        Some(read())
    }

    /// Read everything again now (a window opens).
    pub fn refresh(&self) {
        if let Ok(shell) = shell::get() {
            shell.run(look_again);
        }
    }

    /// The desktop a launch named: there is one on Windows.
    pub fn desktop(&self, _name: &str) {}
}

/// Follow the desktop's look; `report` gets it now and with every change.
pub fn spawn(report: impl Fn(Look) + Send + 'static, _desktop: Option<&str>) -> Reader {
    let told = read();
    report(told);
    match shell::get() {
        Ok(shell) => shell.run(move || {
            let report = Box::new(report);
            FOLLOWER.set(Some(Follower { told, report }));
            look_again();
        }),
        Err(e) => eprintln!("[hushmic] desktop style: changes are not followed: {e}"),
    }
    Reader
}

/// Something about the look may have changed (on the thread that heard it).
pub(crate) fn look_again() {
    let now = read();
    FOLLOWER.with_borrow_mut(|f| {
        if let Some(f) = f.as_mut().filter(|f| f.told != now) {
            f.told = now;
            (f.report)(now);
        }
    });
}

fn read() -> Look {
    let light = if contrast_theme() {
        Some(window_is_light())
    } else {
        switch("AppsUseLightTheme")
    };
    Look {
        scheme: light.map(|l| if l { Scheme::Light } else { Scheme::Dark }),
        reduced_motion: animations().map(|on| !on),
    }
}

/// The taskbar is a light one.
pub fn taskbar_is_light() -> bool {
    if contrast_theme() {
        window_is_light()
    } else {
        switch("SystemUsesLightTheme").unwrap_or(true)
    }
}

/// One of the two light and dark switches. Windows is light where the user
/// never chose.
fn switch(name: &str) -> Option<bool> {
    let value = reg::get(PERSONALIZE, name).ok()?;
    Some(value.and_then(|v| v.as_number()).is_none_or(|n| n != 0))
}

/// One of Windows' contrast themes is on: then its colours count, not the
/// light and dark switches.
pub fn contrast_theme() -> bool {
    // SAFETY: plain data, zero is valid for every field.
    let mut c: HIGHCONTRASTW = unsafe { std::mem::zeroed() };
    c.cbSize = size_of_val(&c) as u32;
    // SAFETY: the struct this question fills, with its size. The name it
    // points to belongs to the system.
    let known =
        unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, c.cbSize, (&raw mut c).cast(), 0) };
    known != 0 && c.dwFlags & HCF_HIGHCONTRASTON != 0
}

fn window_is_light() -> bool {
    // SAFETY: a plain call.
    is_light(unsafe { GetSysColor(COLOR_WINDOW) })
}

/// A colour as Windows writes it (0x00BBGGRR) is nearer to white than to
/// black, as the eye sees it.
fn is_light(color: u32) -> bool {
    let [r, g, b, _] = color.to_le_bytes().map(u32::from);
    299 * r + 587 * g + 114 * b >= 128 * 1000
}

/// "Animation effects".
fn animations() -> Option<bool> {
    let mut on = 1i32;
    // SAFETY: this question writes one BOOL.
    let known =
        unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
    (known != 0).then_some(on != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_contrast_themes_are_light_or_dark_by_their_background() {
        // Aquatic, Desert, Dusk and Night sky, as Windows 11 has them
        for (color, light) in [
            (0x0020_2020, false),
            (0x00ef_faff, true),
            (0x0032_322d, false),
            (0x0000_0000, false),
            (0x00ff_ffff, true),
            // green is brighter than blue
            (0x0000_ff00, true),
            (0x00ff_0000, false),
        ] {
            assert_eq!(is_light(color), light, "{color:06x}");
        }
    }

    #[test]
    fn windows_always_says_how_it_looks() {
        let look = read();
        assert!(look.scheme.is_some());
        assert!(look.reduced_motion.is_some());
    }

    #[test]
    fn who_follows_hears_the_look_at_once() {
        let (tx, rx) = std::sync::mpsc::channel();
        let reader = spawn(move |l| tx.send(l).unwrap(), None);
        let first = rx.try_recv().expect("before spawn returns");
        assert_eq!(reader.first(Duration::ZERO), Some(first));
        // nothing changed: nothing to say
        reader.refresh();
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    }
}
