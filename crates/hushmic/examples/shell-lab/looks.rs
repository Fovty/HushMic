// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What the icon, its menu and a notification look like: at two scales of
//! the screen, on a light and on a dark desktop. The icon follows both while
//! it is there.

use super::toasts;
use super::tray::{self, Tray};
use super::{check, pause, screen, until};
use hushmic::desktop::{self, Scheme};
use hushmic::notify::{self, Slot};
use hushmic::tray::TrayStatus;
use hushmic::win::icon::{self, Set};
use std::sync::mpsc::channel;
use std::time::Duration;
use windows_sys::Win32::Devices::Display::*;
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub fn all() {
    toasts::nobody_elses_is_up();
    // Without somebody who hears a click a notification has no button.
    notify::on_action(|_, _| {});
    let (scale_before, theme_before) = (scale(), tray::Theme::now());
    let tray = Tray::show();
    for percent in [100, 125, 150] {
        if percent != scale() && !set_scale(percent) {
            println!("      Windows does not offer {percent} % on a screen of this size");
            continue;
        }
        light_and_dark(&tray);
    }
    let back = scale() == scale_before || set_scale(scale_before);
    check("the scale is as before", back);
    theme_before.put_back();
    pause(1000);
    drop(tray);
    toasts::forget();
}

/// The same at the scale the screen has, whichever that is: a user can type
/// one in ("Custom scaling"), which counts after the next sign-in.
pub fn now() {
    toasts::nobody_elses_is_up();
    notify::on_action(|_, _| {});
    let theme_before = tray::Theme::now();
    let tray = Tray::show();
    light_and_dark(&tray);
    theme_before.put_back();
}

fn light_and_dark(tray: &Tray) {
    for (word, light) in [("light", true), ("dark", false)] {
        tray::Theme::set(light);
        pictures(tray, word, if light { Set::Black } else { Set::Color });
    }
}

/// Wait until the icon is this one, and take the pictures.
fn pictures(tray: &Tray, desktop: &str, set: Set) {
    let drawing = icon::file(TrayStatus::Active, set);
    let percent = scale();
    let size = 16 * percent / 100;
    until(&format!("{size} px large on a {desktop} taskbar"), || {
        tray.place().is_some_and(|r| is_drawn(r, drawing, size))
    });
    pause(1500);
    let name = |what: &str| format!("{what}-{percent}-{desktop}");
    screen::picture(&name("icon"), tray::corner());
    tray.ask();
    screen::picture(&name("menu"), tray::menu_with_taskbar());
    screen::tap(&[VK_ESCAPE]);
    toasts::off(toasts::DIRECT);
    toasts::comes_up("a notification");
    toasts::picture(&name("toast"));
    notify::close(Slot::Power);
    until("which goes", || !toasts::is_up());
}

/// One of Windows' contrast themes, on and off again. Not among `all`: what
/// Windows makes of the user's own theme then is not quite what it was.
pub fn contrast() {
    toasts::nobody_elses_is_up();
    notify::on_action(|_, _| {});
    let (tx, looks) = channel();
    let report = move |l| {
        let _ = tx.send(l);
    };
    let first = desktop::spawn(report, None).first(Duration::ZERO);
    let tray = Tray::show();
    let mut last = first;
    set_contrast(true);
    until("a contrast theme is on", desktop::contrast_theme);
    until("programs are dark with it", || {
        last = looks.try_iter().last().or(last);
        last.and_then(|l| l.scheme) == Some(Scheme::Dark)
    });
    pictures(&tray, "contrast", Set::White);
    set_contrast(false);
    until("it is off again", || !desktop::contrast_theme());
    until("and all looks as before", || {
        last = looks.try_iter().last().or(last);
        last == first
    });
    let set = if desktop::taskbar_is_light() {
        Set::Black
    } else {
        Set::Color
    };
    pictures(&tray, "former", set);
}

/// What the keys Left Alt+Left Shift+Print do.
fn set_contrast(on: bool) {
    // SAFETY: plain data, zero is valid for every field; the struct with
    // its size. The name in it stays the system's.
    let set = unsafe {
        let mut c: HIGHCONTRASTW = std::mem::zeroed();
        c.cbSize = size_of_val(&c) as u32;
        SystemParametersInfoW(SPI_GETHIGHCONTRAST, c.cbSize, (&raw mut c).cast(), 0);
        c.dwFlags &= !HCF_HIGHCONTRASTON;
        if on {
            c.dwFlags |= HCF_HIGHCONTRASTON;
        }
        let tell = SPIF_UPDATEINIFILE | SPIF_SENDCHANGE;
        SystemParametersInfoW(SPI_SETHIGHCONTRAST, c.cbSize, (&raw mut c).cast(), tell)
    };
    check("Windows changes the theme", set != 0);
}

