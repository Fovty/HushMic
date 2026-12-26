// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The keyboard layouts the user has set up in Windows, as
//! [`crate::shortcuts::keys`] asks them.

use crate::shortcuts::keys::Layout;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// One of them.
#[derive(Clone, Copy, Debug)]
pub struct Keyboard(HKL);

/// All of them, the one in use first: that of the window in front. Each
/// window has its own, and a thread of ours without one keeps the user's
/// first whatever is chosen since.
pub fn all() -> Vec<Keyboard> {
    let mut found = [std::ptr::null_mut(); 32];
    // SAFETY: a buffer with its size; plain calls. Without a window in front
    // the thread is 0, which is this one.
    let (front, ours, n) = unsafe {
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), std::ptr::null_mut());
        (
            GetKeyboardLayout(thread),
            GetKeyboardLayout(0),
            GetKeyboardLayoutList(found.len() as i32, found.as_mut_ptr()),
        )
    };
    let found = &found[..found.len().min(n.max(0) as usize)];
    let first = if found.contains(&front) { front } else { ours };
    let others = found.iter().filter(|l| **l != first);
    std::iter::once(&first)
        .chain(others)
        .copied()
        .map(Keyboard)
        .collect()
}

/// Set in what `MapVirtualKeyExW` answers for an accent that waits for its
/// letter.
const DEAD: u32 = 1 << 31;
/// `ToUnicodeEx` only looks: it does not wait for the accent's letter.
const ONLY_LOOK: u32 = 1 << 2;

impl Layout for Keyboard {
    fn label(&self, key: u16) -> Option<char> {
        // SAFETY: a plain call; an unknown layout answers 0.
        let c = unsafe { MapVirtualKeyExW(key.into(), MAPVK_VK_TO_CHAR, self.0) } & !DEAD;
        char::from_u32(c).filter(|c| !c.is_control())
    }

    fn with_alt_gr(&self, key: u16, shift: bool) -> Option<char> {
        let mut held = [0u8; 256];
        let mut hold = |key: VIRTUAL_KEY| held[usize::from(key)] = 0x80;
        hold(VK_CONTROL);
        hold(VK_MENU);
        if shift {
            hold(VK_SHIFT);
        }
        let mut typed = [0u16; 8];
        // SAFETY: the 256 keys' states and a buffer with its size.
        let n = unsafe {
            ToUnicodeEx(
                key.into(),
                MapVirtualKeyExW(key.into(), MAPVK_VK_TO_VSC, self.0),
                held.as_ptr(),
                typed.as_mut_ptr(),
                typed.len() as i32,
                ONLY_LOOK,
                self.0,
            )
        };
        // Negative: one accent, which was written all the same.
        let n = n.unsigned_abs().min(typed.len() as u32) as usize;
        char::decode_utf16(typed[..n].iter().copied())
            .next()?
            .ok()
            .filter(|c| !c.is_control())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::keys::{typing_keys, Combo, Refusal};
    use windows_sys::Win32::System::Registry::*;

    /// A layout from Windows' own set, there until the value goes.
    struct Loaded(Keyboard, bool);

    impl Loaded {
        fn of(id: &str) -> Loaded {
            let before = all();
            // SAFETY: a NUL-terminated name; loading does not make it the
            // current one.
            let l = unsafe { LoadKeyboardLayoutW(crate::sys::wide(id).as_ptr(), KLF_NOTELLSHELL) };
            assert!(!l.is_null(), "{id}");
            Loaded(Keyboard(l), before.iter().any(|b| b.0 == l))
        }
    }

    impl Drop for Loaded {
        fn drop(&mut self) {
            if !self.1 {
                // SAFETY: loaded by us, and nobody uses it.
                unsafe { UnloadKeyboardLayout(self.0 .0) };
            }
        }
    }

    #[test]
    #[ignore = "needs the desktop session"]
    fn windows_says_what_a_key_types() {
        let (loaded_german, loaded_us) = (Loaded::of("00000407"), Loaded::of("00000409"));
        let (german, us) = (loaded_german.0, loaded_us.0);
        let letter = |c: char| c as u16;
        assert_eq!(german.label(VK_OEM_3), Some('ö'));
        assert_eq!(german.label(letter('M')), Some('M'));
        assert_eq!(german.label(VK_OEM_5), Some('^'), "an accent");
        assert_eq!(german.with_alt_gr(letter('Q'), false), Some('@'));
        assert_eq!(german.with_alt_gr(letter('M'), false), Some('µ'));
        assert_eq!(german.with_alt_gr(letter('K'), false), None);
        assert_eq!(us.label(VK_OEM_3), Some('`'));
        assert_eq!(us.with_alt_gr(letter('Q'), false), None);
        let layouts = [us, german];
        let combo = Combo::parse("Ctrl+Alt+Ö", &layouts).unwrap();
        assert_eq!(combo.key, VK_OEM_3);
        assert_eq!(combo.allowed(&layouts), Ok(()));
        let at = Combo::parse("Ctrl+Alt+Q", &layouts).unwrap();
        assert_eq!(at.allowed(&layouts), Err(Refusal::Types('@')));
        assert_eq!(at.allowed(&[us]), Ok(()));
    }

    /// The names of all layouts Windows brings.
    fn brought() -> Vec<String> {
        const PATH: &str = r"SYSTEM\CurrentControlSet\Control\Keyboard Layouts";
        let mut names = Vec::new();
        // SAFETY: a NUL-terminated path, one handle to write, which is
        // closed, and a buffer with its size.
        unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            let path = crate::sys::wide(PATH);
            let rc = RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_READ, &mut key);
            assert_eq!(rc, 0);
            let mut name = [0u16; 64];
            while RegEnumKeyW(key, names.len() as u32, name.as_mut_ptr(), 64) == 0 {
                let len = name.iter().position(|u| *u == 0).unwrap();
                names.push(String::from_utf16_lossy(&name[..len]));
            }
            RegCloseKey(key);
        }
        names
    }

    /// The user's only one, or beside the American one, whichever of the two
    /// is in use when the name is written and when it is read.
    #[test]
    #[ignore = "needs the desktop session"]
    fn a_name_means_its_key_on_every_layout_of_windows() {
        let (us, all) = (Loaded::of("00000409"), brought());
        assert!(all.len() > 100, "{all:?}");
        let mut wrong = Vec::new();
        for id in all {
            let loaded = Loaded::of(&id);
            let (own, us) = (loaded.0, us.0);
            let (alone, before, after) = ([own], [own, us], [us, own]);
            let sets: [[&[Keyboard]; 2]; 3] = [[&alone; 2], [&before, &after], [&after, &before]];
            for key in typing_keys() {
                let combo = Combo {
                    ctrl: true,
                    key,
                    ..Combo::default()
                };
                for [written, read] in sets {
                    let text = combo.text(written).unwrap();
                    if Combo::parse(&text, read) != Ok(combo) {
                        wrong.push(format!("{id}: {text} for {key:#x}"));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn there_is_always_a_keyboard() {
        let all = all();
        assert!(!all.is_empty());
        assert!(all[0].label(u16::from(b'A')).is_some());
    }
}
