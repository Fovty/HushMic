// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! `hushmic shell-integration install|remove`: what Windows must know of an
//! installed HushMic. HushMic's setup calls it, as the user it installs for;
//! nothing here needs an administrator.
//!
//! - the entry in the Start menu
//! - the name and the picture its notifications come with
//! - "Open with" for the recordings and videos it cleans; it becomes the
//!   default for none of them
//! - `hushmic` in a terminal (the user's PATH) and in the Run dialog
//!
//! `install` may be repeated. `remove` takes back exactly this, the start at
//! sign-in, and what Windows noted down about HushMic's notifications and
//! its icon.

use super::path::{self, Step};
use super::reg::{self, Key, Value};
use super::start_menu::{self, Entry};
use super::{autostart, identity, notify, run};
use crate::files::kinds;
use crate::sys::wide;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::LPARAM;
use windows_sys::Win32::System::Registry::REG_SZ;
use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
};

/// What Windows calls the program in the two lists that go by file name.
const PROGRAM: &str = "hushmic.exe";
/// Programs one can start by their name alone, in the Run dialog.
const APP_PATHS: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths";
/// Programs that open files, and the kinds of files.
const CLASSES: &str = r"Software\Classes";
const ENVIRONMENT: &str = "Environment";
const PATH: &str = "Path";
/// What Windows keeps by itself about each sender of notifications.
const SENDERS_KEPT: [&str; 2] = [
    r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings",
    r"Software\Microsoft\Windows\CurrentVersion\PushNotifications\Backup",
];
/// And about each icon next to the clock.
const ICONS_KEPT: &str = r"Control Panel\NotifyIconSettings";

const USAGE: &str = "usage: hushmic shell-integration install|remove";

/// Whether HushMic's setup put the program `me` here.
pub fn is_installed(me: &str) -> bool {
    let installed = reg::get(&format!(r"{APP_PATHS}\{PROGRAM}"), "");
    installed.is_ok_and(|v| {
        v.and_then(|v| v.as_text())
            .is_some_and(|p| run::same_path(&p, me))
    })
}

/// Whether it put this very program here: one without a setup is neither in
/// the Start menu nor under "Open with". Asked once.
pub fn this_one_is_installed() -> bool {
    static IS: OnceLock<bool> = OnceLock::new();
    *IS.get_or_init(|| std::env::current_exe().is_ok_and(|me| is_installed(&me.to_string_lossy())))
}

/// The exit code: 0 all done, 1 something was refused (said on stderr, and
/// the rest is done), 2 not one of the two words.
pub fn run(args: &[String]) -> i32 {
    let what = match args {
        [word] if word == "install" => Places::install,
        [word] if word == "remove" => Places::remove,
        _ => {
            eprintln!("{USAGE}");
            return 2;
        }
    };
    // What is written here has no place for the variable: it would start the
    // installed HushMic's settings instead of these.
    if crate::dirs::home().is_some() {
        eprintln!("hushmic: one with a folder of its own (HUSHMIC_HOME) can't be installed");
        return 1;
    }
    let refused = match Places::of_the_user() {
        Ok(places) => what(&places),
        Err(e) => vec![e],
    };
    for e in &refused {
        eprintln!("hushmic: {e}");
    }
    i32::from(!refused.is_empty())
}

/// Whose places: the user's own, or a test's.
struct Places {
    /// The program all of it is about.
    program: String,
    app: String,
    name: String,
    /// The folder of the entries in the Start menu.
    start_menu: PathBuf,
    /// HushMic's own folder for what it keeps.
    state: PathBuf,
    /// What stands before every key below `HKEY_CURRENT_USER`: nothing for
    /// the user's own.
    root: String,
}

type Done = Result<(), String>;

impl Places {
    fn of_the_user() -> Result<Places, String> {
        let me = std::env::current_exe().map_err(|e| format!("this program's path: {e}"))?;
        let names = identity::names();
        Ok(Places {
            program: me.to_string_lossy().into_owned(),
            app: names.app.clone(),
            name: names.name.clone(),
            start_menu: start_menu::folder().map_err(text)?,
            state: crate::dirs::state(),
            root: String::new(),
        })
    }

    /// Do all of it; what was refused is no reason to leave out the rest.
    fn install(&self) -> Vec<String> {
        let steps = [
            Places::add_to_start_menu,
            Places::add_sender,
            Places::add_to_open_with,
            Places::add_to_terminal,
        ];
        let refused = steps.iter().filter_map(|step| step(self).err()).collect();
        self.tell_explorer();
        refused
    }

