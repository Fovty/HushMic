// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! `hushmic output`: the ways out of HushMic and into other programs, how
//! each stands and what it needs.

use super::faults::{helps, name, stands, words};
use hushmic_live::proto::{Fault, Installed, Job, Output, Outputs, Setup, SetupFault, Shared};

const ALL: [Output; 2] = [Output::UsbMic, Output::VbCable];

/// What a way out is, for people who choose one.
fn is(way: Output) -> &'static str {
    match way {
        Output::UsbMic => "the HushMic microphone",
        Output::VbCable => "a virtual cable by VB-Audio, in case that one does not work",
    }
}

fn installed(o: &Outputs, way: Output) -> &Installed {
    match way {
        Output::VbCable => &o.cable,
        Output::UsbMic => &o.usb,
    }
}

/// The answer to `output` and `output --json`. `fault`: what is wrong now.
pub fn render(o: &Outputs, fault: Option<&Fault>, json: bool) -> String {
    if json {
        return serde_json::json!(o).to_string();
    }
    let mut text = String::new();
    for way in ALL {
        let mark = if way == o.chosen { "* " } else { "  " };
        text += &format!("{mark}{:9} {}\n", way.as_str(), is(way));
        let there = installed(o, way);
        text += &format!("            {} {}\n", name(way), stands(way, there));
        if let Some(way_on) = under_way(o, way) {
            text += &format!("            {way_on}\n");
        } else if let Some(help) = helps(way, there) {
            text += &format!("            what helps: {help}\n");
        } else if let Some(f) = fault.filter(|f| way == o.chosen && f.is_of_the_way_out()) {
            text += &format!("            it does not work: {}\n", words(f, there));
        }
        if let Some(mic) = o.microphone.as_ref().filter(|_| way == o.chosen) {
            text += &format!("            in your apps, choose: {mic}\n");
        }
        if let Some(why) = o.shared.as_ref().filter(|_| way == Output::VbCable) {
            text += &format!(
                "            {}: a screen shared with sound carries your voice too\n",
                not_alone(why)
            );
        }
    }
    text + "(* = in use; another one: hushmic config set output WAY)\n"
}

/// Why HushMic does not have VB-CABLE for itself.
fn not_alone(why: &Shared) -> String {
    match why {
        Shared::Asked => "left open to other apps (cable_shared)".into(),
        Shared::With { by: Some(app) } => format!("{app} plays into it too"),
        Shared::With { by: None } => "another app plays into it too".into(),
        Shared::Refused => "Windows does not let HushMic have it for itself".into(),
    }
}

/// How its setup or its removal goes, if there was one to speak of.
fn under_way(o: &Outputs, way: Output) -> Option<String> {
    match o.setup {
        Setup::Running { job, output } if output == way => {
            let what = match job {
                Job::Install => "its setup runs",
                Job::Remove => "it is being removed",
            };
            Some(format!("{what}; Windows may ask for your permission"))
        }
        Setup::Failed { job, output, why } if output == way => Some(failed(job, way, why)),
        _ => None,
    }
}

