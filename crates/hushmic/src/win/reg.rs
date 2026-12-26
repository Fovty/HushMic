// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The registry below `HKEY_CURRENT_USER`: what HushMic writes there about
//! itself, and what it reads of the user's settings. Errors name the call.

use crate::sys::wide;
use std::io;
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS,
};
use windows_sys::Win32::System::Registry::*;

/// An open key, closed at the end.
pub struct Key(HKEY);

/// A value as it is stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Value {
    /// `REG_SZ`, `REG_DWORD`, …
    pub kind: u32,
    pub bytes: Vec<u8>,
}

impl Value {
    pub fn text(s: &str) -> Value {
        Value::text_of(REG_SZ, s)
    }

    /// A text of `kind` (`REG_SZ` or `REG_EXPAND_SZ`).
    pub fn text_of(kind: u32, s: &str) -> Value {
        Value {
            kind,
            bytes: wide(s).iter().flat_map(|u| u.to_le_bytes()).collect(),
        }
    }

    /// What it says, when it is a text. `%NAME%` in it stays as it is.
    pub fn as_text(&self) -> Option<String> {
        if self.kind != REG_SZ && self.kind != REG_EXPAND_SZ {
            return None;
        }
        // The NUL at the end belongs to it, but not every program writes it.
        let units: Vec<u16> = self
            .bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b))
            .take_while(|u| *u != 0)
            .collect();
        Some(String::from_utf16_lossy(&units))
    }

    pub fn as_number(&self) -> Option<u32> {
        match (self.kind, self.bytes.as_slice()) {
            (REG_DWORD, &[a, b, c, d]) => Some(u32::from_le_bytes([a, b, c, d])),
            _ => None,
        }
    }
}

/// The error `rc` of `call`; `None` when there was nothing to be found.
fn found(call: &str, at: &str, rc: u32) -> io::Result<Option<()>> {
    match rc {
        ERROR_SUCCESS => Ok(Some(())),
        ERROR_FILE_NOT_FOUND => Ok(None),
        _ => {
            let e = io::Error::from_raw_os_error(rc as i32);
            Err(io::Error::new(e.kind(), format!("{call} {at}: {e}")))
        }
    }
}