    fn remove(&self) -> Vec<String> {
        // Where another copy was installed since, all of it is that one's.
        if let Some(other) = self
            .installed()
            .filter(|p| !run::same_path(p, &self.program))
        {
            if Path::new(&other).is_file() {
                println!("{other} is the installed HushMic: it keeps its entries");
                return Vec::new();
            }
        }
        let steps = [
            Places::take_from_start_menu,
            Places::take_sender,
            Places::take_from_open_with,
            Places::take_from_terminal,
            Places::take_from_sign_in,
            Places::forget_icon,
        ];
        let refused = steps.iter().filter_map(|step| step(self).err()).collect();
        self.tell_explorer();
        refused
    }

    fn key(&self, path: &str) -> String {
        format!("{}{path}", self.root)
    }

    /// The program the last `install` was about.
    fn installed(&self) -> Option<String> {
        let entry = self.key(&format!(r"{APP_PATHS}\{PROGRAM}"));
        reg::get(&entry, "").ok()??.as_text()
    }

    // --- the Start menu ---

    fn start_menu_entry(&self) -> PathBuf {
        self.start_menu.join(format!("{}.lnk", self.name))
    }

    fn add_to_start_menu(&self) -> Done {
        let entry = Entry {
            program: self.program.clone(),
            app: self.app.clone(),
            about: env!("CARGO_PKG_DESCRIPTION").into(),
        };
        entry.write(&self.start_menu_entry()).map_err(text)
    }

    fn take_from_start_menu(&self) -> Done {
        delete(&self.start_menu_entry())
    }

    // --- notifications ---

    fn add_sender(&self) -> Done {
        let entry = self.key(&format!(r"{}\{}", identity::SENDERS, self.app));
        // One that a running copy made for the time being would go when the
        // user signs out, whatever is written into it.
        reg::remove(&entry)
            .and_then(|()| Key::create(&entry, true))
            .and_then(|key| {
                let picture = identity::write_picture(&self.state)?;
                identity::introduce(&key, &self.name, &picture)
            })
            .map_err(text)
    }

    fn take_sender(&self) -> Done {
        if self.is_the_users() {
            notify::forget(&self.app);
        }
        let entries = [identity::SENDERS].into_iter().chain(SENDERS_KEPT);
        for of_all in entries {
            reg::remove(&self.key(&format!(r"{of_all}\{}", self.app))).map_err(text)?;
        }
        delete(&self.state.join(identity::PICTURE))
    }

    // --- "Open with" ---

    fn open_with(&self) -> String {
        self.key(&format!(r"{CLASSES}\Applications\{PROGRAM}"))
    }

    /// Everything about one kind of file, and the programs for it.
    fn about(&self, kind: &str) -> (String, String) {
        let kind = self.key(&format!(r"{CLASSES}\.{kind}"));
        let programs = format!(r"{kind}\OpenWithList");
        (kind, programs)
    }

    fn add_to_open_with(&self) -> Done {
        let entry = self.open_with();
        let command = format!("\"{}\" open-files \"%1\"", self.program);
        let introduce = || {
            Key::create(&entry, true)?.set("FriendlyAppName", &Value::text(&self.name))?;
            Key::create(&format!(r"{entry}\shell\open\command"), true)?
                .set("", &Value::text(&command))?;
            let types = Key::create(&format!(r"{entry}\SupportedTypes"), true)?;
            kinds().try_for_each(|kind| types.set(&format!(".{kind}"), &Value::text("")))
        };
        // With the above alone it is one of the "other apps" to look for; in
        // this list it is in File Explorer's menu. The other way there,
        // `OpenWithProgids`, makes a program the default for each kind that
        // has none.
        let offer = |kind| {
            let (_, programs) = self.about(kind);
            Key::create(&format!(r"{programs}\{PROGRAM}"), true).map(drop)
        };
        kinds()
            .fold(introduce(), |done, kind| done.and(offer(kind)))
            .map_err(text)
    }

    fn take_from_open_with(&self) -> Done {
        let take = |kind| {
            let (about, programs) = self.about(kind);
            reg::remove(&format!(r"{programs}\{PROGRAM}"))?;
            // Both may be there for this one entry only.
            reg::remove_empty(&programs)?;
            reg::remove_empty(&about)
        };
        let entry = reg::remove(&self.open_with());
        kinds()
            .fold(entry, |done, kind| done.and(take(kind)))
            .map_err(text)
    }

    // --- the terminal and the Run dialog ---