/// Why a setup or a removal did not work, and what helps.
pub fn failed(job: Job, way: Output, why: SetupFault) -> String {
    match (why, way) {
        (SetupFault::Declined, _) => {
            "Windows asked for permission and got a no; try again and choose Yes".into()
        }
        (SetupFault::Wrong, Output::VbCable) => {
            let help = match job {
                Job::Install => format!("get it from {}", super::setup::CABLE_PAGE),
                Job::Remove => super::setup::BY_WINDOWS.into(),
            };
            format!("its setup is not the one VB-Audio signed and was not run; {help}")
        }
        (SetupFault::Wrong, Output::UsbMic) => {
            "the driver files are not the ones that came with HushMic and were not used; install \
             HushMic again"
                .into()
        }
        (SetupFault::Failed, _) => {
            let what = match job {
                Job::Install => "the setup",
                Job::Remove => "the removal",
            };
            format!(
                "{what} did not work; restart Windows and try again (hushmic --doctor shows its \
                 log)"
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(v: &str) -> String {
        v.into()
    }

    #[test]
    fn each_way_says_how_it_stands_and_what_it_needs() {
        let o = Outputs {
            chosen: Output::VbCable,
            cable: Installed::Yes {
                version: version("3.5.2.0"),
            },
            usb: Installed::No,
            microphone: Some("CABLE Output (VB-Audio Virtual Cable)".into()),
            shared: None,
            cable_bundled: false,
            setup: Setup::None,
        };
        assert_eq!(
            render(&o, None, false),
            "  usb-mic   the HushMic microphone\n\
             \x20           the HushMic microphone's driver is not installed\n\
             \x20           what helps: hushmic output setup usb-mic\n\
             * vb-cable  a virtual cable by VB-Audio, in case that one does not work\n\
             \x20           VB-CABLE is installed, version 3.5.2.0\n\
             \x20           in your apps, choose: CABLE Output (VB-Audio Virtual Cable)\n\
             (* = in use; another one: hushmic config set output WAY)\n"
        );
        // The words `watch` has for it.
        let json: serde_json::Value = serde_json::from_str(&render(&o, None, true)).unwrap();
        assert_eq!(json, serde_json::to_value(&o).unwrap());
        assert_eq!(json["chosen"], "vb-cable");
        assert_eq!(json["usb"]["state"], "no");
    }

    /// Its driver is there, and yet no program hears anything.
    #[test]
    fn the_way_in_use_says_what_is_wrong_with_it() {
        let version = || version("1.0");
        let o = Outputs {
            chosen: Output::UsbMic,
            cable: Installed::Yes { version: version() },
            usb: Installed::Yes { version: version() },
            ..Outputs::default()
        };
        let wrong = |fault| {
            let text = render(&o, Some(&fault), false);
            let (usb, cable) = text.split_once("  vb-cable").unwrap();
            assert!(usb.starts_with("* usb-mic"), "{text}");
            assert!(!cable.contains("it does not work"), "{text}");
            usb.contains("it does not work: the HushMic microphone is switched off in Windows")
        };
        assert!(wrong(Fault::UsbOff));
        // `status` has that one.
        assert!(!wrong(Fault::MicGone));
    }

    #[test]
    fn a_cable_that_is_not_hushmics_alone_says_what_that_means() {
        let mut o = Outputs::default();
        let mut line = |why| {
            o.shared = Some(why);
            let text = render(&o, None, false);
            let lines = text.lines().filter(|l| l.contains("shared with sound"));
            lines.map(|l| l.trim().to_string()).collect::<Vec<_>>()
        };
        let by = Some("Soundpad".into());
        assert_eq!(
            line(Shared::With { by }),
            ["Soundpad plays into it too: a screen shared with sound carries your voice too"]
        );
        for why in [Shared::Asked, Shared::With { by: None }, Shared::Refused] {
            assert_eq!(line(why).len(), 1);
        }
    }

    #[test]
    fn a_setup_is_told_of_at_its_own_way() {
        let mut o = Outputs {
            chosen: Output::UsbMic,
            cable: Installed::No,
            usb: Installed::No,
            setup: Setup::Running {
                job: Job::Install,
                output: Output::UsbMic,
            },
            ..Outputs::default()
        };
        let text = render(&o, None, false);
        let (usb, cable) = text.split_once("  vb-cable").unwrap();
        assert!(cable.contains("what helps: hushmic output setup vb-cable"));
        assert!(usb.contains("its setup runs") && !usb.contains("what helps"));
        o.setup = Setup::Running {
            job: Job::Remove,
            output: Output::UsbMic,
        };
        let text = render(&o, None, false);
        assert!(text.contains("it is being removed") && !text.contains("its setup"));

        o.setup = Setup::Failed {
            job: Job::Install,
            output: Output::VbCable,
            why: SetupFault::Wrong,
        };
        let text = render(&o, None, false);
        let (usb, cable) = text.split_once("  vb-cable").unwrap();
        assert!(cable.contains("https://vb-audio.com/Cable/"));
        assert!(usb.contains("what helps: hushmic output setup usb-mic"));
        for why in [SetupFault::Declined, SetupFault::Wrong, SetupFault::Failed] {
            for way in ALL {
                for job in [Job::Install, Job::Remove] {
                    assert!(!failed(job, way, why).ends_with('.'));
                }
            }
        }
        // Nobody needs its maker's page to take it away.
        let removal = failed(Job::Remove, Output::VbCable, SetupFault::Wrong);
        assert!(removal.contains("Windows can remove it"), "{removal}");
    }
}
