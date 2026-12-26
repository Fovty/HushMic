// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The tray's menu as Windows draws one.

use crate::sys::{failed, wide};
use crate::tray::{Entry, Pick, Radio};
use std::io;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// A menu with what its entries do. The system's part of it goes with it,
/// its submenus' too.
pub struct Menu {
    handle: HMENU,
    /// By the entries' numbers, from 1 (0 is "nothing picked").
    picks: Vec<Pick>,
}

impl Menu {
    pub fn of(entries: &[Entry]) -> io::Result<Menu> {
        let mut menu = Menu {
            handle: popup()?,
            picks: Vec::new(),
        };
        for e in entries {
            let to = menu.handle;
            match e {
                Entry::Note(text) => append(to, MF_GRAYED, 0, text)?,
                Entry::Separator => append(to, MF_SEPARATOR, 0, "")?,
                Entry::Command(text, pick) => {
                    let id = menu.number(pick);
                    append(to, 0, id, text)?;
                }
                Entry::Choice(radio) => menu.radio(to, radio)?,
                Entry::Submenu(text, radio) => {
                    let sub = popup()?;
                    // Handed over to the menu at once: it goes with it.
                    if let Err(e) = append(to, MF_POPUP, sub as usize, text) {
                        // SAFETY: made above, and nobody else's.
                        unsafe { DestroyMenu(sub) };
                        return Err(e);
                    }
                    menu.radio(sub, radio)?;
                }
            }
        }
        Ok(menu)
    }

    fn number(&mut self, pick: &Pick) -> usize {
        self.picks.push(pick.clone());
        self.picks.len()
    }

    fn radio(&mut self, to: HMENU, radio: &Radio) -> io::Result<()> {
        for (i, (text, pick)) in radio.options.iter().enumerate() {
            let id = self.number(pick);
            append(to, 0, id, text)?;
            if radio.marked == Some(i) {
                // A dot, as for one of several. The range is the entry
                // itself: the others have no mark to lose.
                // SAFETY: a live menu and an entry it has.
                let marked = unsafe {
                    CheckMenuRadioItem(to, id as u32, id as u32, id as u32, MF_BYCOMMAND)
                };
                if marked == 0 {
                    return Err(failed("CheckMenuRadioItem"));
                }
            }
        }
        Ok(())
    }

    /// Show it at a point of the screen and wait for the user. None: closed
    /// without a pick. `window` is this thread's; its messages are handled
    /// meanwhile.
    pub fn ask(&self, window: HWND, (x, y): (i32, i32)) -> Option<Pick> {
        follow_theme();
        // SAFETY: plain calls on a live menu and a window of this thread.
        let picked = unsafe {
            // Without these two (before and after) the menu stays open when
            // the user clicks elsewhere: "menus for notification icons" in
            // TrackPopupMenu's description.
            SetForegroundWindow(window);
            // Where the user writes with the right hand on the screen, menus
            // open to the left.
            let side = match GetSystemMetrics(SM_MENUDROPALIGNMENT) {
                0 => TPM_LEFTALIGN,
                _ => TPM_RIGHTALIGN,
            };
            let picked = TrackPopupMenuEx(
                self.handle,
                side | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                x,
                y,
                window,
                std::ptr::null(),
            );
            PostMessageW(window, WM_NULL, 0, 0);
            picked
        };
        let i = usize::try_from(picked).ok()?.checked_sub(1)?;
        self.picks.get(i).cloned()
    }
}

impl Drop for Menu {
    fn drop(&mut self) {
        // SAFETY: made by us, destroyed once.
        unsafe { DestroyMenu(self.handle) };
    }
}