    fn add_to_terminal(&self) -> Done {
        // Installed into another folder now: the old one leads nowhere.
        let before = self
            .installed()
            .filter(|p| !run::same_path(p, &self.program));
        if let Some(before) = before {
            self.change_path(path::take_out, &before)?;
        }
        Key::create(&self.key(&format!(r"{APP_PATHS}\{PROGRAM}")), true)
            .and_then(|key| key.set("", &Value::text(&self.program)))
            .map_err(text)?;
        self.change_path(path::add, &self.program)
    }

    fn take_from_terminal(&self) -> Done {
        self.change_path(path::take_out, &self.program)?;
        reg::remove(&self.key(&format!(r"{APP_PATHS}\{PROGRAM}"))).map_err(text)
    }

    /// Change the user's PATH for the folder `program` is in. The text keeps
    /// its kind: in some, `%NAME%` stands for something, in others not.
    fn change_path(&self, change: fn(Option<&str>, &str) -> Step, program: &str) -> Done {
        let Some(folder) = Path::new(program).parent().and_then(Path::to_str) else {
            return Ok(());
        };
        if folder.contains(';') {
            eprintln!("hushmic: {folder} can't be in PATH, as a semicolon separates its folders");
            return Ok(());
        }
        let environment = self.key(ENVIRONMENT);
        let value = reg::get(&environment, PATH).map_err(text)?;
        let now = value.as_ref().map(|v| v.as_text());
        if now == Some(None) {
            return Err(format!(
                r"HKEY_CURRENT_USER\{environment}: {PATH} is no text"
            ));
        }
        let kind = value.as_ref().map_or(REG_SZ, |v| v.kind);
        let key = Key::create(&environment, true).map_err(text)?;
        match change(now.flatten().as_deref(), folder) {
            Step::Leave => return Ok(()),
            Step::Write(path) => key.set(PATH, &Value::text_of(kind, &path)),
            Step::Delete => key.unset(PATH),
        }
        .map_err(text)?;
        if self.is_the_users() {
            tell_environment();
        }
        Ok(())
    }

    // --- what HushMic and Windows wrote since ---

    fn take_from_sign_in(&self) -> Done {
        let value = self.key(autostart::RUN);
        let starts = reg::get(&value, &self.name).map_err(text)?;
        let starts = starts.and_then(|v| v.as_text());
        let program = starts.as_deref().and_then(run::program);
        let anothers =
            program.is_some_and(|p| !run::same_path(p, &self.program) && Path::new(p).is_file());
        if !anothers {
            reg::unset(&value, &self.name).map_err(text)?;
            reg::unset(&self.key(autostart::SWITCHES), &self.name).map_err(text)?;
        }
        Ok(())
    }

    fn forget_icon(&self) -> Done {
        let icons = self.key(ICONS_KEPT);
        for icon in reg::below(&icons).map_err(text)? {
            let icon = format!(r"{icons}\{icon}");
            let of = reg::get(&icon, "ExecutablePath").map_err(text)?;
            let of = of.and_then(|v| v.as_text()).unwrap_or_default();
            if run::is_noted_as(&of, &self.program) {
                reg::remove(&icon).map_err(text)?;
            }
        }
        Ok(())
    }

    // --- telling the others ---

    fn is_the_users(&self) -> bool {
        self.root.is_empty()
    }

    /// "Open with" is read again.
    fn tell_explorer(&self) {
        if self.is_the_users() {
            // SAFETY: this event takes no pointers.
            unsafe {
                SHChangeNotify(
                    SHCNE_ASSOCCHANGED as i32,
                    SHCNF_IDLIST,
                    std::ptr::null(),
                    std::ptr::null(),
                )
            };
        }
    }
}

/// The files HushMic opens, by the ends of their names.
fn kinds() -> impl Iterator<Item = &'static &'static str> {
    kinds::AUDIO.iter().chain(kinds::VIDEO)
}

/// Terminals opened from now on have the new PATH.
fn tell_environment() {
    let what = wide(ENVIRONMENT);
    // SAFETY: a NUL-terminated text that outlives the call. A window that
    // hangs is passed over, and none is waited for longer than this.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            what.as_ptr() as LPARAM,
            SMTO_ABORTIFHUNG,
            1000,
            std::ptr::null_mut(),
        )
    };
}

/// Delete a file; nothing to do when there is none.
fn delete(file: &Path) -> Done {
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("{}: {e}", file.display()))
        }
        _ => Ok(()),
    }
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[cfg(test)]
mod tests {
    use super::reg::tests::Scratch;
    use super::*;
    use windows_sys::Win32::System::Registry::{REG_BINARY, REG_EXPAND_SZ};

