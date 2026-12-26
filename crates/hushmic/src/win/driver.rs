// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! `hushmic driver install|remove usb-mic|vb-cable`: a driver's setup. The
//! USB microphone's needs administrator rights, so the app starts this
//! program once more with them, after the user's click and Windows'
//! question ([`with_rights`]). VB-CABLE's own setup asks for them itself.
//! `hushmic driver installed` names those HushMic installed, for its own
//! setup program.
//!
//! The program lies where every program of the user can write. So the one
//! with the rights takes nothing from the user it does not check: two words,
//! no variable of the environment, nothing from the settings. The driver's
//! files are those beside the program, and [`hushmic_usbmic::driver`] knows
//! them by their SHA-256. What it writes down goes where only
//! administrators can put a file, or a link to one.

use super::setup::{is_ours, package, vb_cable, Ended, Job};
use crate::sys::failed;
use hushmic_live::proto::{Installed, Output};
use hushmic_live::win::cable;
use hushmic_live::win::elevated::{declined, Elevated};
use std::fmt::Display;
use std::fs::File;
use std::io::{self, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// The process with the rights has limits of its own for every step; this
/// one is for what nobody thought of.
const LONGEST: Duration = Duration::from_secs(10 * 60);

/// The setup, as its own program. Its exit code is an [`Ended`].
pub fn run(args: &[String]) -> i32 {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    if words == ["installed"] {
        for way in [Output::UsbMic, Output::VbCable] {
            if is_ours(way) {
                println!("{}", way.as_str());
            }
        }
        return 0;
    }
    let ended = match asked(&words) {
        Some((job, Output::VbCable)) => match vb_cable(job) {
            Ok(()) if cable::state() == Installed::Restart => Ended::Restart,
            result => result.into(),
        },
        Some((job, Output::UsbMic)) => match has_rights() {
            Ok(true) => usb(job),
            Ok(false) => with_rights(job, Output::UsbMic),
            Err(e) => {
                eprintln!("hushmic: {e}");
                Ended::Failed
            }
        },
        None => {
            eprintln!(
                "usage: hushmic driver install|remove usb-mic|vb-cable\n       \
                 hushmic driver installed"
            );
            Ended::Usage
        }
    };
    ended.code()
}

/// Exactly two words, both known.
fn asked(words: &[&str]) -> Option<(Job, Output)> {
    let (job, way) = match words {
        ["install", way] => (Job::Install, way),
        ["remove", way] => (Job::Remove, way),
        _ => return None,
    };
    match *way {
        "usb-mic" => Some((job, Output::UsbMic)),
        "vb-cable" => Some((job, Output::VbCable)),
        _ => None,
    }
}

// --- with administrator rights ----------------------------------------------

fn usb(job: Job) -> Ended {
    let mut log = Log::open();
    log.line(&format!(
        "HushMic {}: {} the HushMic microphone's driver",
        env!("CARGO_PKG_VERSION"),
        job.word()
    ));
    // Whatever goes wrong in there: the app waits for an answer.
    let ended = std::panic::catch_unwind(|| do_usb(job)).unwrap_or_else(|p| {
        Err(io::Error::other(format!(
            "the setup ended early: {}",
            crate::win::crash::message(&*p)
        )))
    });
    let (ended, how) = match ended {
        Ok(ended) => (ended, format!("{ended:?}")),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => (Ended::Wrong, e.to_string()),
        Err(e) => (Ended::Failed, e.to_string()),
    };
    log.line(&how);
    ended
}

fn do_usb(job: Job) -> io::Result<Ended> {
    use hushmic_usbmic::driver::{self, State};
    match job {
        Job::Remove => Ok(match driver::remove()? {
            State::Restart => Ended::Restart,
            _ => Ended::Done,
        }),
        Job::Install => {
            let files = package(Output::UsbMic).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "the driver's files are not beside the program",
                )
            })?;
            Ok(match driver::install(&files)? {
                State::Yes(_) => Ended::Done,
                State::Restart => Ended::Restart,
                other => return Err(io::Error::other(format!("afterwards it is {other:?}"))),
            })
        }
    }
}