impl Key {
    /// The key at `path`, to read. None: there is none.
    pub fn open(path: &str) -> io::Result<Option<Key>> {
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY: a NUL-terminated path and one handle to write, which is
        // owned from here on.
        let rc = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                wide(path).as_ptr(),
                0,
                KEY_READ,
                &mut key,
            )
        };
        Ok(found("RegOpenKeyExW", path, rc)?.map(|()| Key(key)))
    }

    /// The key at `path`, to write; made if there is none. `lasting`: it
    /// stays (otherwise it is gone when the user signs out).
    pub fn create(path: &str, lasting: bool) -> io::Result<Key> {
        let mut key: HKEY = std::ptr::null_mut();
        let how = match lasting {
            true => REG_OPTION_NON_VOLATILE,
            false => REG_OPTION_VOLATILE,
        };
        // SAFETY: as above; no class, default security, nobody asks whether
        // it is new.
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                wide(path).as_ptr(),
                0,
                std::ptr::null(),
                how,
                KEY_READ | KEY_WRITE,
                std::ptr::null(),
                &mut key,
                std::ptr::null_mut(),
            )
        };
        match found("RegCreateKeyExW", path, rc)? {
            Some(()) => Ok(Key(key)),
            None => Err(io::ErrorKind::NotFound.into()),
        }
    }

    /// The value `name` ("" is the key's own, its default). None: not set.
    pub fn get(&self, name: &str) -> io::Result<Option<Value>> {
        let wname = wide(name);
        let mut bytes = vec![0u8; 256];
        loop {
            let (mut kind, mut len) = (0u32, bytes.len() as u32);
            // SAFETY: a live key, a NUL-terminated name, and a buffer with
            // its size.
            let rc = unsafe {
                RegQueryValueExW(
                    self.0,
                    wname.as_ptr(),
                    std::ptr::null(),
                    &mut kind,
                    bytes.as_mut_ptr(),
                    &mut len,
                )
            };
            // It may have grown since the last look, so ask until it fits.
            if rc == ERROR_MORE_DATA {
                bytes.resize((len as usize).max(bytes.len() * 2), 0);
                continue;
            }
            return Ok(found("RegQueryValueExW", name, rc)?.map(|()| {
                bytes.truncate(len as usize);
                Value { kind, bytes }
            }));
        }
    }

    pub fn set(&self, name: &str, value: &Value) -> io::Result<()> {
        // SAFETY: a live key, a NUL-terminated name, and the bytes with
        // their number.
        let rc = unsafe {
            RegSetValueExW(
                self.0,
                wide(name).as_ptr(),
                0,
                value.kind,
                value.bytes.as_ptr(),
                value.bytes.len() as u32,
            )
        };
        found("RegSetValueExW", name, rc).map(|_| ())
    }

    /// Take the value `name` away; nothing to do when it is not there.
    pub fn unset(&self, name: &str) -> io::Result<()> {
        // SAFETY: a live key and a NUL-terminated name.
        let rc = unsafe { RegDeleteValueW(self.0, wide(name).as_ptr()) };
        found("RegDeleteValueW", name, rc).map(|_| ())
    }

    /// Nothing is in it: no value, no key below it.
    pub fn is_empty(&self) -> io::Result<bool> {
        let (mut keys, mut values) = (0u32, 0u32);
        let none = std::ptr::null_mut();
        // SAFETY: a live key and two numbers to write; null where nobody asks.
        let rc = unsafe {
            RegQueryInfoKeyW(
                self.0,
                std::ptr::null_mut(),
                none,
                std::ptr::null(),
                &mut keys,
                none,
                none,
                &mut values,
                none,
                none,
                none,
                std::ptr::null_mut(),
            )
        };
        found("RegQueryInfoKeyW", "", rc)?;
        Ok(keys == 0 && values == 0)
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: opened by us, closed once.
        unsafe { RegCloseKey(self.0) };
    }
}

/// The value `name` of the key at `path`; None when either is missing.
pub fn get(path: &str, name: &str) -> io::Result<Option<Value>> {
    match Key::open(path)? {
        Some(k) => k.get(name),
        None => Ok(None),
    }
}

/// The names of the keys right below the one at `path`; none when it is
/// not there.
pub fn below(path: &str) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    let Some(key) = Key::open(path)? else {
        return Ok(names);
    };
    loop {
        // the longest name a key can have, and its NUL
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        let none = std::ptr::null_mut();
        // SAFETY: a live key and a buffer with its size; null where nobody
        // asks.
        let rc = unsafe {
            RegEnumKeyExW(
                key.0,
                names.len() as u32,
                name.as_mut_ptr(),
                &mut len,
                std::ptr::null(),
                none,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if rc == ERROR_NO_MORE_ITEMS {
            return Ok(names);
        }
        found("RegEnumKeyExW", path, rc)?;
        names.push(String::from_utf16_lossy(&name[..len as usize]));
    }
}

/// Take the value `name` of the key at `path` away, if there is one.
pub fn unset(path: &str, name: &str) -> io::Result<()> {
    if get(path, name)?.is_none() {
        return Ok(());
    }
    Key::create(path, true)?.unset(name)
}

/// Delete the key at `path` with all that is in it; nothing to do when it
/// is not there.
pub fn remove(path: &str) -> io::Result<()> {
    // SAFETY: a NUL-terminated path.
    let rc = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(path).as_ptr()) };
    found("RegDeleteTreeW", path, rc).map(|_| ())
}

