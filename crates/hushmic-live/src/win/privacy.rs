// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Windows' switches for the microphone (Settings, Privacy & security,
//! Microphone). There is no call that tells how they stand for a desktop
//! program; the registry does. Only a hint: opening the microphone is what
//! counts, and it fails with `E_ACCESSDENIED`.

use super::com::{from_wide, wide, At, Event};
use super::Error;
use windows::core::{Owned, PCWSTR};
use windows::Win32::Foundation::{HANDLE, WIN32_ERROR};
use windows::Win32::System::Registry::{
    RegGetValueW, RegNotifyChangeKeyValue, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME,
    RRF_RT_REG_DWORD, RRF_RT_REG_QWORD, RRF_RT_REG_SZ,
};

/// Who keeps this program from the microphone, from the strongest down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Denied {
    /// A rule of the organisation the computer belongs to. The user cannot
    /// change it.
    Policy,
    /// "Microphone access", for everybody on this computer.
    Computer,
    /// "Let apps access your microphone", for this user.
    Apps,
    /// "Let desktop apps access your microphone".
    DesktopApps,
    /// The switch of this very program, which newer versions of Windows
    /// have.
    Program,
}

const CONSENT: &str =
    r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
const POLICY: &str = r"Software\Policies\Microsoft\Windows\AppPrivacy";

/// Whether something keeps desktop programs from the microphone.
pub fn denied() -> Option<Denied> {
    let [policy, computer, apps, desktop, program] = places();
    let value = |place: Option<Place>| place.and_then(|(root, key)| text(root, &key, "Value"));
    judge(&Switches {
        policy: policy.and_then(|(root, key)| number(root, &key, "LetAppsAccessMicrophone")),
        computer: value(computer),
        apps: value(apps),
        desktop: value(desktop),
        program: value(program),
    })
}

type Place = (Root, String);

/// The keys the switches are in, in the order of [`Denied`]. What
/// [`denied`] goes by and what [`Changes`] watches is the same: a switch
/// that is judged and not watched would be told half a minute late.
fn places() -> [Option<Place>; 5] {
    let desktop = format!(r"{CONSENT}\NonPackaged");
    // One for each desktop program that used the microphone: its path with
    // `#` for `\`.
    let exe = std::env::current_exe().ok();
    let path = exe.and_then(|exe| Some(exe.to_str()?.replace('\\', "#")));
    let program = path.map(|path| (Root::User, format!(r"{desktop}\{path}")));
    [
        Some((Root::Computer, POLICY.into())),
        Some((Root::Computer, CONSENT.into())),
        Some((Root::User, CONSENT.into())),
        Some((Root::User, desktop)),
        program,
    ]
}

#[derive(Default)]
struct Switches {
    policy: Option<u64>,
    computer: Option<String>,
    apps: Option<String>,
    desktop: Option<String>,
    program: Option<String>,
}

/// A switch nobody touched is on.
fn judge(s: &Switches) -> Option<Denied> {
    let off = |v: &Option<String>| v.as_deref().is_some_and(|v| v.eq_ignore_ascii_case("Deny"));
    match s {
        // The organisation has it on whatever the switches say (1), or off
        // (2). 0 leaves it to the user.
        s if s.policy == Some(1) => None,
        s if s.policy == Some(2) => Some(Denied::Policy),
        s if off(&s.computer) => Some(Denied::Computer),
        s if off(&s.apps) => Some(Denied::Apps),
        s if off(&s.desktop) => Some(Denied::DesktopApps),
        s if off(&s.program) => Some(Denied::Program),
        _ => None,
    }
}

// --- the registry -----------------------------------------------------------------

#[derive(Clone, Copy)]
pub(super) enum Root {
    Computer,
    User,
}

impl Root {
    fn key(self) -> HKEY {
        match self {
            Root::Computer => HKEY_LOCAL_MACHINE,
            Root::User => HKEY_CURRENT_USER,
        }
    }
}