    /// A user of the test's own: a key and a folder.
    struct User {
        key: Scratch,
        folder: PathBuf,
    }

    impl User {
        fn new(tag: &str) -> User {
            let name = format!("hushmic Jörg Müller {tag} {}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(folder.join("Start Menu")).unwrap();
            User {
                key: Scratch::new(tag),
                folder,
            }
        }

        /// A program that is there, in a folder of its own.
        fn copy(&self, folder: &str) -> Places {
            let folder = self.folder.join(folder);
            std::fs::create_dir_all(&folder).unwrap();
            let program = folder.join(PROGRAM);
            std::fs::write(&program, "").unwrap();
            Places {
                program: program.to_str().unwrap().into(),
                app: "org.hushmic.HushMic.test".into(),
                name: "HushMic".into(),
                start_menu: self.folder.join("Start Menu"),
                state: self.folder.join("HushMic"),
                root: self.key.below(""),
            }
        }

        fn get(&self, key: &str, name: &str) -> Option<Value> {
            reg::get(&self.key.below(key), name).unwrap()
        }

        fn text(&self, key: &str, name: &str) -> String {
            self.get(key, name).unwrap().as_text().unwrap()
        }

        fn set(&self, key: &str, name: &str, value: &Value) {
            let key = Key::create(&self.key.below(key), true).unwrap();
            key.set(name, value).unwrap();
        }

        /// Every key that has something in it.
        fn all(&self) -> Vec<String> {
            fn walk(at: &str, found: &mut Vec<String>) {
                let below = reg::below(at).unwrap();
                if below.is_empty() && !Key::open(at).unwrap().unwrap().is_empty().unwrap() {
                    found.push(at.into());
                }
                for name in below {
                    walk(&format!(r"{at}\{name}"), found);
                }
            }
            let mut found = Vec::new();
            walk(&self.key.0, &mut found);
            found
        }
    }

    impl Drop for User {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    const NOTHING: [String; 0] = [];

    #[test]
    fn all_of_it_is_there_after_install_and_nothing_after_remove() {
        let user = User::new("all");
        let hushmic = user.copy("Programs");
        // again, as an update does
        for _ in 0..2 {
            assert_eq!(hushmic.install(), NOTHING);
        }
        let program = &hushmic.program;
        let lnk = hushmic.start_menu.join("HushMic.lnk");
        let entry = Entry::read(&lnk).unwrap();
        assert_eq!((&entry.program, &entry.app), (program, &hushmic.app));
        let sender = format!(r"{}\{}", identity::SENDERS, hushmic.app);
        assert_eq!(user.text(&sender, "DisplayName"), "HushMic");
        let picture = user.text(&sender, "IconUri");
        assert!(Path::new(&picture).is_file(), "{picture}");
        let open = format!(r"{CLASSES}\Applications\{PROGRAM}");
        assert_eq!(
            user.text(&format!(r"{open}\shell\open\command"), ""),
            format!("\"{program}\" open-files \"%1\"")
        );
        for kind in [".wav", ".mp3", ".mp4", ".mkv"] {
            assert_eq!(user.text(&format!(r"{open}\SupportedTypes"), kind), "");
            let programs = user.key.below(&format!(r"{CLASSES}\{kind}\OpenWithList"));
            assert_eq!(reg::below(&programs).unwrap(), [PROGRAM]);
        }
        assert_eq!(user.text(&format!(r"{APP_PATHS}\{PROGRAM}"), ""), *program);
        let folder = Path::new(program).parent().unwrap().to_str().unwrap();
        assert_eq!(user.text(ENVIRONMENT, PATH), folder);
        assert!(run::same_path(&hushmic.installed().unwrap(), program));

        // what comes to it while HushMic is used
        user.set(
            autostart::RUN,
            "HushMic",
            &Value::text(&run::command(program)),
        );
        let switch = Value {
            kind: REG_BINARY,
            bytes: vec![3, 0, 0],
        };
        user.set(autostart::SWITCHES, "HushMic", &switch);
        for kept in SENDERS_KEPT {
            let kept = format!(r"{kept}\{}", hushmic.app);
            user.set(&kept, "Setting", &Value::text("s:toast"));
        }
        let icon = |n: u32, of: &str| {
            let key = format!(r"{ICONS_KEPT}\{n}");
            user.set(&key, "ExecutablePath", &Value::text(of));
        };
        icon(1, program);
        icon(2, r"C:\Windows\explorer.exe");

        assert_eq!(hushmic.remove(), NOTHING);
        assert!(!lnk.exists() && !Path::new(&picture).exists());
        assert_eq!(user.all(), [user.key.below(&format!(r"{ICONS_KEPT}\2"))]);
        // and there is nothing wrong with doing it twice
        assert_eq!(hushmic.remove(), NOTHING);
    }