fn has_rights() -> io::Result<bool> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: a pseudo handle, and room for the token's.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(failed("OpenProcessToken"));
    }
    // SAFETY: just opened, and nobody else's.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut size = 0;
    // SAFETY: the struct this question fills, with its size.
    let ok = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenElevation,
            (&raw mut elevation).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        )
    };
    match ok {
        0 => Err(failed("GetTokenInformation(TokenElevation)")),
        _ => Ok(elevation.TokenIsElevated != 0),
    }
}

/// The driver's setup has a log of its own: the app cannot hear the process
/// that does it.
struct Log(Option<File>);

/// The log starts over at this size.
const LOG_LIMIT: u64 = 256 * 1024;

/// `C:\Windows\Logs\HushMic\driver.log`. Programs without administrator
/// rights can read there and not write.
pub fn log_file() -> Option<PathBuf> {
    let mut path = [0u16; 300];
    // SAFETY: a buffer with its size.
    let n = unsafe { GetSystemWindowsDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    let windows = path.get(..n).filter(|p| !p.is_empty())?;
    let windows = PathBuf::from(String::from_utf16(windows).ok()?);
    Some(windows.join("Logs").join("HushMic").join("driver.log"))
}

impl Log {
    fn open() -> Log {
        let open = || -> io::Result<File> {
            let file = log_file().ok_or_else(|| failed("GetSystemWindowsDirectoryW"))?;
            if let Some(folder) = file.parent() {
                std::fs::create_dir_all(folder)?;
            }
            let over = std::fs::metadata(&file).is_ok_and(|m| m.len() > LOG_LIMIT);
            let mut how = File::options();
            how.create(true);
            match over {
                true => how.write(true).truncate(true),
                false => how.append(true),
            };
            how.open(file)
        };
        Log(open()
            .map_err(|e| eprintln!("hushmic: no log of the driver's setup: {e}"))
            .ok())
    }

    fn line(&mut self, text: &str) {
        println!("{text}");
        if let Some(f) = &mut self.0 {
            let now = crate::win::crash::utc(std::time::SystemTime::now());
            let _ = writeln!(f, "{now} {text}");
        }
    }
}

// --- to get them ------------------------------------------------------------

/// Runs `hushmic driver JOB WAY` with administrator rights, waits for it,
/// and says how it ended. Windows asks the user first.
pub fn with_rights(job: Job, way: Output) -> Ended {
    let not_started = |why: &dyn Display| {
        eprintln!("hushmic: the driver's setup did not start: {why}");
        Ended::Failed
    };
    let me = match std::env::current_exe() {
        Ok(me) => me,
        Err(e) => return not_started(&e),
    };
    let words = format!("driver {} {}", job.word(), way.as_str());
    let process = match Elevated::start(&me, &words) {
        Ok(p) => p,
        Err(e) if declined(&e) => return Ended::Declined,
        Err(e) => return not_started(&e),
    };
    let begun = Instant::now();
    while begun.elapsed() < LONGEST {
        if let Some(code) = process.ended() {
            return Ended::of(code as i32);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    eprintln!("hushmic: the driver's setup does not end");
    Ended::Failed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_takes_two_known_words_and_nothing_else() {
        assert_eq!(
            asked(&["install", "usb-mic"]),
            Some((Job::Install, Output::UsbMic))
        );
        assert_eq!(
            asked(&["remove", "vb-cable"]),
            Some((Job::Remove, Output::VbCable))
        );
        for no in [
            &[][..],
            &["install"],
            &["install", "usb-mic", r"C:\Users\Public\files"],
            &["install", "usb-mic", "--files=x"],
            &["INSTALL", "usb-mic"],
            &["install", "usb_mic"],
            &["remove", "usb-mic", "vb-cable"],
            &["remove", "vb-cable", r"C:\Users\Public\files"],
            &["", "usb-mic"],
        ] {
            assert_eq!(asked(no), None, "{no:?}");
        }
        assert_eq!(run(&["install".into()]), Ended::Usage.code());
    }

    #[test]
    fn the_log_lies_in_windows_own_folder() {
        let log = log_file().unwrap();
        assert!(log.is_absolute());
        assert!(log.ends_with(r"Logs\HushMic\driver.log"), "{log:?}");
        let windows = log.ancestors().nth(3).unwrap();
        assert!(windows.join("System32").is_dir(), "{windows:?}");
    }

    #[test]
    fn it_knows_whether_it_has_the_rights() {
        // Where the tests run it can be either; the question must work.
        has_rights().unwrap();
    }
}
