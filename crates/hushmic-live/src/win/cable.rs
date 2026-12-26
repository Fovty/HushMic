// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! VB-CABLE: where its two ends are, how old it is, and VB-Audio's setup of
//! it.

use super::com::{from_wide, given_text, wide, At, Com};
use super::elevated::{declined, Elevated};
use super::nodes::{sound_devices, Node};
use super::trust::Held;
use super::{devices, policy, Error};
use crate::defaults::Defaults;
use crate::ends::{kind, Kind, CABLE};
use crate::package::{self, SETUP, SIGNED};
use crate::proto::{Installed, Job, Output, SetupFault};
use crate::setup::{self, Computer};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::GetShortPathNameW;
use windows::Win32::UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath, KF_FLAG_DEFAULT};

pub use crate::ends::{Cable, OLDEST};

/// The cable, when both its ends are there: also one that is too old (see
/// [`OLDEST`]). None: there is none, or it cannot be used now; [`state`]
/// says why.
pub fn find() -> Option<Cable> {
    devices::facts().cable().1
}

pub fn state() -> Installed {
    devices::look().cable
}

// --- setting it up and taking it away ---------------------------------------------

/// Runs VB-Audio's own setup from `package` (the unpacked files as VB-Audio
/// ships them, and nothing else): checks them, lets Windows ask the user,
/// waits until the cable is there, and gives the default devices back that
/// the setup moved. In the `state` folder HushMic notes that the cable is
/// one it installed. Blocks for as long as that takes: call it on its own
/// thread.
///
/// Ok also when only a restart of Windows is missing ([`state`] says so
/// then), and when there was nothing to do.
pub fn install(package: &Path, state: &Path) -> Result<(), SetupFault> {
    with_computer(Some(package), state, |c| setup::install(c))
}

/// Runs the same setup to take the cable away again, if HushMic installed
/// it (else it fails). Without the package it takes the copy VB-Audio's
/// setup left on this computer. Close the cable before: what a program
/// still uses goes with the next start of Windows only, and until then no
/// new one can be installed.
pub fn remove(package: Option<&Path>, state: &Path) -> Result<(), SetupFault> {
    with_computer(package, state, |c| setup::remove(c))
}

/// The cable that is there is one HushMic installed, not one the user had
/// before or set up again since.
pub fn is_ours(state: &Path) -> bool {
    Record::read(state).is_some_and(|r| r.is_there())
}

fn with_computer(
    package: Option<&Path>,
    state: &Path,
    run: impl FnOnce(&mut Here) -> Result<(), SetupFault>,
) -> Result<(), SetupFault> {
    // One at a time: a second setup ends without a word while one runs.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    // Without it every look would start COM anew.
    let _com = Com::enter();
    run(&mut Here {
        package,
        state,
        before: defaults_without_the_cable(),
        refused: None,
        running: None,
    })
}

/// This computer, for [`setup`].
struct Here<'a> {
    package: Option<&'a Path>,
    state: &'a Path,
    /// The default devices from before the setup.
    before: Option<Defaults>,
    /// Why they could not be chosen again, as it was last said.
    refused: Option<Error>,
    running: Option<Running>,
}

struct Running {
    setup: Elevated,
    /// The files it works with stay as they were checked.
    _held: Vec<Held>,
}

impl Computer for Here<'_> {
    fn cable(&mut self) -> (Installed, bool) {
        let facts = devices::facts();
        (facts.cable().0, facts.moves())
    }

    fn start(&mut self, job: Job) -> Result<(), SetupFault> {
        let (setup, held) = checked(job, self.package).map_err(|why| {
            eprintln!("hushmic: VB-CABLE's setup is not started: {why}");
            SetupFault::Wrong
        })?;
        let (setup, switches) = (readable(setup), setup::switches(job));
        let setup = Elevated::start(&setup, switches).map_err(|e| match declined(&e) {
            true => SetupFault::Declined,
            false => {
                eprintln!("hushmic: VB-CABLE's setup did not start: {e}");
                SetupFault::Failed
            }
        })?;
        self.running = Some(Running { setup, _held: held });
        Ok(())
    }

    fn runs(&mut self) -> bool {
        let Some(code) = self.running.as_ref().map(|r| r.setup.ended()) else {
            return false;
        };
        if let Some(code) = code {
            eprintln!("hushmic: VB-CABLE's setup has ended ({code})");
            self.running = None;
        }
        code.is_none()
    }

    fn give_back(&mut self) {
        let Some(before) = &self.before else { return };
        // Most of the time nothing has changed.
        if policy::defaults().is_ok_and(|now| now == *before) {
            return;
        }
        let new = own_ends();
        match policy::give_back(before, |id| new.iter().any(|n| n == id)) {
            Ok(0) => {}
            Ok(_) => eprintln!(
                "hushmic: Windows had made VB-CABLE a default device; the one from before is \
                 chosen again"
            ),
            Err(e) if self.refused.as_ref() == Some(&e) => {}
            Err(e) => {
                eprintln!("hushmic: VB-CABLE may stay a default device: {e}");
                self.refused = Some(e);
            }
        }
    }

    fn remember(&mut self) {
        let Some(record) = Record::of_the_cable() else {
            return;
        };
        if let Err(e) = record.write(self.state) {
            eprintln!("hushmic: cannot note that VB-CABLE was installed by HushMic: {e}");
        }
    }

    fn forget(&mut self) {
        // It may never have been there.
        let _ = std::fs::remove_file(Record::file(self.state));
    }

    fn is_ours(&mut self) -> bool {
        is_ours(self.state)
    }

    fn wait(&mut self, time: Duration) {
        std::thread::sleep(time);
    }
}

