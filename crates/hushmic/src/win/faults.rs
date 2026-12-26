// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What keeps HushMic from working on Windows: which of the things that are
//! wrong is the one to say, how long it may pass by itself, and its words
//! for the command line, the log and the notifications. (The window has its
//! own.)

use super::child::Heard;
use super::live::Sound;
use crate::appstate::{AppRef, AppState, Mode};
use hushmic_live::proto::{Fault, Installed, Output};
use std::time::Duration;

/// How the way out stands on this computer.
pub fn installed(way: Output, sound: &Sound) -> &Installed {
    match way {
        Output::VbCable => &sound.cable,
        Output::UsbMic => &sound.usb,
    }
}

/// What is wrong now. `sound` is the last look at the devices (none yet:
/// None), `heard` what the running sound process said.
///
/// Several things can be wrong at once; the one said first is the one
/// without which nothing else helps: a computer that cannot run HushMic
/// needs no cable, and without a way out nobody hears the microphone.
pub fn now(way: Output, sound: Option<&Sound>, heard: &Heard) -> Option<Fault> {
    of_everything(sound, heard)
        .or_else(|| sound.and_then(|s| missing(way, installed(way, s))))
        .or_else(|| {
            // What it said of the other way out is old.
            let said = heard.fault.as_ref().filter(|f| belongs(f, way));
            said.filter(|f| f.is_of_the_way_out()).cloned()
        })
        .or_else(|| of_the_mic(sound, heard))
}

/// What keeps HushMic from hearing the user, however the way out stands.
pub fn deaf(sound: Option<&Sound>, heard: &Heard) -> Option<Fault> {
    of_everything(sound, heard).or_else(|| of_the_mic(sound, heard))
}

fn of_everything(sound: Option<&Sound>, heard: &Heard) -> Option<Fault> {
    if sound.is_some_and(|s| !s.service) {
        return Some(Fault::AudioService);
    }
    let said = heard.fault.as_ref();
    said.filter(|f| {
        matches!(
            f,
            Fault::AudioService | Fault::Processor | Fault::Engine { .. }
        )
    })
    .cloned()
}

fn of_the_mic(sound: Option<&Sound>, heard: &Heard) -> Option<Fault> {
    if sound.is_some_and(|s| !s.allowed) {
        return Some(Fault::MicDenied);
    }
    if sound.is_some_and(|s| s.microphones.is_empty()) {
        return Some(Fault::MicGone);
    }
    let said = heard.fault.as_ref();
    said.filter(|f| !f.is_of_the_way_out()).cloned()
}

/// The way out is not there, or cannot be used as it is.
fn missing(way: Output, there: &Installed) -> Option<Fault> {
    match (way, there) {
        (_, Installed::Unknown | Installed::Yes { .. }) => None,
        (Output::VbCable, Installed::Old { version }) => Some(Fault::CableOld {
            found: version.clone(),
        }),
        (Output::VbCable, _) => Some(Fault::CableMissing),
        (Output::UsbMic, Installed::Restart) => Some(Fault::UsbRestart),
        (Output::UsbMic, _) => Some(Fault::UsbMissing),
    }
}

fn belongs(f: &Fault, way: Output) -> bool {
    match f {
        Fault::CableMissing | Fault::CableOld { .. } | Fault::CableBusy { .. } => {
            way == Output::VbCable
        }
        Fault::UsbMissing | Fault::UsbRestart | Fault::UsbOff => way == Output::UsbMic,
        _ => true,
    }
}

/// How long it may last before it counts: what passes by itself is
/// "reconnecting" for that long (another program lets go, a plug wiggles,
/// the sound service comes back within some seconds).
pub fn patience(f: &Fault) -> Duration {
    Duration::from_secs(match f {
        Fault::AudioService => 10,
        Fault::MicFailed { .. } | Fault::OutputFailed { .. } => 5,
        Fault::MicGone | Fault::MicBusy { .. } | Fault::CableBusy { .. } => 4,
        Fault::MicDenied
        | Fault::CableMissing
        | Fault::CableOld { .. }
        | Fault::UsbMissing
        | Fault::UsbRestart
        | Fault::UsbOff
        | Fault::Processor
        | Fault::Engine { .. } => 0,
    })
}

