// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Windows' own file dialog for the Files page.

use crate::files::chooser::Pick;
use crate::files::kinds;
use crate::sys::wide;
use crate::win::sta::Sta;
use hushmic_live::win::com::{given_text, At};
use hushmic_live::win::Error;
use std::path::PathBuf;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;
use windows::core::{GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOLDERID_Documents, FileOpenDialog, IFileOpenDialog, IShellItem, SHGetKnownFolderItem,
    FILEOPENDIALOGOPTIONS, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
    FOS_NOCHANGEDIR, FOS_PICKFOLDERS, KF_FLAG_DEFAULT, SIGDN_FILESYSPATH,
};

/// What Windows remembers a dialog by: its size, and the folder it was in
/// last. Recordings and the folder for cleaned files are two places.
const FOR_RECORDINGS: GUID = GUID::from_u128(0x7e2c8a54_3f0b_4c1e_9d6a_51b8e4a7c302);
const FOR_A_FOLDER: GUID = GUID::from_u128(0x2b9d1f60_c847_4e35_8a1c_e60f7d43b915);

/// Ask with `title` over the window `parent` ([`crate::window::parent`]; ""
/// for none). The picked paths; None when the user cancelled.
pub fn choose(
    pick: Pick,
    title: &str,
    parent: &str,
    wait: Duration,
) -> Result<Option<Vec<PathBuf>>, String> {
    let title = title.to_owned();
    let owner = crate::window::parent::handle(parent);
    let (answer, answered) = channel();
    // The dialog reads messages of its own while it is open: a thread whose
    // apartment is made for that.
    std::thread::Builder::new()
        .name("hushmic-dialog".into())
        .spawn(move || {
            let _ = answer.send(ask(pick, &title, owner).map_err(|e| e.to_string()));
        })
        .map_err(|e| format!("no thread: {e}"))?;
    match answered.recv_timeout(wait) {
        Ok(picked) => picked,
        Err(RecvTimeoutError::Timeout) => Err("no answer".into()),
        Err(RecvTimeoutError::Disconnected) => Err("the dialog ended early".into()),
    }
}

fn ask(pick: Pick, title: &str, owner: Option<isize>) -> Result<Option<Vec<PathBuf>>, Error> {
    let _com = Sta::enter()?;
    // SAFETY: plain calls on objects this thread makes and lets go of; every
    // text and filter lives until its call is over (the dialog copies them).
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
            .at("CoCreateInstance(FileOpenDialog)")?;
        let place = match pick {
            Pick::Folder => FOR_A_FOLDER,
            Pick::Recordings | Pick::Recording => FOR_RECORDINGS,
        };
        dialog
            .SetClientGuid(&place)
            .at("IFileDialog::SetClientGuid")?;
        let usual = dialog.GetOptions().at("IFileDialog::GetOptions")?;
        dialog
            .SetOptions(usual | options(pick))
            .at("IFileDialog::SetOptions")?;
        dialog
            .SetTitle(PCWSTR(wide(title).as_ptr()))
            .at("IFileDialog::SetTitle")?;
        if pick != Pick::Folder {
            filter(&dialog)?;
        }
        // Where it opens the first time. Without it Windows picks a place.
        let documents = SHGetKnownFolderItem(&FOLDERID_Documents, KF_FLAG_DEFAULT, None)
            .and_then(|d: IShellItem| dialog.SetDefaultFolder(&d));
        if let Err(e) = documents {
            eprintln!("[hushmic] file dialog: no Documents folder: {e}");
        }
        let owner = owner.map(|h| HWND(h as *mut _));
        match dialog.Show(owner) {
            Err(e) if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => return Ok(None),
            r => r.at("IFileDialog::Show")?,
        }
        picked(&dialog).map(Some)
    }
}

fn options(pick: Pick) -> FILEOPENDIALOGOPTIONS {
    let files_only = FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR;
    files_only
        | match pick {
            Pick::Recordings => FOS_FILEMUSTEXIST | FOS_ALLOWMULTISELECT,
            Pick::Recording => FOS_FILEMUSTEXIST,
            Pick::Folder => FOS_PICKFOLDERS,
        }
}

/// Recordings, then All files: anything else can be tried too.
///
/// # Safety
/// On the dialog's thread, before it is shown.
unsafe fn filter(dialog: &IFileOpenDialog) -> Result<(), Error> {
    let recordings = wide(crate::tr!("files-chooser-recordings"));
    let all = wide(crate::tr!("files-chooser-all"));
    let (kinds, any) = (wide(patterns()), wide("*.*"));
    let filters = [(&recordings, &kinds), (&all, &any)].map(|(name, spec)| COMDLG_FILTERSPEC {
        pszName: PCWSTR(name.as_ptr()),
        pszSpec: PCWSTR(spec.as_ptr()),
    });
    // SAFETY: as the caller says; the texts live until the call is over.
    unsafe { dialog.SetFileTypes(&filters) }.at("IFileDialog::SetFileTypes")
}

/// Every kind of recording. Windows compares names without regard to case.
fn patterns() -> String {
    let each: Vec<String> = kinds::AUDIO
        .iter()
        .chain(kinds::VIDEO)
        .map(|e| format!("*.{e}"))
        .collect();
    each.join(";")
}

/// # Safety
/// On the dialog's thread, after it was answered.
unsafe fn picked(dialog: &IFileOpenDialog) -> Result<Vec<PathBuf>, Error> {
    // SAFETY: as the caller says. The names are the caller's to free.
    unsafe {
        let items = dialog.GetResults().at("IFileOpenDialog::GetResults")?;
        let count = items.GetCount().at("IShellItemArray::GetCount")?;
        (0..count)
            .map(|i| {
                let item = items.GetItemAt(i).at("IShellItemArray::GetItemAt")?;
                let name = item
                    .GetDisplayName(SIGDN_FILESYSPATH)
                    .at("IShellItem::GetDisplayName")?;
                Ok(PathBuf::from(given_text(name)))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filter_has_every_kind_once() {
        let p = patterns();
        assert!(p.starts_with("*.wav;"));
        assert!(p.contains(";*.mkv;"));
        assert!(!p.contains("*.WAV"), "names match in any case");
        assert_eq!(
            p.split(';').count(),
            kinds::AUDIO.len() + kinds::VIDEO.len()
        );
    }

    #[test]
    fn several_files_only_where_several_are_asked_for() {
        assert!(options(Pick::Recordings).contains(FOS_ALLOWMULTISELECT));
        assert!(!options(Pick::Recording).contains(FOS_ALLOWMULTISELECT));
        assert!(options(Pick::Folder).contains(FOS_PICKFOLDERS));
        for p in [Pick::Recordings, Pick::Recording, Pick::Folder] {
            assert!(options(p).contains(FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR));
        }
    }
}