fn own_ends() -> Vec<String> {
    let ends = devices::facts().ends.into_iter();
    ends.filter(|e| kind(e) == Kind::Own(Output::VbCable))
        .map(|e| e.id)
        .collect()
}

/// (An older cable that is replaced has nothing to be given back.)
fn defaults_without_the_cable() -> Option<Defaults> {
    let now = policy::defaults().ok()?;
    let ours = own_ends();
    Some(now.without(|id| ours.iter().any(|end| end == id)))
}

// --- whose it is ------------------------------------------------------------------

/// What HushMic remembers of the cable it installed: enough to tell it from
/// one that was set up later.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    instance: String,
    came: u64,
}

impl Record {
    fn file(state: &Path) -> PathBuf {
        state.join("vb-cable.json")
    }

    fn read(state: &Path) -> Option<Record> {
        let text = std::fs::read_to_string(Record::file(state)).ok()?;
        serde_json::from_str(&text).ok()
    }

    fn write(&self, state: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(state)?;
        std::fs::write(Record::file(state), serde_json::to_string(self)?)
    }

    fn of(device: Node) -> Option<Record> {
        Some(Record {
            instance: device.instance()?,
            came: device.came()?,
        })
    }

    fn of_the_cable() -> Option<Record> {
        sound_devices()
            .into_iter()
            .filter(|n| is_cable(*n))
            .find_map(Record::of)
    }

    fn is_there(&self) -> bool {
        let device = Node::find(&self.instance).filter(|n| is_cable(*n));
        device.and_then(Record::of).as_ref() == Some(self)
    }
}

fn is_cable(device: Node) -> bool {
    let ids = device.hardware_ids();
    ids.iter().any(|id| id.eq_ignore_ascii_case(CABLE))
}

// --- the package --------------------------------------------------------------------

/// The setup program to start, and the files it works with, which stay as
/// they are for as long as they are held.
fn checked(job: Job, package: Option<&Path>) -> Result<(PathBuf, Vec<Held>), String> {
    let from_package = match package {
        Some(folder) => whole(folder),
        None => Err("it is not here".into()),
    };
    match job {
        Job::Remove => from_package.or_else(|why| {
            left_here().map_err(|e| format!("{why}; and of the one on this computer: {e}"))
        }),
        Job::Install => from_package,
    }
}

/// Checks a folder: VB-Audio's package, all of it and nothing else.
pub fn check(package: &Path) -> Result<(), String> {
    whole(package).map(drop)
}

fn whole(folder: &Path) -> Result<(PathBuf, Vec<Held>), String> {
    let cannot = |e| format!("{}: {e}", folder.display());
    // Windows starts the setup from a folder of its own.
    let folder = &std::path::absolute(folder).map_err(cannot)?;
    let mut held = Vec::new();
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).map_err(cannot)? {
        let entry = entry.map_err(cannot)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // Folders and links are not opened: none belongs there.
        let hash = match entry.file_type().map_err(cannot)?.is_file() {
            true => {
                let mut file = Held::open(&entry.path()).map_err(cannot)?;
                let hash = file.sha256().map_err(cannot)?;
                held.push(file);
                hash
            }
            false => String::new(),
        };
        found.push((name, hash));
    }
    package::check(&found).map_err(|e| format!("{}: {e}", folder.display()))?;
    for (name, by) in SIGNED {
        signed(&Held::open(&folder.join(name)).map_err(cannot)?, name, by)?;
    }
    Ok((folder.join(SETUP), held))
}

/// The copy of the setup by which Windows removes the cable (Settings >
/// Apps). Only administrators can write where it lies.
fn left_here() -> Result<(PathBuf, Vec<Held>), String> {
    let programs = program_files().map_err(|e| e.to_string())?;
    let path = programs.join(r"VB\CABLE").join(SETUP);
    let cannot = |e| format!("{}: {e}", path.display());
    let mut file = Held::open(&path).map_err(cannot)?;
    if !package::is(SETUP, &file.sha256().map_err(cannot)?) {
        return Err(format!("{} is of another version", path.display()));
    }
    let (name, by) = SIGNED[0];
    signed(&file, name, by)?;
    Ok((path, vec![file]))
}