// --- in plain English: the command line, `--doctor`, the log -------------

/// What it is called.
pub fn name(way: Output) -> &'static str {
    match way {
        Output::VbCable => "VB-CABLE",
        Output::UsbMic => "the HushMic microphone's driver",
    }
}

/// How a way out stands, after its name: "VB-CABLE", "is not installed".
pub fn stands(way: Output, there: &Installed) -> String {
    match there {
        Installed::Unknown => "cannot be looked at now".into(),
        Installed::No => "is not installed".into(),
        Installed::Old { version } => match way {
            Output::VbCable => format!("{version} is too old: it has a known security hole"),
            Output::UsbMic => format!("(usbip-win2 {version}) is too old"),
        },
        Installed::New { version } => match way {
            Output::VbCable => format!("{version} is newer than HushMic knows"),
            Output::UsbMic => format!("(usbip-win2 {version}) is newer than HushMic knows"),
        },
        // To be there, or to be gone: Windows does not tell which.
        Installed::Restart => "waits for a restart of Windows".into(),
        Installed::Off { .. } => "is switched off in Windows".into(),
        Installed::Broken { problem, .. } => {
            format!("does not start (code {problem} in the Device Manager)")
        }
        Installed::Yes { version } => format!("is installed, version {version}"),
    }
}

/// What helps where a way out cannot be used.
pub fn helps(way: Output, there: &Installed) -> Option<String> {
    let setup = format!("hushmic output setup {}", way.as_str());
    Some(match (way, there) {
        (_, Installed::Unknown | Installed::Yes { .. }) => return None,
        (_, Installed::No) | (Output::VbCable, Installed::Old { .. } | Installed::Off { .. }) => {
            setup
        }
        // Another program brought it, and HushMic does not replace it.
        (_, Installed::Old { .. }) => "a newer version of the program that brought it".into(),
        (_, Installed::New { .. }) => "a newer version of HushMic".into(),
        (_, Installed::Restart) => "restart Windows".into(),
        (Output::UsbMic, Installed::Off { .. }) => {
            "enable \"USBip 3.X Emulated Host Controller\" in the Device Manager".into()
        }
        (_, Installed::Broken { .. }) => format!("restart Windows, or {setup}"),
    })
}

/// A fault in one sentence, with what helps. `there`: how the chosen way out
/// stands.
pub fn words(f: &Fault, there: &Installed) -> String {
    let who = |by: &Option<String>| by.clone().unwrap_or_else(|| "another app".into());
    let way_out = |way: Output, otherwise: Installed| {
        // The sound process can know it before the look at the devices does.
        let there = match there {
            Installed::Unknown | Installed::Yes { .. } => &otherwise,
            _ => there,
        };
        let help = helps(way, there).map_or(String::new(), |h| format!(" ({h})"));
        format!("{} {}{help}", name(way), stands(way, there))
    };
    match f {
        Fault::MicGone => "the microphone is not connected".into(),
        Fault::MicDenied => "Windows does not let desktop apps use the microphone (Settings > \
                             Privacy & security > Microphone)"
            .into(),
        Fault::MicBusy { by } => format!("{} has taken the microphone for itself", who(by)),
        Fault::MicFailed { detail } => format!("the microphone does not open: {detail}"),
        Fault::AudioService => "Windows' sound service does not answer".into(),
        Fault::CableMissing => way_out(Output::VbCable, Installed::No),
        Fault::CableOld { found } => {
            let version = found.clone();
            way_out(Output::VbCable, Installed::Old { version })
        }
        Fault::CableBusy { by } => format!("{} has taken VB-CABLE for itself", who(by)),
        Fault::UsbMissing => way_out(Output::UsbMic, Installed::No),
        Fault::UsbRestart => way_out(Output::UsbMic, Installed::Restart),
        Fault::UsbOff => "the HushMic microphone is switched off in Windows (Settings > System > \
                          Sound > All sound devices > Microphone (HushMic): Allow)"
            .into(),
        Fault::OutputFailed { detail } => format!("the cleaned voice does not get out: {detail}"),
        Fault::Processor => "this processor lacks what the noise model needs (AVX2 and FMA)".into(),
        Fault::Engine { detail } => {
            format!("the HushMic engine does not run: {detail} (installing HushMic again may help)")
        }
    }
}

