// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What the icon next to the clock looks like: the state's drawing, in the
//! set one can see on this taskbar, at the size the screen's scale asks for;
//! and its tooltip, as long as Windows allows.

use crate::config::TrayIcon;
use crate::tray::{IconStyle, TrayStatus};

/// The drawings of one state. Windows recolours nothing, so the monochrome
/// one exists for either taskbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Set {
    Color,
    /// For a dark taskbar.
    White,
    /// For a light one.
    Black,
}

/// What is behind the icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Taskbar {
    pub light: bool,
    /// One of Windows' contrast themes is on.
    pub contrast: bool,
}

/// The set for the user's choice. `auto` is the coloured one on a dark
/// taskbar. On a light one its greys and its teal are hard to make out (2:1
/// at best), and with a contrast theme they are not what the user asked
/// for: there it is the plain one.
pub fn set(chosen: TrayIcon, style: IconStyle, taskbar: Taskbar) -> Set {
    let plain = style == IconStyle::Symbolic
        || (chosen == TrayIcon::Auto && (taskbar.light || taskbar.contrast));
    match (plain, taskbar.light) {
        (false, _) => Set::Color,
        (true, false) => Set::White,
        (true, true) => Set::Black,
    }
}

/// The five states of a set (packaging/tray/make-icons.py draws them).
macro_rules! drawings {
    ($status:expr, $set:literal) => {
        match $status {
            TrayStatus::Active => drawings!($set, file ""),
            TrayStatus::Off => drawings!($set, file "-off"),
            TrayStatus::Bypass => drawings!($set, file "-bypass"),
            TrayStatus::Mute => drawings!($set, file "-mute"),
            TrayStatus::Error => drawings!($set, file "-error"),
        }
    };
    ($set:literal, file $state:literal) => {
        include_bytes!(concat!(
            "../../../../packaging/tray/windows/hushmic-",
            $set,
            $state,
            ".ico"
        ))
        .as_slice()
    };
}

/// The `.ico` file of a state: PNG pictures from 16 to 64 px.
pub fn file(status: TrayStatus, set: Set) -> &'static [u8] {
    match set {
        Set::Color => drawings!(status, "tray"),
        Set::White => drawings!(status, "white"),
        Set::Black => drawings!(status, "black"),
    }
}

/// The picture in `ico` to draw `size` px large: the one of that size, else
/// the next larger one, else the largest.
pub fn picture(ico: &[u8], size: u32) -> Option<&[u8]> {
    let number = |at: usize, len: usize| -> Option<usize> {
        let b = ico.get(at..at + len)?;
        Some(b.iter().rev().fold(0, |n, b| n << 8 | usize::from(*b)))
    };
    let count = number(4, 2)?;
    let entry = |i: usize| {
        let at = 6 + 16 * i;
        // 0 stands for 256
        let px = match number(at, 1)? {
            0 => 256,
            px => px as u32,
        };
        let (len, start) = (number(at + 8, 4)?, number(at + 12, 4)?);
        Some((px, ico.get(start..start.checked_add(len)?)?))
    };
    (0..count)
        .filter_map(entry)
        .min_by_key(|(px, _)| (*px < size, px.abs_diff(size)))
        .map(|(_, bytes)| bytes)
}

/// The longest tooltip Windows takes, without the NUL at its end.
const TIP_UNITS: usize = 127;

/// `tip`, cut where one of its parts ends when it is too long. Never in the
/// middle of a character.
pub fn tooltip(tip: &str) -> String {
    let units = |s: &str| s.encode_utf16().count();
    if units(tip) <= TIP_UNITS {
        return tip.to_string();
    }
    let room = TIP_UNITS - units("…");
    let mut end = 0;
    let mut used = 0;
    for (at, c) in tip.char_indices() {
        used += c.len_utf16();
        if used > room {
            break;
        }
        end = at + c.len_utf8();
    }
    let cut = &tip[..end];
    match cut.rfind(" · ") {
        Some(part) => format!("{} · …", &cut[..part]),
        None => format!("{}…", cut.trim_end()),
    }
}

