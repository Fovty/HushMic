// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! HushMic's entry in the Start menu: a file there that names the program.
//! It carries HushMic's application id too, so that the entry, pinned to
//! the taskbar, and the window it opens are one button.

use super::sta::Sta;
use hushmic_live::win::com::{from_wide, At};
use hushmic_live::win::Error;
use std::path::{Path, PathBuf};
use windows::core::{Interface, BSTR, GUID, HSTRING};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink, SLGP_RAWPATH};

/// `System.AppUserModel.ID`.
const APP: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};

/// What an entry says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The program's path.
    pub program: String,
    /// Its application id.
    pub app: String,
    /// What the mouse over it says.
    pub about: String,
}

impl Entry {
    /// Write it to the file `at`, over one that is there.
    pub fn write(&self, at: &Path) -> Result<(), Error> {
        let _com = Sta::enter()?;
        let program = HSTRING::from(&self.program);
        // SAFETY: plain calls on objects this function makes and lets go
        // of; every text lives until its call is over (they are copied).
        unsafe {
            let link = link()?;
            link.SetPath(&program).at("IShellLink::SetPath")?;
            link.SetIconLocation(&program, 0)
                .at("IShellLink::SetIconLocation")?;
            link.SetDescription(&HSTRING::from(&self.about))
                .at("IShellLink::SetDescription")?;
            let store: IPropertyStore = link.cast().at("IPropertyStore")?;
            store
                .SetValue(&APP, &PROPVARIANT::from(self.app.as_str()))
                .and_then(|()| store.Commit())
                .at("IPropertyStore::SetValue")?;
            let file: IPersistFile = link.cast().at("IPersistFile")?;
            file.Save(&HSTRING::from(at), true).at("IPersistFile::Save")
        }
    }

    pub fn read(at: &Path) -> Result<Entry, Error> {
        let _com = Sta::enter()?;
        let mut buffer = [0u16; 1024];
        // SAFETY: as above; the buffers know their size, and nobody asks
        // for the program's file times.
        unsafe {
            let link = link()?;
            let file: IPersistFile = link.cast().at("IPersistFile")?;
            file.Load(&HSTRING::from(at), STGM_READ)
                .at("IPersistFile::Load")?;
            link.GetPath(&mut buffer, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
                .at("IShellLink::GetPath")?;
            let program = from_wide(&buffer);
            link.GetDescription(&mut buffer)
                .at("IShellLink::GetDescription")?;
            let about = from_wide(&buffer);
            let store: IPropertyStore = link.cast().at("IPropertyStore")?;
            let app = store.GetValue(&APP).at("IPropertyStore::GetValue")?;
            Ok(Entry {
                program,
                app: BSTR::try_from(&app).unwrap_or_default().to_string(),
                about,
            })
        }
    }
}

/// # Safety
/// COM is there on this thread.
unsafe fn link() -> Result<IShellLinkW, Error> {
    CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).at("CoCreateInstance(ShellLink)")
}

/// The user's folder of entries.
pub fn folder() -> Result<PathBuf, Error> {
    use hushmic_live::win::com::given_text;
    use windows::Win32::UI::Shell::{FOLDERID_Programs, SHGetKnownFolderPath, KF_FLAG_CREATE};
    // SAFETY: a plain call; the text it gives is ours to free.
    unsafe {
        SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_CREATE, None)
            .map(|path| given_text(path).into())
            .at("SHGetKnownFolderPath(Programs)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_says_what_was_written() {
        let folder =
            std::env::temp_dir().join(format!("hushmic Jörg entry {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let at = folder.join("HushMic.lnk");
        assert!(Entry::read(&at).is_err(), "there is none");
        let entry = Entry {
            program: r"C:\Users\Jörg Müller\AppData\Local\Programs\HushMic\hushmic.exe".into(),
            app: "org.hushmic.HushMic".into(),
            about: "Removes background noise".into(),
        };
        entry.write(&at).unwrap();
        assert_eq!(Entry::read(&at), Ok(entry.clone()));
        // a newer one takes its place
        let moved = Entry {
            program: r"D:\HushMic\hushmic.exe".into(),
            ..entry
        };
        moved.write(&at).unwrap();
        assert_eq!(Entry::read(&at), Ok(moved));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_folder_is_the_users_own() {
        let folder = folder().unwrap();
        assert!(folder.is_dir(), "{folder:?}");
        assert!(folder.ends_with(r"Start Menu\Programs"), "{folder:?}");
    }
}