fn text(root: Root, key: &str, name: &str) -> Option<String> {
    // "Allow", "Deny", "Prompt".
    let mut value = [0u16; 32];
    let mut len = size_of_val(&value) as u32;
    let (key, name) = (wide(key), wide(name));
    // SAFETY: NUL-terminated names, and a buffer of the length given; the
    // call ends the text with a NUL.
    let r = unsafe {
        RegGetValueW(
            root.key(),
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(value.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    (r == WIN32_ERROR(0)).then(|| from_wide(&value))
}

/// Of 32 bits or 64.
pub(super) fn number(root: Root, key: &str, name: &str) -> Option<u64> {
    let mut value = 0u64;
    let mut len = size_of_val(&value) as u32;
    let (key, name) = (wide(key), wide(name));
    // SAFETY: NUL-terminated names, and a number of the length given.
    let r = unsafe {
        RegGetValueW(
            root.key(),
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_DWORD | RRF_RT_REG_QWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut len),
        )
    };
    (r == WIN32_ERROR(0)).then_some(value)
}

// --- changes ----------------------------------------------------------------------

/// Tells when one of the switches may have moved.
pub struct Changes(Vec<Key>);

/// One key that is watched. While it is not there: the nearest one above it
/// that is, until something is made there.
struct Key {
    root: Root,
    path: String,
    changed: Event,
    /// What the notice was asked of: it ends with the handle.
    open: Option<Owned<HKEY>>,
}

impl Changes {
    pub fn new() -> Result<Changes, Error> {
        Changes::of(places().into_iter().flatten())
    }

    fn of(keys: impl IntoIterator<Item = Place>) -> Result<Changes, Error> {
        let mut all = Vec::new();
        for (root, path) in keys {
            let mut key = Key {
                root,
                path,
                changed: Event::new()?,
                open: None,
            };
            key.ask()?;
            all.push(key);
        }
        Ok(Changes(all))
    }

    /// To wait for. Set when the switch at that place may have moved: say
    /// [`Changes::heard`] then, and look.
    pub fn handles(&self) -> impl Iterator<Item = HANDLE> + '_ {
        self.0.iter().map(|k| k.changed.handle())
    }

    /// Windows tells once. This asks it to tell again. (An error: it will
    /// not.)
    pub fn heard(&mut self, place: usize) -> Result<(), Error> {
        match self.0.get_mut(place) {
            Some(key) => key.ask(),
            None => Ok(()),
        }
    }
}

impl Key {
    fn ask(&mut self) -> Result<(), Error> {
        // Closing a key that is still asked sets its event.
        self.open = None;
        let _ = self.changed.wait(Some(std::time::Duration::ZERO));
        let mut path = self.path.as_str();
        loop {
            match open(self.root, path) {
                Ok(key) => {
                    // SAFETY: a key and an event that live as long as `self`;
                    // the watch's thread, which asks, lives longer.
                    unsafe {
                        RegNotifyChangeKeyValue(
                            *key,
                            false,
                            REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME,
                            Some(self.changed.handle()),
                            true,
                        )
                    }
                    .ok()
                    .at("RegNotifyChangeKeyValue")?;
                    self.open = Some(key);
                    return Ok(());
                }
                Err(e) => match path.rfind('\\') {
                    Some(end) => path = &path[..end],
                    None => return Err(e),
                },
            }
        }
    }
}

fn open(root: Root, path: &str) -> Result<Owned<HKEY>, Error> {
    let path = wide(path);
    let mut key = HKEY::default();
    // SAFETY: a NUL-terminated path and an output handle, which is ours.
    unsafe {
        RegOpenKeyExW(
            root.key(),
            PCWSTR(path.as_ptr()),
            None,
            KEY_NOTIFY,
            &mut key,
        )
        .ok()
        .at("RegOpenKeyExW")?;
        Ok(Owned::new(key))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use windows::Win32::System::Registry::{
        RegDeleteKeyValueW, RegDeleteTreeW, RegSetKeyValueW, REG_SZ,
    };

    /// As the settings do it, for this user.
    fn set(path: &str, value: &str) {
        let (path, name, value) = (wide(path), wide("Value"), wide(value));
        let bytes = size_of_val(&value[..]) as u32;
        // SAFETY: NUL-terminated names, a value of the length given.
        let r = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                PCWSTR(path.as_ptr()),
                PCWSTR(name.as_ptr()),
                REG_SZ.0,
                Some(value.as_ptr().cast()),
                bytes,
            )
        };
        r.ok().unwrap();
    }

    fn remove(path: &str) -> WIN32_ERROR {
        // SAFETY: a NUL-terminated name.
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(wide(path).as_ptr())) }
    }

    /// The switch of this very test program: the only one a test may move.
    /// In the end it is gone again. One test alone uses it, for they may run
    /// side by side.
    pub(in super::super) struct Mine {
        path: String,
        /// Windows had written something there before.
        there: bool,
    }

    impl Mine {
        /// None where a stronger one decides, on whichever side.
        pub(in super::super) fn new() -> Option<Mine> {
            let stronger = denied().is_some_and(|d| d != Denied::Program);
            let policy = number(Root::Computer, POLICY, "LetAppsAccessMicrophone");
            let [.., mine] = places();
            let (root, path) = mine.filter(|_| !stronger && policy != Some(1))?;
            let there = open(root, &path).is_ok();
            let mine = Mine { path, there };
            // Of a test that was ended in the middle.
            mine.remove();
            Some(mine)
        }

        pub(in super::super) fn set(&self, value: &str) {
            set(&self.path, value);
        }

        pub(in super::super) fn remove(&self) {
            if !self.there {
                let _ = remove(&self.path);
                return;
            }
            let (path, name) = (wide(&self.path), wide("Value"));
            let (path, name) = (PCWSTR(path.as_ptr()), PCWSTR(name.as_ptr()));
            // SAFETY: NUL-terminated names.
            let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, path, name) };
        }
    }

    impl Drop for Mine {
        fn drop(&mut self) {
            self.remove();
        }
    }

    #[test]
    fn the_strongest_no_is_told() {
        let allow = || Some("Allow".to_string());
        let deny = || Some("Deny".to_string());
        assert_eq!(judge(&Switches::default()), None);
        let mut s = Switches {
            policy: Some(0),
            computer: allow(),
            apps: allow(),
            desktop: Some("Prompt".into()),
            program: allow(),
        };
        assert_eq!(judge(&s), None);
        s.program = deny();
        assert_eq!(judge(&s), Some(Denied::Program));
        s.desktop = deny();
        assert_eq!(judge(&s), Some(Denied::DesktopApps));
        s.apps = deny();
        assert_eq!(judge(&s), Some(Denied::Apps));
        s.computer = deny();
        assert_eq!(judge(&s), Some(Denied::Computer));
        s.policy = Some(2);
        assert_eq!(judge(&s), Some(Denied::Policy));
        s.policy = Some(1);
        assert_eq!(judge(&s), None);
    }

    /// Windows makes and removes these keys while we watch them.
    #[test]
    fn changes_are_told_also_where_the_key_is_made_later() {
        use std::time::Duration;
        let top = format!(r"Software\hushmic-test-{}", std::process::id());
        let path = format!(r"{top}\a\b");
        let set = |value: &str| set(&path, value);
        let remove = || remove(&top);
        let mut changes = Changes::of([(Root::User, path.clone())]).unwrap();
        let mut told = |time| {
            let heard = changes.0[0].changed.wait(Some(Duration::from_millis(time)));
            changes.heard(0).unwrap();
            heard
        };
        assert!(!told(0));
        // Making the key makes those above it, one notice at the least.
        set("Allow");
        assert!(told(5000));
        while told(100) {}
        assert_eq!(text(Root::User, &path, "Value").as_deref(), Some("Allow"));
        for value in ["Deny", "Allow"] {
            set(value);
            assert!(told(5000), "{value}");
            assert_eq!(text(Root::User, &path, "Value").as_deref(), Some(value));
        }
        remove().ok().unwrap();
        assert!(told(5000), "it was removed");
        while told(100) {}
        set("Deny");
        assert!(told(5000), "it is there again");
        remove().ok().unwrap();
    }

    #[test]
    fn a_key_that_is_not_there_is_no_switch() {
        assert_eq!(text(Root::User, r"Software\No\Such\Key", "Value"), None);
        assert_eq!(number(Root::Computer, r"Software\No\Such\Key", "x"), None);
        // One that is there on every Windows.
        let version = r"Software\Microsoft\Windows NT\CurrentVersion";
        assert!(number(Root::Computer, version, "CurrentMajorVersionNumber") >= Some(10));
    }
}
