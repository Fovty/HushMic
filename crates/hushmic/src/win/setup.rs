// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Setting up a way out, and taking away what HushMic installed for it: the
//! app's side. VB-CABLE's own setup asks for administrator rights itself;
//! the HushMic microphone's driver is installed by [`super::driver`], this
//! program once more with those rights. Both run on a thread of their own
//! and say how it went as [`Audio::Setup`](super::live::Audio).

use super::faults::{helps, name, stands};
use crate::appstate::AppRef;
pub use hushmic_live::proto::Job;
use hushmic_live::proto::{Installed, Output, SetupFault};
use std::path::{Path, PathBuf};

/// Where the user gets VB-CABLE when it did not come with HushMic.
pub const CABLE_PAGE: &str = "https://vb-audio.com/Cable/";
/// What the user can do where [`Plan::SwitchOn`] did not work.
pub const SWITCH_ON: &str = "turn on CABLE Input and CABLE Output under Settings > System > \
    Sound > All sound devices, or VB-Audio Virtual Cable in the Device Manager";
/// What else takes a driver away.
pub const BY_WINDOWS: &str = "Windows can remove it: Settings > Apps > Installed apps";

/// How a setup or a removal ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Done {
    pub job: Job,
    pub output: Output,
    pub result: Result<(), SetupFault>,
}

/// What there is to do for a job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Nothing: that is how it is already.
    Nothing(String),
    /// Its setup did not come with HushMic: the user gets it there.
    Page(&'static str),
    /// Its ends are switched off in Windows' sound settings.
    SwitchOn,
    Run,
}

/// What HushMic can do for a way out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Means {
    /// What it is installed from came with HushMic.
    pub packaged: bool,
    /// HushMic installed what is there, or what is left of it.
    pub ours: bool,
}

impl Means {
    #[cfg(windows)]
    pub fn of(way: Output) -> Means {
        Means {
            packaged: package(way).is_some(),
            ours: is_ours(way),
        }
    }
}

/// How to do `job` where the way out stands like `there`. Err: why it can't
/// be done, in plain English.
pub fn plan(job: Job, way: Output, there: &Installed, means: Means) -> Result<Plan, String> {
    let is = format!("{} {}", name(way), stands(way, there));
    let help = || helps(way, there).map_or(is.clone(), |h| format!("{is} ({h})"));
    match (job, there) {
        // Also what another program's uninstaller left of it.
        (Job::Remove, _) if means.ours => Ok(Plan::Run),
        (Job::Remove, Installed::No) => Ok(Plan::Nothing(is)),
        // Other programs may need it.
        (Job::Remove, _) => Err(format!(
            "HushMic did not install {}, so it stays ({BY_WINDOWS})",
            name(way)
        )),
        (Job::Install, Installed::Yes { .. }) => Ok(Plan::Nothing(is)),
        (Job::Install, Installed::Restart | Installed::New { .. }) => Err(help()),
        // Another program's: HushMic never replaces it.
        (Job::Install, Installed::Old { .. }) if way == Output::UsbMic => Err(help()),
        (Job::Install, Installed::Off { .. }) => match way {
            Output::VbCable => Ok(Plan::SwitchOn),
            Output::UsbMic => Err(help()),
        },
        (Job::Install, _) => match (way, means.packaged) {
            (_, true) => Ok(Plan::Run),
            (Output::VbCable, false) => Ok(Plan::Page(CABLE_PAGE)),
            (Output::UsbMic, false) => {
                Err("the driver's files are not beside HushMic; install HushMic again".into())
            }
        },
    }
}

/// What to do before saying yes to Windows. `using`: the programs that
/// record this way out. VB-CABLE's own setup can't take a driver away that
/// is in use; the USB microphone's is unplugged first.
pub fn close_first(job: Job, way: Output, using: &[AppRef]) -> Option<String> {
    let names: Vec<&str> = (using.iter())
        .map(|a| a.name.as_deref().unwrap_or("the app that records"))
        .collect();
    let matters = job == Job::Remove && way == Output::VbCable && !names.is_empty();
    matters.then(|| {
        format!(
            "close {} first: while an app records from it, VB-CABLE is gone only after a \
             restart of Windows",
            names.join(" and ")
        )
    })
}

/// The files a way out is set up from, if they came with HushMic: beside
/// the program (`drivers\…`), or in the source tree it was built in.
pub fn package(output: Output) -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    package_beside(program.parent()?, output)
}

fn package_beside(program: &Path, output: Output) -> Option<PathBuf> {
    let (folder, file) = match output {
        Output::VbCable => ("vbcable", "VBCABLE_Setup_x64.exe"),
        Output::UsbMic => ("usbip-win2", "SHA256SUMS"),
    };
    let there = |d: PathBuf| d.join(file).is_file().then_some(d);
    there(program.join("drivers").join(folder)).or_else(|| {
        source_trees(program).find_map(|t| there(t.join("packaging").join("windows").join(folder)))
    })
}