// --- in the user's language: the notifications -----------------------------

/// What the programs that used HushMic hear after Off or Quit, from the last
/// snapshot. None: no program used it, or it was off already.
pub fn after_off(s: &AppState, quit: bool) -> Option<String> {
    use crate::tr;
    let count = s.apps.using.len();
    if s.mode == Mode::Off || count == 0 {
        return None;
    }
    let apps = crate::notify::name_apps(s.apps.using.iter());
    Some(match (s.outputs.chosen, quit) {
        // Its microphone stays, and delivers silence.
        (Output::VbCable, false) => tr!("notify-off-body-win", count = count, apps = apps),
        (Output::VbCable, true) => tr!("notify-quit-body-win", count = count, apps = apps),
        // It is unplugged.
        (Output::UsbMic, _) => tr!("notify-unplugged-body-win", count = count, apps = apps),
    })
}

/// Title and text when the way out was changed while programs used HushMic:
/// they go on with the microphone they had, which delivers silence from now
/// on or is unplugged. `s` is the last snapshot before that, `now` the
/// microphone to choose. None: no program used it.
pub fn after_change(s: &AppState, now: &str) -> Option<(String, String)> {
    let used = &s.apps.using;
    let told = s.mode != Mode::Off && !used.is_empty();
    told.then(|| choose(used, s.outputs.chosen, now))
}

/// Title and text for programs that used the way out `had` and now have to
/// be told to use the microphone `now`.
pub fn choose(programs: &[AppRef], had: Output, now: &str) -> (String, String) {
    use crate::tr;
    let count = programs.len();
    let apps = crate::notify::name_apps(programs);
    let body = match had {
        Output::VbCable => tr!("notify-moved-body-win", count = count, apps = apps),
        Output::UsbMic => tr!("notify-moved-usb-body-win", count = count, apps = apps),
    };
    (tr!("notify-moved-title-win", device = now), body)
}

/// Title and text of a fault's notification. What to do in detail is in the
/// window.
pub fn note(f: &Fault, there: &Installed) -> (String, String) {
    use crate::tr;
    let who = |by: &Option<String>| by.clone().unwrap_or_else(|| tr!("notify-some-app-win"));
    let unheard = |body: String| (tr!("notify-unheard-title-win"), body);
    match f {
        Fault::MicGone => (
            tr!("notify-mic-none-title-win"),
            tr!("notify-mic-none-body-win"),
        ),
        Fault::MicDenied => (
            tr!("notify-mic-denied-title-win"),
            tr!("notify-mic-denied-body-win"),
        ),
        Fault::MicBusy { by } => (
            tr!("notify-mic-taken-title-win", app = who(by)),
            tr!("notify-mic-taken-body-win"),
        ),
        Fault::MicFailed { .. } => (
            tr!("notify-mic-failed-title-win"),
            tr!("notify-mic-failed-body-win"),
        ),
        Fault::AudioService => (
            tr!("notify-sound-gone-title-win"),
            tr!("notify-sound-gone-body-win"),
        ),
        Fault::CableOld { found } => {
            unheard(tr!("notify-cable-old-body-win", version = found.as_str()))
        }
        Fault::CableMissing => unheard(match there {
            Installed::Restart => tr!("notify-restart-body-win"),
            Installed::Off { .. } => tr!("notify-cable-off-body-win"),
            Installed::Broken { .. } => tr!("notify-cable-stuck-body-win"),
            _ => tr!("notify-cable-missing-body-win"),
        }),
        Fault::CableBusy { by } => unheard(tr!("notify-cable-taken-body-win", app = who(by))),
        Fault::UsbRestart => unheard(tr!("notify-restart-body-win")),
        Fault::UsbOff => unheard(tr!("notify-usb-mic-off-body-win")),
        Fault::UsbMissing => unheard(match there {
            Installed::Unknown | Installed::No | Installed::Yes { .. } => {
                tr!("notify-usb-missing-body-win")
            }
            _ => tr!("notify-usb-unfit-body-win"),
        }),
        Fault::OutputFailed { .. } => unheard(tr!("notify-output-failed-body-win")),
        Fault::Processor => (
            tr!("notify-processor-title-win"),
            tr!("notify-processor-body-win"),
        ),
        Fault::Engine { .. } => (
            tr!("notify-engine-failed-title-win"),
            tr!("notify-engine-failed-body-win"),
        ),
    }
}