/// Delete the key at `path` when nothing is in it.
pub fn remove_empty(path: &str) -> io::Result<()> {
    match Key::open(path)? {
        Some(key) if key.is_empty()? => remove(path),
        _ => Ok(()),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A key for one test, gone with it.
    pub(crate) struct Scratch(pub String);

    impl Scratch {
        pub(crate) fn new(tag: &str) -> Scratch {
            let path = format!(r"Software\HushMic test {tag} {}", std::process::id());
            remove(&path).unwrap();
            Scratch(path)
        }

        pub(crate) fn below(&self, path: &str) -> String {
            format!(r"{}\{path}", self.0)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = remove(&self.0);
        }
    }

    #[test]
    fn a_value_comes_back_as_it_was_written() {
        let at = Scratch::new("values");
        assert_eq!(get(&at.0, "a").unwrap(), None, "no key yet");
        let key = Key::create(&at.0, false).unwrap();
        assert!(key.is_empty().unwrap());
        for v in [
            Value::text("Jörg Müller"),
            Value::text(""),
            Value::text(&"long ".repeat(500)),
            Value::text_of(REG_EXPAND_SZ, r"%USERPROFILE%\bin"),
            Value {
                kind: REG_DWORD,
                bytes: vec![1, 0, 0, 0],
            },
            Value {
                kind: REG_BINARY,
                bytes: Vec::new(),
            },
        ] {
            key.set("a", &v).unwrap();
            assert_eq!(get(&at.0, "a").unwrap(), Some(v));
        }
        key.set("", &Value::text("the key's own")).unwrap();
        assert_eq!(
            key.get("").unwrap().unwrap().as_text().as_deref(),
            Some("the key's own")
        );
        assert!(!key.is_empty().unwrap());
        key.unset("a").unwrap();
        key.unset("a").unwrap();
        assert_eq!(key.get("a").unwrap(), None);
    }

    #[test]
    fn only_an_empty_key_is_removed_as_one() {
        let at = Scratch::new("empty");
        remove_empty(&at.0).unwrap();
        let value = Key::create(&at.below("value"), true).unwrap();
        value.set("", &Value::text("")).unwrap();
        Key::create(&at.below(r"key\below"), true).unwrap();
        for name in ["value", "key"] {
            remove_empty(&at.below(name)).unwrap();
            assert!(Key::open(&at.below(name)).unwrap().is_some(), "{name}");
        }
        remove_empty(&at.below(r"key\below")).unwrap();
        remove_empty(&at.below("key")).unwrap();
        assert_eq!(below(&at.0).unwrap(), ["value"]);
    }

    #[test]
    fn the_keys_below_one_are_listed() {
        let at = Scratch::new("below");
        assert!(below(&at.0).unwrap().is_empty(), "no key yet");
        for name in ["b", "a", "Jörg"] {
            Key::create(&at.below(name), false).unwrap();
        }
        let mut names = below(&at.0).unwrap();
        names.sort();
        assert_eq!(names, ["Jörg", "a", "b"]);
    }

    #[test]
    fn what_is_not_a_text_or_a_number_is_neither() {
        let number = Value {
            kind: REG_DWORD,
            bytes: vec![5, 1, 0, 0],
        };
        assert_eq!((number.as_number(), number.as_text()), (Some(261), None));
        let short = Value {
            kind: REG_DWORD,
            bytes: vec![1],
        };
        assert_eq!(short.as_number(), None);
        // without its NUL, as some programs write it
        let bare = Value {
            kind: REG_SZ,
            bytes: vec![b'a', 0, b'b', 0],
        };
        assert_eq!(bare.as_text().as_deref(), Some("ab"));
        assert_eq!(bare.as_number(), None);
    }

    #[test]
    fn removing_what_is_not_there_is_no_error() {
        let at = Scratch::new("remove");
        remove(&at.0).unwrap();
        unset(&at.0, "x").unwrap();
        Key::create(&at.below(r"a\b"), true).unwrap();
        assert!(Key::open(&at.below("a")).unwrap().is_some());
        remove(&at.0).unwrap();
        assert!(Key::open(&at.0).unwrap().is_none());
    }
}