/// Let the menu be dark where the user's programs are. Windows has this for
/// its own programs: functions of uxtheme.dll with a number instead of a
/// name, which browsers and editors use as well. Without them the menu is
/// light.
fn follow_theme() {
    type Plain = unsafe extern "system" fn();
    type SetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
    const ALLOW_DARK: i32 = 1;
    let library = wide("uxtheme.dll");
    // SAFETY: a library of Windows' own, which stays loaded; since Windows
    // 10 (1903) these three take what is given here.
    unsafe {
        let library = LoadLibraryExW(
            library.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if library.is_null() {
            return;
        }
        let numbered = |number: usize| GetProcAddress(library, number as *const u8);
        let (Some(refresh_colors), Some(set_mode), Some(flush_menus)) =
            (numbered(104), numbered(135), numbered(136))
        else {
            return;
        };
        // Which theme it is now, and that this program can be dark; then
        // what menus looked like is forgotten.
        std::mem::transmute::<Numbered, Plain>(refresh_colors)();
        std::mem::transmute::<Numbered, SetPreferredAppMode>(set_mode)(ALLOW_DARK);
        std::mem::transmute::<Numbered, Plain>(flush_menus)();
    }
}

/// What a library's function is before one knows what it takes.
type Numbered = unsafe extern "system" fn() -> isize;

fn popup() -> io::Result<HMENU> {
    // SAFETY: a plain call; what it answers is checked and then owned.
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return Err(failed("CreatePopupMenu"));
    }
    Ok(menu)
}

/// `item`: the entry's number, or the submenu's handle.
fn append(menu: HMENU, kind: MENU_ITEM_FLAGS, item: usize, text: &str) -> io::Result<()> {
    let text = wide(label(text));
    // SAFETY: a live menu and a NUL-terminated text, which it copies.
    match unsafe { AppendMenuW(menu, kind, item, text.as_ptr()) } {
        0 => Err(failed("AppendMenuW")),
        _ => Ok(()),
    }
}

/// `text` as it is: in a menu "&" underlines the next letter and a tab
/// starts another column, and a microphone may have either in its name.
fn label(text: &str) -> String {
    text.replace('&', "&&").replace('\t', " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::RunMode;

    /// What the menu says: its lines, submenus indented, "•" the marked
    /// ones, "-" a separator, "(…)" one to read only.
    fn drawn(menu: HMENU, indent: &str) -> Vec<String> {
        let mut lines = Vec::new();
        // SAFETY: a live menu, places it has, and buffers with their sizes.
        unsafe {
            for i in 0..GetMenuItemCount(menu) as u32 {
                let mut text = [0u16; 128];
                // SAFETY: plain data, zero is valid for every field.
                let mut info: MENUITEMINFOW = std::mem::zeroed();
                info.cbSize = size_of_val(&info) as u32;
                info.fMask = MIIM_STRING | MIIM_FTYPE | MIIM_STATE | MIIM_SUBMENU;
                info.dwTypeData = text.as_mut_ptr();
                info.cch = text.len() as u32;
                assert_ne!(GetMenuItemInfoW(menu, i, 1, &mut info), 0);
                let mut line = String::from_utf16_lossy(&text[..info.cch as usize]);
                if info.fType & MFT_SEPARATOR != 0 {
                    line = "-".into();
                }
                if info.fState & MFS_CHECKED != 0 {
                    assert_ne!(info.fType & MFT_RADIOCHECK, 0, "a dot, no tick");
                    line = format!("• {line}");
                }
                if info.fState & MFS_GRAYED != 0 && info.fType & MFT_SEPARATOR == 0 {
                    line = format!("({line})");
                }
                lines.push(format!("{indent}{line}"));
                if !info.hSubMenu.is_null() {
                    lines.extend(drawn(info.hSubMenu, "  "));
                }
            }
        }
        lines
    }

    #[test]
    fn the_menu_has_every_entry_with_its_marks() {
        let radio = |marked| Radio {
            options: vec![
                ("Off".into(), Pick::Off),
                ("Mute".into(), Pick::Mode(RunMode::Mute)),
            ],
            marked,
        };
        let entries = [
            Entry::Note("Bang & Olufsen\tis unplugged".into()),
            Entry::Separator,
            Entry::Command("Open HushMic".into(), Pick::Open),
            Entry::Choice(radio(Some(1))),
            Entry::Submenu("Strength".into(), radio(None)),
            Entry::Submenu("Microphone".into(), radio(Some(0))),
        ];
        let menu = Menu::of(&entries).unwrap();
        assert_eq!(
            drawn(menu.handle, ""),
            [
                "(Bang && Olufsen is unplugged)",
                "-",
                "Open HushMic",
                "Off",
                "• Mute",
                "Strength",
                "  Off",
                "  Mute",
                "Microphone",
                "  • Off",
                "  Mute",
            ]
        );
        assert_eq!(menu.picks.len(), 7);
        assert_eq!(menu.picks[2], Pick::Mode(RunMode::Mute));
    }
}