/// Title and text when the sound process did not even start: a file is
/// missing, or something keeps Windows from running it. (Which, is in the
/// log and the diagnostics.)
pub fn not_started() -> (String, String) {
    let fault = Fault::Engine {
        detail: String::new(),
    };
    note(&fault, &Installed::Unknown)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hushmic_live::proto::Device;

    fn yes() -> Installed {
        Installed::Yes {
            version: "3.5.2.0".into(),
        }
    }

    /// A computer where all is well.
    fn well() -> Sound {
        Sound {
            service: true,
            allowed: true,
            microphones: vec![Device::default()],
            cable: yes(),
            usb: yes(),
            ..Sound::default()
        }
    }

    fn said(f: Fault) -> Heard {
        Heard {
            fault: Some(f),
            ..Heard::default()
        }
    }

    #[test]
    fn nothing_is_wrong_before_anybody_looked() {
        assert_eq!(now(Output::VbCable, None, &Heard::default()), None);
        assert_eq!(now(Output::VbCable, Some(&well()), &Heard::default()), None);
        let unknown = Sound {
            cable: Installed::Unknown,
            usb: Installed::Unknown,
            ..well()
        };
        assert_eq!(now(Output::UsbMic, Some(&unknown), &Heard::default()), None);
    }

    #[test]
    fn the_first_thing_to_mend_is_said_first() {
        let mut s = Sound {
            cable: Installed::No,
            allowed: false,
            microphones: vec![],
            ..well()
        };
        let quiet = Heard::default();
        let of = |s: &Sound, h: &Heard| now(Output::VbCable, Some(s), h);
        assert_eq!(of(&s, &said(Fault::Processor)), Some(Fault::Processor));
        assert_eq!(of(&s, &quiet), Some(Fault::CableMissing));
        s.cable = Installed::Old {
            version: "3.3.1.7".into(),
        };
        let old = Fault::CableOld {
            found: "3.3.1.7".into(),
        };
        assert_eq!(of(&s, &quiet), Some(old));
        s.cable = yes();
        assert_eq!(of(&s, &quiet), Some(Fault::MicDenied));
        s.allowed = true;
        assert_eq!(of(&s, &quiet), Some(Fault::MicGone));
        s.microphones = well().microphones;
        assert_eq!(of(&s, &quiet), None);
        let busy = Fault::MicBusy { by: None };
        assert_eq!(of(&s, &said(busy.clone())), Some(busy.clone()));
        // Whether the user can be heard has nothing to do with the way out.
        let hears = |s: &Sound, h: &Heard| deaf(Some(s), h);
        assert_eq!(hears(&s, &said(busy.clone())), Some(busy));
        s.cable = Installed::No;
        assert_eq!(hears(&s, &quiet), None);
        assert_eq!(hears(&s, &said(Fault::CableMissing)), None);
        s.allowed = false;
        assert_eq!(hears(&s, &quiet), Some(Fault::MicDenied));
        assert_eq!(hears(&s, &said(Fault::Processor)), Some(Fault::Processor));
        // Nothing of all this is known while the service is gone.
        s = Sound::default();
        assert_eq!(of(&s, &quiet), Some(Fault::AudioService));
        assert_eq!(hears(&s, &quiet), Some(Fault::AudioService));
    }

    /// The ways out that are there and cannot be used.
    fn unfit() -> Vec<Installed> {
        let version = || "1.2.3.4".to_string();
        vec![
            Installed::No,
            Installed::Old { version: version() },
            Installed::New { version: version() },
            Installed::Restart,
            Installed::Off { version: version() },
            Installed::Broken {
                version: version(),
                problem: 10,
            },
        ]
    }

    #[test]
    fn a_way_out_that_cannot_be_used_is_a_fault() {
        for there in unfit() {
            let s = Sound {
                cable: there.clone(),
                usb: there.clone(),
                ..well()
            };
            for way in [Output::VbCable, Output::UsbMic] {
                let f = now(way, Some(&s), &Heard::default()).expect("a fault");
                assert!(f.is_of_the_way_out() && belongs(&f, way), "{f:?}");
            }
        }
    }

    /// The command does it all where it can.
    #[test]
    fn what_helps_is_the_command_where_it_does_the_job() {
        let setup = Some("hushmic output setup vb-cable".to_string());
        for there in unfit() {
            let help = helps(Output::VbCable, &there);
            match there {
                Installed::No | Installed::Old { .. } | Installed::Off { .. } => {
                    assert_eq!(help, setup, "{there:?}")
                }
                _ => assert!(help.is_some() && help != setup, "{there:?}"),
            }
        }
    }

    #[test]
    fn a_word_about_the_other_way_out_is_old() {
        let s = well();
        let cable = said(Fault::CableBusy { by: None });
        assert_eq!(now(Output::UsbMic, Some(&s), &cable), None);
        assert!(now(Output::VbCable, Some(&s), &cable).is_some());
        for f in [Fault::UsbRestart, Fault::UsbOff] {
            let usb = said(f);
            assert_eq!(now(Output::VbCable, Some(&s), &usb), None);
            assert_eq!(now(Output::UsbMic, Some(&s), &usb), usb.fault);
        }
    }

    fn all() -> Vec<Fault> {
        let detail = || "IAudioClient::Initialize: 0x88890008".to_string();
        vec![
            Fault::MicGone,
            Fault::MicDenied,
            Fault::MicBusy { by: None },
            Fault::MicFailed { detail: detail() },
            Fault::AudioService,
            Fault::CableMissing,
            Fault::CableOld {
                found: "3.3.1.7".into(),
            },
            Fault::CableBusy { by: None },
            Fault::UsbMissing,
            Fault::UsbRestart,
            Fault::UsbOff,
            Fault::OutputFailed { detail: detail() },
            Fault::Processor,
            Fault::Engine { detail: detail() },
        ]
    }

    #[test]
    fn every_fault_has_its_words() {
        crate::i18n::pin_english();
        for f in all() {
            for there in unfit().into_iter().chain([yes(), Installed::Unknown]) {
                let (title, body) = note(&f, &there);
                assert!(
                    !title.ends_with('.') && body.ends_with('.'),
                    "{title}|{body}"
                );
                for text in [&title, &body, &words(&f, &there)] {
                    let bad = ["notify-", "{", "\u{2068}", "  "];
                    assert!(!bad.iter().any(|b| text.contains(b)), "{f:?}: {text}");
                }
            }
        }
        let zoom = Fault::MicBusy {
            by: Some("Zoom".into()),
        };
        assert_eq!(
            note(&zoom, &yes()).0,
            "Zoom has taken your microphone for itself"
        );
        assert_eq!(
            words(&Fault::CableMissing, &Installed::No),
            "VB-CABLE is not installed (hushmic output setup vb-cable)"
        );
        // The process says it first, the look at the devices not yet.
        assert_eq!(
            words(&Fault::CableMissing, &yes()),
            "VB-CABLE is not installed (hushmic output setup vb-cable)"
        );
        let old = Fault::CableOld {
            found: "3.3.1.7".into(),
        };
        assert_eq!(
            words(&old, &yes()),
            "VB-CABLE 3.3.1.7 is too old: it has a known security hole (hushmic output setup \
             vb-cable)"
        );
    }
}