/// The source trees this program may have been built in: the folders above
/// it, and for a debug build the one it was compiled from.
pub fn source_trees(program: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    let above = program.ancestors().skip(1).map(Path::to_path_buf);
    #[cfg(debug_assertions)]
    let above = above.chain([PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))]);
    above
}

/// VB-CABLE's setup came with HushMic. Asked for every snapshot, so looked
/// up once: files do not come later.
pub fn cable_is_here() -> bool {
    static HERE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HERE.get_or_init(|| package(Output::VbCable).is_some())
}

/// What `hushmic driver …` ends with, for the app that started it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Done,
    /// Nobody asked for anything it knows.
    Usage,
    /// Done, and Windows wants a restart first.
    Restart,
    /// The user said no to Windows' question.
    Declined,
    /// The files are not the ones that came with HushMic.
    Wrong,
    Failed,
}

impl Ended {
    const ALL: [Ended; 6] = [
        Ended::Done,
        Ended::Usage,
        Ended::Restart,
        Ended::Declined,
        Ended::Wrong,
        Ended::Failed,
    ];

    pub fn code(self) -> i32 {
        match self {
            Ended::Done => 0,
            Ended::Usage => 1,
            Ended::Restart => 10,
            Ended::Declined => 20,
            Ended::Wrong => 21,
            Ended::Failed => 22,
        }
    }

    /// Any other code is a process that did not come to its end.
    pub fn of(code: i32) -> Ended {
        let same = |e: &&Ended| e.code() == code;
        Ended::ALL
            .iter()
            .find(same)
            .copied()
            .unwrap_or(Ended::Failed)
    }

    /// (That a restart is needed shows in how the way out stands then. What
    /// is left of the HushMic microphone's driver until the next start hinders
    /// nothing, not even a new setup.)
    pub fn result(self) -> Result<(), SetupFault> {
        match self {
            Ended::Done | Ended::Restart => Ok(()),
            Ended::Declined => Err(SetupFault::Declined),
            Ended::Wrong => Err(SetupFault::Wrong),
            Ended::Usage | Ended::Failed => Err(SetupFault::Failed),
        }
    }
}

impl From<Result<(), SetupFault>> for Ended {
    fn from(result: Result<(), SetupFault>) -> Ended {
        match result {
            Ok(()) => Ended::Done,
            Err(SetupFault::Declined) => Ended::Declined,
            Err(SetupFault::Wrong) => Ended::Wrong,
            Err(SetupFault::Failed) => Ended::Failed,
        }
    }
}

#[cfg(windows)]
pub use jobs::{is_ours, start, switch_on, vb_cable};

#[cfg(windows)]
mod jobs {
    use super::*;
    use hushmic_live::ends::{kind, Kind, State};
    use hushmic_live::win::{cable, devices, policy};

    /// Runs the job on a thread of its own; `done` is called there at its
    /// end, minutes later if the user lets Windows' question wait.
    pub fn start(
        job: Job,
        output: Output,
        done: impl FnOnce(Done) + Send + 'static,
    ) -> std::io::Result<()> {
        let run = move || {
            let result = run(job, output);
            match result {
                Ok(()) => eprintln!("[hushmic] {} {}: done", job.word(), output.as_str()),
                Err(why) => eprintln!("[hushmic] {} {}: {why:?}", job.word(), output.as_str()),
            }
            done(Done {
                job,
                output,
                result,
            });
        };
        let thread = std::thread::Builder::new().name("hushmic-setup".into());
        thread.spawn(run).map(drop)
    }

    /// HushMic installed it on this computer.
    pub fn is_ours(output: Output) -> bool {
        match output {
            // Noted in the state folder.
            Output::VbCable => cable::is_ours(&crate::dirs::state()),
            Output::UsbMic => hushmic_usbmic::driver::is_ours(),
        }
    }

    fn run(job: Job, output: Output) -> Result<(), SetupFault> {
        match output {
            Output::VbCable => vb_cable(job),
            Output::UsbMic => super::super::driver::with_rights(job, output).result(),
        }
    }

    /// Runs VB-CABLE's own setup, which asks for administrator rights itself.
    pub fn vb_cable(job: Job) -> Result<(), SetupFault> {
        let (package, state) = (package(Output::VbCable), crate::dirs::state());
        match job {
            Job::Install => cable::install(&package.ok_or(SetupFault::Wrong)?, &state),
            Job::Remove => cable::remove(package.as_deref(), &state),
        }
    }