/// Whether the screen shows just this drawing in `place`: Windows stretches
/// one of another size, and its pixels tell. At some scales the taskbar puts
/// an icon between two pixels, and each one is the middle of two of ours.
fn is_drawn(place: RECT, drawing: &[u8], size: u32) -> bool {
    let Some(png) = icon::picture(drawing, size) else {
        return false;
    };
    let mut png = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .expect("a picture");
    let mut icon = vec![0; png.output_buffer_size().expect("its size")];
    let info = png.next_frame(&mut icon).expect("its pixels");
    let (w, h, there) = screen::pixels(place);
    if info.width != size || w <= size || h < size {
        return false;
    }
    let icon = icon.as_chunks::<4>().0;
    let there = there.as_chunks::<3>().0;
    let same = |left: u32, top: u32, between: bool| {
        // the drawing's corner has nothing in it
        let behind = there[(top * w + left) as usize];
        let ours = |x: u32, y: u32, c: usize| {
            let p = match x < size {
                true => icon[(y * size + x) as usize],
                false => [0; 4],
            };
            let a = f32::from(p[3]) / 255.0;
            f32::from(p[c]) * a + f32::from(behind[c]) * (1.0 - a)
        };
        (0..size * size).all(|i| {
            let (x, y) = (i % size, i / size);
            let at = there[((top + y) * w + left + x) as usize];
            (0..3).all(|c| {
                let one = ours(x, y, c);
                let expected = match between {
                    true => (one + ours(x.wrapping_sub(1), y, c)) / 2.0,
                    false => one,
                };
                (expected - f32::from(at[c])).abs() < 4.0
            })
        })
    };
    let places = (0..=h - size).flat_map(|y| (0..=w - size).map(move |x| (x, y)));
    places
        .into_iter()
        .any(|(x, y)| same(x, y, false) || same(x, y, true))
}

/// The scales Windows' settings offer, as far as the screen is large enough.
const SCALES: [u32; 12] = [100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500];

/// What Settings itself asks and tells Windows about a screen's scale
/// (nobody documents it): steps from the recommended one.
#[repr(C)]
struct Scale {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    lowest: i32,
    _now: i32,
    highest: i32,
}

#[repr(C)]
struct NewScale {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    steps: i32,
}

fn about_the_screen() -> Scale {
    // SAFETY: plain data, zero is valid for every field; arrays with their
    // numbers, and a struct with its size.
    unsafe {
        let (mut paths, mut modes) = (0, 0);
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes);
        let mut path = vec![std::mem::zeroed::<DISPLAYCONFIG_PATH_INFO>(); paths as usize];
        let mut mode = vec![std::mem::zeroed::<DISPLAYCONFIG_MODE_INFO>(); modes as usize];
        let r = QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut paths,
            path.as_mut_ptr(),
            &mut modes,
            mode.as_mut_ptr(),
            std::ptr::null_mut(),
        );
        assert_eq!(r, 0, "QueryDisplayConfig");
        let mut s: Scale = std::mem::zeroed();
        s.header.r#type = -3;
        s.header.size = size_of::<Scale>() as u32;
        s.header.adapterId = path[0].sourceInfo.adapterId;
        s.header.id = path[0].sourceInfo.id;
        assert_eq!(DisplayConfigGetDeviceInfo(&mut s.header), 0, "the scale");
        s
    }
}

/// The screen's scale, in percent.
fn scale() -> u32 {
    screen::px(100) as u32
}

/// False: Windows does not offer it here.
fn set_scale(percent: u32) -> bool {
    let s = about_the_screen();
    let steps = SCALES.iter().position(|p| *p == percent).expect("a scale") as i32 + s.lowest;
    if steps > s.highest {
        return false;
    }
    let mut new = NewScale {
        header: s.header,
        steps,
    };
    new.header.r#type = -4;
    new.header.size = size_of::<NewScale>() as u32;
    // SAFETY: the struct with its size.
    let r = unsafe { DisplayConfigSetDeviceInfo(&new.header) };
    pause(2000);
    check(&format!("the screen's scale is {percent} %"), r == 0);
    scale() == percent
}