    #[test]
    fn what_others_say_about_a_kind_of_file_stays() {
        let user = User::new("kinds");
        let kinds = |user: &User| reg::below(&user.key.below(CLASSES)).unwrap();
        let hushmic = user.copy("Programs");
        user.set(
            &format!(r"{CLASSES}\.flac"),
            "",
            &Value::text("AnotherPlayer.flac"),
        );
        let another = format!(r"{CLASSES}\.mp3\OpenWithList\another.exe");
        Key::create(&user.key.below(&another), true).unwrap();
        assert_eq!(hushmic.install(), NOTHING);
        assert!(kinds(&user).len() > 50);
        let (_, programs) = hushmic.about("mp3");
        assert_eq!(reg::below(&programs).unwrap(), ["another.exe", PROGRAM]);
        assert_eq!(hushmic.remove(), NOTHING);
        let mut left = kinds(&user);
        left.retain(|k| k.starts_with('.'));
        assert_eq!(left, [".flac", ".mp3"], "no empty ones either");
        assert_eq!(
            user.text(&format!(r"{CLASSES}\.flac"), ""),
            "AnotherPlayer.flac"
        );
        assert_eq!(reg::below(&programs).unwrap(), ["another.exe"]);
        let flac = user.key.below(&format!(r"{CLASSES}\.flac"));
        assert!(reg::below(&flac).unwrap().is_empty());
    }

    #[test]
    fn path_is_afterwards_what_it_was() {
        let user = User::new("path");
        let hushmic = user.copy("Programs");
        for before in [
            None,
            Some(Value::text("")),
            Some(Value::text(
                r"C:\Users\Jörg Müller\.cargo\bin;C:\Users\Jörg Müller\.local\bin",
            )),
            Some(Value::text(r"C:\Users\Jörg Müller\.cargo\bin;")),
            Some(Value::text_of(REG_EXPAND_SZ, r"%USERPROFILE%\bin;")),
        ] {
            if let Some(v) = &before {
                user.set(ENVIRONMENT, PATH, v);
            }
            assert_eq!(hushmic.install(), NOTHING);
            assert_eq!(hushmic.install(), NOTHING);
            let with = user.get(ENVIRONMENT, PATH).unwrap();
            let folder = Path::new(&hushmic.program).parent().unwrap();
            let text = with.as_text().unwrap();
            assert_eq!(text.matches(folder.to_str().unwrap()).count(), 1, "{text}");
            assert_eq!(with.kind, before.as_ref().map_or(REG_SZ, |v| v.kind));
            assert_eq!(hushmic.remove(), NOTHING);
            assert_eq!(user.get(ENVIRONMENT, PATH), before);
        }
        // not a text at all: not ours to repair
        let odd = Value {
            kind: REG_BINARY,
            bytes: vec![1, 2, 3],
        };
        user.set(ENVIRONMENT, PATH, &odd);
        assert_eq!(hushmic.install().len(), 1);
        assert_eq!(user.get(ENVIRONMENT, PATH), Some(odd));
    }

    #[test]
    fn the_copy_installed_last_has_it_all() {
        let user = User::new("two");
        let (old, new) = (user.copy("old"), user.copy("new"));
        user.set(ENVIRONMENT, PATH, &Value::text(r"C:\bin"));
        assert_eq!(old.install(), NOTHING);
        assert_eq!(new.install(), NOTHING);
        let path = user.text(ENVIRONMENT, PATH);
        assert!(path.ends_with(r"\new") && !path.contains(r"\old"), "{path}");
        user.set(
            autostart::RUN,
            "HushMic",
            &Value::text(&run::command(&new.program)),
        );
        // the old one's uninstaller has nothing to take
        let before = user.all();
        assert_eq!(old.remove(), NOTHING);
        assert_eq!(user.all(), before);
        // unless the new one's files were deleted by hand
        std::fs::remove_file(&new.program).unwrap();
        assert_eq!(old.remove(), NOTHING);
        assert_eq!(user.all(), [user.key.below(ENVIRONMENT)]);
    }

    #[test]
    fn only_the_two_words_do_something() {
        for args in [&[][..], &["instal"], &["install", "now"], &["remove", "/S"]] {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            assert_eq!(run(&args), 2, "{args:?}");
        }
    }
}