    /// Switches VB-CABLE's two ends on, as Windows' sound settings do. Err:
    /// what else helps.
    pub fn switch_on() -> Result<(), String> {
        let help = || format!("VB-CABLE is still switched off in Windows ({SWITCH_ON})");
        let mut done = 0;
        for end in devices::facts().ends {
            // Its second playing end, for 16 channels, is not HushMic's: that
            // one is a line to Windows, not loudspeakers.
            const SPEAKERS: u32 = 1;
            let ours = end.records || end.form == Some(SPEAKERS);
            if end.state != State::Off || !ours || kind(&end) != Kind::Own(Output::VbCable) {
                continue;
            }
            policy::switch(&end.id, true).map_err(|e| format!("{}: {e}", help()))?;
            done += 1;
        }
        // Its device as a whole is switched off: that takes the user.
        if done == 0 {
            return Err(help());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(v: &str) -> String {
        v.into()
    }

    #[test]
    fn what_there_is_to_do() {
        use Installed::*;
        use Output::*;
        let yes = Yes {
            version: version("3.5.2.0"),
        };
        let old = Old {
            version: version("3.3.1.7"),
        };
        let off = Off {
            version: version("3.5.2.0"),
        };
        let install = |way, there: &Installed, packaged| {
            let ours = false;
            plan(Job::Install, way, there, Means { packaged, ours })
        };
        // From its maker's page, or from what came with HushMic.
        for there in [&No, &old, &Unknown] {
            let page = Ok(Plan::Page("https://vb-audio.com/Cable/"));
            assert_eq!(install(VbCable, there, false), page);
            assert_eq!(install(VbCable, there, true), Ok(Plan::Run));
        }
        let there = "VB-CABLE is installed, version 3.5.2.0";
        let nothing = Ok(Plan::Nothing(there.into()));
        assert_eq!(install(VbCable, &yes, true), nothing);
        assert_eq!(install(VbCable, &off, false), Ok(Plan::SwitchOn));
        let e = install(VbCable, &Restart, true).unwrap_err();
        assert_eq!(
            e,
            "VB-CABLE waits for a restart of Windows (restart Windows)"
        );

        assert_eq!(install(UsbMic, &No, true), Ok(Plan::Run));
        let e = install(UsbMic, &No, false).unwrap_err();
        assert!(e.contains("install HushMic again"), "{e}");
        // Another program's is left alone.
        for there in [&old, &off] {
            assert!(install(UsbMic, there, true).is_err());
        }

        let remove = |way, there: &Installed, ours| {
            let packaged = false;
            plan(Job::Remove, way, there, Means { packaged, ours })
        };
        assert_eq!(remove(VbCable, &yes, true), Ok(Plan::Run));
        for there in [&Restart, &No] {
            assert_eq!(remove(UsbMic, there, true), Ok(Plan::Run));
        }
        let none = "the HushMic microphone's driver is not installed";
        assert_eq!(remove(UsbMic, &No, false), Ok(Plan::Nothing(none.into())));
        // The user had it before HushMic, or it came with another program.
        for there in [&yes, &old, &off, &Restart] {
            let e = remove(VbCable, there, false).unwrap_err();
            assert!(e.starts_with("HushMic did not install VB-CABLE"), "{e}");
        }
    }

    #[test]
    fn a_program_that_records_from_the_cable_is_closed_first() {
        let app = |name: Option<&str>| AppRef {
            id: "x".into(),
            name: name.map(str::to_string),
        };
        let close = |job, way, using: &[AppRef]| close_first(job, way, using);
        let two = [app(Some("Zoom")), app(Some("OBS Studio"))];
        let said = close(Job::Remove, Output::VbCable, &two).unwrap();
        assert!(
            said.starts_with("close Zoom and OBS Studio first"),
            "{said}"
        );
        let said = close(Job::Remove, Output::VbCable, &[app(None)]).unwrap();
        assert!(said.starts_with("close the app that records first"));
        for (job, way, using) in [
            (Job::Remove, Output::VbCable, &[][..]),
            (Job::Remove, Output::UsbMic, &two),
            (Job::Install, Output::VbCable, &two),
        ] {
            assert_eq!(close(job, way, using), None);
        }
    }

    #[test]
    fn the_shipped_files_are_found_and_only_whole_ones() {
        let root = std::env::temp_dir().join(format!("hm-package-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let program = root.join("app");
        let cable = program.join("drivers").join("vbcable");
        std::fs::create_dir_all(&cable).unwrap();
        assert_eq!(package_beside(&program, Output::VbCable), None, "empty");
        std::fs::write(cable.join("VBCABLE_Setup_x64.exe"), b"").unwrap();
        assert_eq!(package_beside(&program, Output::VbCable), Some(cable));

        // From a build tree.
        let program = root.join("tree").join("target").join("release");
        let usb = root.join("tree/packaging/windows/usbip-win2");
        std::fs::create_dir_all(&usb).unwrap();
        std::fs::create_dir_all(&program).unwrap();
        std::fs::write(usb.join("SHA256SUMS"), b"").unwrap();
        assert_eq!(
            package_beside(&program, Output::UsbMic),
            Some(
                root.join("tree")
                    .join("packaging")
                    .join("windows")
                    .join("usbip-win2")
            )
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_exit_code_carries_how_it_ended() {
        for e in Ended::ALL {
            assert_eq!(Ended::of(e.code()), e);
        }
        assert_eq!(Ended::of(0).result(), Ok(()));
        assert_eq!(Ended::Restart.result(), Ok(()));
        assert_eq!(Ended::of(20).result(), Err(SetupFault::Declined));
        // Ended by somebody, or crashed.
        for code in [-1073741819, 3, 1223] {
            assert_eq!(Ended::of(code).result(), Err(SetupFault::Failed));
        }
    }
}
