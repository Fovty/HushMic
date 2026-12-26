// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What Windows reads of `hushmic.exe` before a line of it runs: the icon,
//! the version and the manifest (`res/`, put in by `build.rs`).
#![cfg(windows)]

use std::os::windows::ffi::OsStrExt;
use windows_sys::Win32::Foundation::FreeLibrary;
use windows_sys::Win32::System::LibraryLoader::{
    FindResourceW, LoadLibraryExW, LoadResource, LockResource, SizeofResource,
    LOAD_LIBRARY_AS_DATAFILE,
};

const PROGRAM: &str = env!("CARGO_BIN_EXE_hushmic");
const ICON: u16 = 3;
const ICON_GROUP: u16 = 14;
const VERSION: u16 = 16;
const MANIFEST: u16 = 24;

/// A resource of the program, by the numbers of its kind and its name.
fn resource(kind: u16, name: u16) -> Option<Vec<u8>> {
    let path: Vec<u16> = std::ffi::OsStr::new(PROGRAM)
        .encode_wide()
        .chain([0])
        .collect();
    // SAFETY: the path ends in a zero, a number below 65536 stands for a name
    // in the two pointers, and the bytes are copied before the file is let go.
    unsafe {
        let file = LoadLibraryExW(
            path.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_AS_DATAFILE,
        );
        assert!(!file.is_null(), "{}", std::io::Error::last_os_error());
        let found = FindResourceW(file, name as usize as _, kind as usize as _);
        let bytes = (!found.is_null()).then(|| {
            let start = LockResource(LoadResource(file, found)).cast::<u8>();
            std::slice::from_raw_parts(start, SizeofResource(file, found) as usize).to_vec()
        });
        FreeLibrary(file);
        bytes
    }
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
}

/// Shells wait for a console program and get its output; the manifest keeps
/// the console window away when the desktop starts it.
#[test]
fn a_console_program_that_opens_no_console_window() {
    let file = std::fs::read(PROGRAM).unwrap();
    let pe = u32::from_le_bytes(file[0x3c..0x40].try_into().unwrap()) as usize;
    assert_eq!(&file[pe..pe + 4], b"PE\0\0");
    assert_eq!(u16_at(&file, pe + 4), 0x8664, "not an x64 program");
    assert_eq!(u16_at(&file, pe + 24 + 68), 3, "not a console program");

    let manifest = String::from_utf8(resource(MANIFEST, 1).expect("no manifest")).unwrap();
    for (element, value) in [
        ("consoleAllocationPolicy", "detached"),
        ("dpiAwareness", "PerMonitorV2"),
        ("activeCodePage", "UTF-8"),
    ] {
        let start = manifest
            .find(&format!("<{element} "))
            .unwrap_or_else(|| panic!("no {element} in the manifest"));
        assert!(
            manifest[start..]
                .split_once('>')
                .is_some_and(|(_, rest)| rest.starts_with(&format!("{value}</"))),
            "{element} is not {value}"
        );
    }
    assert!(manifest.contains(r#"level="asInvoker""#));
}

#[test]
fn it_says_its_name_and_version() {
    let bytes = resource(VERSION, 1).expect("no version");
    let (pairs, _) = bytes.as_chunks();
    let words: Vec<u16> = pairs.iter().map(|b| u16::from_le_bytes(*b)).collect();
    let text = String::from_utf16_lossy(&words);
    let mut parts = text.split('\0').filter(|s| !s.is_empty());
    let mut value = |key: &str| {
        // a character of length and kind may stand before each key
        parts.find(|s| s.ends_with(key));
        parts.next().map(str::to_string)
    };
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(value("FileDescription").as_deref(), Some("HushMic"));
    assert_eq!(value("FileVersion").as_deref(), Some(version));
    assert_eq!(value("ProductName").as_deref(), Some("HushMic"));
    assert_eq!(value("ProductVersion").as_deref(), Some(version));

    // the numbers follow the mark of the block
    let mark = words
        .windows(2)
        .position(|w| w == [0x04bd, 0xfeef])
        .unwrap();
    let numbers: [u16; 3] = [words[mark + 5], words[mark + 4], words[mark + 7]];
    let expected = [
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH"),
    ];
    assert_eq!(numbers.map(|n| n.to_string()), expected);
}

#[test]
fn its_icon_has_every_size() {
    let group = resource(ICON_GROUP, 1).expect("no icon");
    let (entries, _) = group[6..].as_chunks::<14>();
    let sizes = entries.iter().map(|entry| {
        assert!(resource(ICON, u16_at(entry, 12)).is_some());
        match entry[0] {
            0 => 256,
            size => u16::from(size),
        }
    });
    assert!(sizes.eq([16, 22, 24, 32, 48, 64, 128, 256]));
}

/// Whoever can write into the program's folder could give it a library of
/// that name, and with it the rights Windows gives the driver's setup.
#[test]
fn it_loads_no_library_that_lies_beside_it() {
    let folder = std::env::temp_dir().join(format!("hushmic-beside-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let copy = folder.join("hushmic.exe");
    std::fs::copy(PROGRAM, &copy).unwrap();
    let files = std::fs::read_dir(r"C:\Windows\System32").unwrap();
    let names: Vec<_> = files
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.to_lowercase().ends_with(".dll"))
        .collect();
    // a note about a cable, so that it looks for one
    let home = folder.join("home");
    std::fs::create_dir_all(home.join("state")).unwrap();
    let note = r#"{"instance":"ROOT\\MEDIA\\0000","came":0}"#;
    std::fs::write(home.join(r"state\vb-cable.json"), note).unwrap();

    // The second one goes through the code for the drivers, which also runs
    // with administrator rights.
    let commands = [&["--version"][..], &["driver", "installed"]];
    let answers_beside = |names: &[String]| {
        let files = names.iter().map(|name| folder.join(name));
        for file in files.clone() {
            std::fs::write(file, "not a library").unwrap();
        }
        let answers = commands.map(|words| {
            let mut command = std::process::Command::new(&copy);
            let run = command.args(words).env("HUSHMIC_HOME", &home).output();
            run.map(|run| (run.status.code(), run.stdout)).unwrap()
        });
        for file in files {
            std::fs::remove_file(file).unwrap();
        }
        answers
    };
    let alone = answers_beside(&[]);
    assert!(alone.iter().all(|(code, _)| *code == Some(0)), "{alone:?}");
    let unmoved = |names: &[String]| answers_beside(names) == alone;

    let mut taken = &names[..];
    let right = unmoved(taken);
    while !right && taken.len() > 1 {
        let (some, others) = taken.split_at(taken.len() / 2);
        taken = if unmoved(some) { others } else { some };
    }
    let _ = std::fs::remove_dir_all(&folder);
    assert!(
        right,
        "it takes {taken:?} from its own folder: see .cargo/config.toml"
    );
}
