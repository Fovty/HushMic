// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! `files/reveal.rs` on Windows: File Explorer shows the folder with the
//! file selected, in the window that shows it already if there is one.

use crate::sys::wide;
use crate::win::{registration, sta};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf, Prefix};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
use windows_sys::Win32::UI::Shell::{SHOpenFolderAndSelectItems, SHParseDisplayName};

/// Whether File Explorer offers HushMic for recordings: only the setup
/// tells it to.
pub fn offers_hushmic() -> bool {
    registration::this_one_is_installed()
}

/// Show `path` in its folder. Blocking: call it off the window's frame. (An
/// error is for the log, which names no file: [`super::about`].)
pub fn show_in_folder(path: &Path) -> Result<(), String> {
    let path = plain(&std::path::absolute(path).map_err(|e| e.to_string())?);
    sta::on_a_thread("hushmic-reveal", move || {
        let item = Item::of(&path)?;
        // SAFETY: the item lives until the call is over. No items beside it:
        // it is the one to select, in the folder it is in.
        let r = unsafe { SHOpenFolderAndSelectItems(item.0, 0, std::ptr::null(), 0) };
        match r {
            0.. => Ok(()),
            _ => Err(format!("SHOpenFolderAndSelectItems: 0x{r:08x}")),
        }
    })
}

/// A file as the shell names it.
struct Item(*mut ITEMIDLIST);

impl Item {
    fn of(path: &Path) -> Result<Item, String> {
        let mut item = std::ptr::null_mut();
        // SAFETY: a NUL-terminated path and one pointer to write.
        let r = unsafe {
            SHParseDisplayName(
                wide(path).as_ptr(),
                std::ptr::null_mut(),
                &mut item,
                0,
                std::ptr::null_mut(),
            )
        };
        match r {
            0.. => Ok(Item(item)),
            _ => Err(format!("SHParseDisplayName: 0x{r:08x}")),
        }
    }
}

impl Drop for Item {
    fn drop(&mut self) {
        // SAFETY: the shell gave it to us; freed once.
        unsafe { CoTaskMemFree(self.0.cast()) };
    }
}

/// `path` without the `\\?\` that some calls answer with and the shell does
/// not take.
fn plain(path: &Path) -> PathBuf {
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return path.to_owned();
    };
    let start = match prefix.kind() {
        Prefix::VerbatimDisk(d) => OsString::from(format!("{}:", d as char)),
        Prefix::VerbatimUNC(server, share) => {
            let mut s = OsString::from(r"\\");
            s.push(server);
            s.push(r"\");
            s.push(share);
            s
        }
        _ => return path.to_owned(),
    };
    let mut plain = PathBuf::from(start);
    plain.push(parts.as_path());
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shell_gets_paths_it_knows() {
        for (from, to) in [
            (r"\\?\C:\Jörg Müller\a.wav", r"C:\Jörg Müller\a.wav"),
            (r"\\?\UNC\nas\music\b.flac", r"\\nas\music\b.flac"),
            (r"C:\x\c.wav", r"C:\x\c.wav"),
            (r"\\nas\music\d.wav", r"\\nas\music\d.wav"),
        ] {
            assert_eq!(plain(Path::new(from)), Path::new(to));
        }
    }

    #[test]
    fn a_file_that_is_gone_says_so() {
        let e = show_in_folder(Path::new(r"C:\no such folder\nothing.wav")).unwrap_err();
        assert!(e.starts_with("SHParseDisplayName"), "{e}");
        assert!(e.ends_with("0x80070002"), "{e}");
    }
}