/// The bytes of an `.ico` file with these pictures: (pixels, PNG file) each.
pub fn ico(pictures: &[(u16, &[u8])]) -> Vec<u8> {
    const HEADER: usize = 6;
    const ENTRY: usize = 16;
    let mut file = Vec::new();
    for field in [0, 1, pictures.len() as u16] {
        file.extend(field.to_le_bytes());
    }
    let mut at = HEADER + ENTRY * pictures.len();
    for (pixels, png) in pictures {
        // 256 is written as 0; no palette; one plane of 32 bits
        let side = *pixels as u8;
        file.extend([side, side, 0, 0, 1, 0, 32, 0]);
        file.extend((png.len() as u32).to_le_bytes());
        file.extend((at as u32).to_le_bytes());
        at += png.len();
    }
    for (_, png) in pictures {
        file.extend(*png);
    }
    file
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray::tests::ALL_STATUS;

    const DARK: Taskbar = Taskbar {
        light: false,
        contrast: false,
    };
    const LIGHT: Taskbar = Taskbar {
        light: true,
        contrast: false,
    };

    #[test]
    fn the_set_is_the_users_choice_and_one_that_can_be_seen() {
        use IconStyle::{Color, Symbolic};
        assert_eq!(set(TrayIcon::Auto, Color, DARK), Set::Color);
        assert_eq!(set(TrayIcon::Auto, Color, LIGHT), Set::Black);
        assert_eq!(set(TrayIcon::Symbolic, Symbolic, DARK), Set::White);
        assert_eq!(set(TrayIcon::Symbolic, Symbolic, LIGHT), Set::Black);
        let contrast = |light| Taskbar {
            light,
            contrast: true,
        };
        assert_eq!(set(TrayIcon::Auto, Color, contrast(false)), Set::White);
        assert_eq!(set(TrayIcon::Auto, Color, contrast(true)), Set::Black);
        // asked for
        assert_eq!(set(TrayIcon::Color, Color, LIGHT), Set::Color);
        assert_eq!(set(TrayIcon::Color, Color, contrast(false)), Set::Color);
    }

    /// Width, height and pixels of a PNG.
    fn decoded(png: &[u8]) -> (u32, u32, Vec<u8>) {
        let mut r = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut px = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut px).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgba);
        (info.width, info.height, px)
    }

    #[test]
    fn every_state_has_a_picture_for_every_scale() {
        // 16 px at 100, 125, 150, 175, 200, 225, 250, 300, 350 and 400 %
        let sizes = [16, 20, 24, 28, 32, 36, 40, 48, 56, 64];
        let mut seen = Vec::new();
        for set in [Set::Color, Set::White, Set::Black] {
            for status in ALL_STATUS {
                let ico = file(status, set);
                assert!(!seen.contains(&ico), "{set:?} {status:?} is another's");
                seen.push(ico);
                for size in sizes {
                    let (w, h, px) = decoded(picture(ico, size).unwrap());
                    assert_eq!((w, h), (size, size), "{set:?} {status:?}");
                    assert!(
                        px.as_chunks::<4>().0.iter().any(|p| p[3] > 100),
                        "{set:?} {status:?} {size}: nothing drawn"
                    );
                }
            }
        }
    }

    #[test]
    fn a_size_between_two_takes_the_larger_one() {
        let ico = file(TrayStatus::Active, Set::Color);
        let width = |size| decoded(picture(ico, size).unwrap()).0;
        assert_eq!(width(17), 20);
        assert_eq!(width(33), 36);
        assert_eq!(width(8), 16);
        assert_eq!(width(100), 64, "the largest");
    }

    #[test]
    fn a_file_made_here_is_read_like_any_other() {
        let (small, large) = (b"sixteen".as_slice(), b"two hundred".as_slice());
        let made = ico(&[(16, small), (256, large)]);
        assert_eq!(picture(&made, 16), Some(small));
        assert_eq!(picture(&made, 48), Some(large));
        assert_eq!(made.len(), 6 + 2 * 16 + small.len() + large.len());
        // one from the drawing script, taken apart and put together
        let theirs = file(TrayStatus::Active, Set::Color);
        let sizes = [16, 20, 24, 28, 32, 36, 40, 48, 56, 64];
        let parts = sizes.map(|px| (px as u16, picture(theirs, px).unwrap()));
        assert_eq!(ico(&parts), theirs);
    }

    #[test]
    fn a_broken_file_has_no_picture() {
        let ico = file(TrayStatus::Active, Set::Color);
        assert_eq!(picture(&[], 16), None);
        assert_eq!(picture(&ico[..5], 16), None);
        assert_eq!(picture(&ico[..40], 16), None, "no bytes behind the list");
        let mut far = ico.to_vec();
        far[6 + 8..6 + 16].fill(0xff);
        assert!(picture(&far, 16).is_some(), "the others are still good");
    }

    #[test]
    fn a_long_tooltip_ends_after_one_of_its_parts() {
        assert_eq!(tooltip("HushMic: on"), "HushMic: on");
        let app = "Zoom Workplace";
        let mic = "Microphone Array (Intel Smart Sound Technology for Digital Microphones)";
        let fits = format!("HushMic: on · {app} · {mic}");
        assert_eq!(tooltip(&fits), fits);
        let long = format!("HushMic: on · {app} · {}", mic.repeat(2));
        assert_eq!(tooltip(&long), format!("HushMic: on · {app} · …"));
        // one part that is too long by itself, with characters of two units
        let one = tooltip(&"🎙".repeat(100));
        assert_eq!(one, format!("{}…", "🎙".repeat(63)));
        assert_eq!(one.encode_utf16().count(), 127);
        let exact = "x".repeat(127);
        assert_eq!(tooltip(&exact), exact);
        assert_eq!(tooltip(&format!("{exact}y")).encode_utf16().count(), 127);
    }
}
