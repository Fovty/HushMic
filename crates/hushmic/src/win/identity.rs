// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The names HushMic goes by in Windows: as the sender of notifications, on
//! the taskbar, in the list of what starts at sign-in, for its hidden
//! window.

use std::sync::OnceLock;

/// What people read.
const NAME: &str = "HushMic";
/// The application user model id: the setup's Start menu entry, the sender
/// of notifications and the windows carry the same one.
const APP: &str = "org.hushmic.HushMic";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Names {
    /// The application user model id.
    pub app: String,
    /// The name people read.
    pub name: String,
}

/// This process's names. An instance with a folder of its own
/// (`HUSHMIC_HOME`) has names of its own, so that nothing it does touches
/// what the installed one has in Windows.
pub fn names() -> &'static Names {
    static NAMES: OnceLock<Names> = OnceLock::new();
    NAMES.get_or_init(|| names_for(home().as_deref()))
}

#[cfg(windows)]
fn home() -> Option<String> {
    crate::dirs::home().map(|h| h.to_string_lossy().into_owned())
}

#[cfg(not(windows))]
fn home() -> Option<String> {
    None
}

fn names_for(home: Option<&str>) -> Names {
    let Some(home) = home else {
        return Names {
            app: APP.into(),
            name: NAME.into(),
        };
    };
    // Windows does not tell folders apart by case.
    let folder = home.to_lowercase();
    let folder = folder.trim_end_matches(['\\', '/']);
    // FNV-1a: the same for the same folder in every version.
    let tag = folder.bytes().fold(0x811c_9dc5u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    Names {
        app: format!("{APP}.{tag:08x}"),
        name: format!("{NAME} ({tag:08x})"),
    }
}

/// Tell Windows who this process is, before its first window: its windows
/// share one taskbar button, and its notifications their sender.
#[cfg(windows)]
pub fn set_for_this_process() {
    use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    let app = crate::sys::wide(&names().app);
    // SAFETY: a NUL-terminated text.
    let r = unsafe { SetCurrentProcessExplicitAppUserModelID(app.as_ptr()) };
    if r < 0 {
        eprintln!("[hushmic] SetCurrentProcessExplicitAppUserModelID: 0x{r:08x}");
    }
}

/// Where Windows looks up the name and the picture that go with an
/// application id.
#[cfg(windows)]
pub const SENDERS: &str = r"Software\Classes\AppUserModelId";

/// Tell Windows the name and the picture that go with this process's
/// application id: notifications show them, and one from a sender without a
/// name is not shown at all. This holds while the user is signed in; where
/// HushMic's setup has told it for good, nothing is to be done.
#[cfg(windows)]
pub fn introduce_for_now() -> std::io::Result<()> {
    use super::reg::Key;
    let Names { app, name } = names();
    // Also for the entry that lasts: the file may have been cleared away.
    let picture = write_picture(&crate::dirs::state())?;
    let entry = format!(r"{SENDERS}\{app}");
    if Key::open(&entry)?.is_some() {
        return Ok(());
    }
    // This one has to last: below a key that does not, no program could
    // make one that does.
    Key::create(SENDERS, true)?;
    introduce(&Key::create(&entry, false)?, name, &picture)
}

/// Write the sender's `entry`.
#[cfg(windows)]
pub fn introduce(entry: &super::reg::Key, name: &str, picture: &str) -> std::io::Result<()> {
    use super::reg::Value;
    entry.set("DisplayName", &Value::text(name))?;
    entry.set("IconUri", &Value::text(picture))
}

/// Write the file with HushMic's picture for notifications into `folder`,
/// and say where it is. Windows wants a file of its own for it (not the
/// program), and shows it 16 px large: so one with a drawing for each size.
#[cfg(windows)]
pub fn write_picture(folder: &std::path::Path) -> std::io::Result<String> {
    macro_rules! drawn {
        ($($px:literal)*) => {
            [$((
                $px,
                include_bytes!(concat!(
                    "../../../../packaging/tray/hicolor/",
                    $px, "x", $px, "/apps/hushmic.png"
                ))
                .as_slice(),
            )),*]
        };
    }
    let ico = super::icon::ico(&drawn!(16 24 32 48 64));
    let file = folder.join(PICTURE);
    if !std::fs::read(&file).is_ok_and(|there| there == ico) {
        std::fs::create_dir_all(folder)?;
        std::fs::write(&file, ico)?;
    }
    Ok(file.to_string_lossy().into_owned())
}

/// Its name.
pub const PICTURE: &str = "hushmic.ico";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_instance_with_its_own_folder_has_its_own_names() {
        let own = names_for(None);
        assert_eq!(own.app, "org.hushmic.HushMic");
        assert_eq!(own.name, "HushMic");
        let a = names_for(Some(r"E:\test\a"));
        let b = names_for(Some(r"E:\test\b"));
        assert_ne!(a, own);
        assert_ne!(a, b);
        assert_eq!(a, names_for(Some(r"e:\TEST\a\")), "the same folder");
        assert!(a.app.starts_with("org.hushmic.HushMic."));
        // Windows allows 128 characters.
        assert!(a.app.len() <= 128 && !a.app.contains(' '));
    }

    /// The setup tells by the hidden window that HushMic runs, also when
    /// HushMic hangs.
    #[test]
    fn the_setup_knows_the_hidden_window() {
        let setup = include_str!("../../../../packaging/windows/hushmic.nsi");
        let look = format!("FindWindow $5 \"{}\"", names_for(None).app);
        assert!(setup.contains(&look), "no {look}");
    }
}