/// The same program by a name it can read itself. VB-Audio's setup looks for
/// its files in the old way, which knows the letters of one code page: below
/// a Russian user name on an English Windows it finds nothing. For such
/// folders Windows keeps a short name too, as a rule, on its own drive.
fn readable(program: PathBuf) -> PathBuf {
    let is_plain = |p: &Path| p.to_str().is_some_and(str::is_ascii);
    let (Some(folder), Some(file)) = (program.parent(), program.file_name()) else {
        return program;
    };
    if is_plain(&program) {
        return program;
    }
    match short(folder).filter(|f| is_plain(f)) {
        Some(folder) => folder.join(file),
        // It may still be of the right code page.
        None => program,
    }
}

/// `C:\USERS\F934~1`: each part by its short name, where it has one.
fn short(path: &Path) -> Option<PathBuf> {
    let path = wide(path);
    let path = PCWSTR(path.as_ptr());
    // SAFETY: a NUL-terminated path; then also a buffer of the length the
    // first call asks for.
    unsafe {
        let mut name = vec![0; GetShortPathNameW(path, None) as usize];
        let len = GetShortPathNameW(path, Some(&mut name)) as usize;
        (len > 0 && len < name.len()).then(|| from_wide(&name).into())
    }
}

/// (The variable of that name is the user's to change.)
fn program_files() -> Result<PathBuf, Error> {
    // SAFETY: a constant, and a string that is ours to free.
    unsafe {
        SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None)
            .map(|p| given_text(p).into())
    }
    .at("SHGetKnownFolderPath")
}

fn signed(file: &Held, name: &str, by: &str) -> Result<(), String> {
    let signed = file.signed().map_err(|e| format!("{name}: {e}"))?;
    match signed.by == by {
        true => Ok(()),
        false => Err(format!("{name} is signed by {:?}", signed.by)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hushmic-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Whatever else lies there would run with administrator rights, or could.
    #[test]
    fn a_folder_that_is_not_the_package_is_refused() {
        let dir = folder("package");
        let why = || check(&dir).unwrap_err();
        assert!(why().ends_with("is missing"), "{}", why());
        std::fs::write(dir.join(SETUP), "MZ").unwrap();
        assert!(
            why().ends_with("is not the file VB-Audio published"),
            "{}",
            why()
        );
        std::fs::remove_file(dir.join(SETUP)).unwrap();
        std::fs::create_dir(dir.join(SETUP)).unwrap();
        assert!(
            why().ends_with("is not the file VB-Audio published"),
            "{}",
            why()
        );
        std::fs::remove_dir(dir.join(SETUP)).unwrap();
        std::fs::write(dir.join("version.dll"), "MZ").unwrap();
        assert!(
            why().ends_with("version.dll does not belong there"),
            "{}",
            why()
        );
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(check(&dir).is_err(), "no folder at all");
        // Nothing was started, and nothing noted.
        let state = folder("package-state");
        assert_eq!(checked(Job::Install, None).unwrap_err(), "it is not here");
        assert!(!is_ours(&state));
        std::fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn a_cable_is_ours_by_the_moment_it_came() {
        let dir = folder("record");
        let state = dir.join("not there yet");
        assert!(!is_ours(&state));
        // The sound device of this computer that comes first stands for the
        // cable where there is none.
        let Some(real) = Record::of_the_cable() else {
            let other = sound_devices().into_iter().find_map(Record::of);
            if let Some(other) = other {
                other.write(&state).unwrap();
                assert!(!is_ours(&state), "it is no cable");
            }
            std::fs::remove_dir_all(&dir).unwrap();
            return;
        };
        real.write(&state).unwrap();
        assert!(is_ours(&state));
        let Record { instance, came } = real;
        for other in [
            Record {
                instance: instance.clone(),
                came: came + 1,
            },
            Record {
                instance: r"ROOT\MEDIA\9999".into(),
                came,
            },
        ] {
            other.write(&state).unwrap();
            assert!(!is_ours(&state));
        }
        std::fs::write(Record::file(&state), "{}").unwrap();
        assert!(!is_ours(&state));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// As below the home folder of a user with such a name.
    #[test]
    fn the_setup_is_started_by_a_name_it_can_read() {
        let plain = PathBuf::from(r"C:\Some where\else").join(SETUP);
        assert_eq!(readable(plain.clone()), plain);
        let dir = folder("Жанна 麦克风");
        let setup = dir.join("vb cable").join(SETUP);
        std::fs::create_dir(dir.join("vb cable")).unwrap();
        std::fs::write(&setup, "MZ").unwrap();
        let name = readable(setup.clone());
        assert_eq!(name.file_name(), setup.file_name());
        assert_eq!(std::fs::read(&name).unwrap(), b"MZ");
        // Drives other than Windows' own may have no short names.
        if short(&dir).is_some_and(|d| d != dir) {
            assert!(name.to_str().is_some_and(str::is_ascii), "{name:?}");
        }
        let nowhere = dir.join("no such folder").join(SETUP);
        assert_eq!(readable(nowhere.clone()), nowhere);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn programs_lie_where_windows_says() {
        assert!(program_files().unwrap().join("Common Files").is_dir());
    }
}
