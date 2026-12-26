// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The mock states Windows adds: the way the cleaned voice takes to other
//! programs and its setup, what Windows refuses, keys set in the window.
//! They are values like the other states, so they draw on every system.

use super::*;
use hushmic_live::proto::{Installed, Job, SetupFault, Shared};

/// A microphone as Windows has it: its id, and its name in every program's
/// list.
type Mic = (&'static str, &'static str);
const RODE_WIN: Mic = (
    "{0.0.1.00000000}.{6d1f0a5e-2f5c-4c0e-9f0b-3a4d1c7be201}",
    "Microphone (RODE NT-USB)",
);
const BUILTIN_WIN: Mic = (
    "{0.0.1.00000000}.{a3c7e9d2-51b8-4f7a-8f6e-0c2b9d54e702}",
    "Microphone Array (Realtek(R) Audio)",
);
const HEADSET_WIN: Mic = (
    "{0.0.1.00000000}.{e90b4c16-7d3a-4a85-b1c9-5f82a6d03c03}",
    "Headset Microphone (USB Headset)",
);

/// What programs list for each way out.
pub const CABLE_MIC: &str = "CABLE Output (VB-Audio Virtual Cable)";
pub const USB_MIC: &str = "Microphone (HushMic)";
const CABLE_VERSION: &str = "3.5.2.0";
const USB_VERSION: &str = "0.9.8.1";
/// The engine's meter. No mock reads it; its being there says that the
/// sound process runs, not that it has a microphone.
const METER: &str = "mock-meter";

/// The states Windows adds (`--mock win-…`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Windows {
    /// Everything works, through the HushMic microphone.
    InCall,
    NoApp,
    /// Everything works, through VB-CABLE.
    CableInCall,

    // about VB-CABLE, which was chosen in place of the HushMic microphone
    CableMissing,
    /// As CableMissing, and VB-CABLE's setup came with HushMic.
    CableBundled,
    CableMissingOff,
    CableOld,
    /// VB-CABLE's driver is there, its devices are switched off in Windows.
    CableSwitchedOff,
    /// It is there, and Windows can't start it.
    CableStuck,
    CableRestart,
    CableTaken,
    CableTakenNoName,
    /// It works, and another program plays into it.
    CableShared,
    CableSetup,
    CableDeclined,
    CableWrong,
    CableFailed,
    /// `hushmic output remove`: Windows asks, or takes it away.
    CableRemoval,
    CableOutputFailed,

    // about the HushMic microphone
    UsbMissing,
    UsbMissingOff,
    UsbSetup,
    UsbDeclined,
    UsbWrong,
    UsbFailed,
    UsbRemoval,
    UsbRestart,
    /// Another program brought the driver, older or newer than HushMic can
    /// use.
    UsbOld,
    UsbNew,
    UsbSwitchedOff,
    /// The driver works; the microphone it plugged in is switched off.
    UsbMicOff,
    UsbStuck,
    UsbOutputFailed,

    MicDenied,
    MicTaken,
    MicTakenNoName,
    /// No microphone is plugged in at all.
    MicGone,
    MicFailed,
    SoundGone,
    Processor,
    EngineFailed,
    /// Two things at once, as at a first start: the way out isn't installed
    /// either.
    MicDeniedNoUsb,
    MicDeniedNoCable,
    ProcessorNoUsb,
    ProcessorNoCable,
    EngineFailedNoUsb,
    EngineFailedNoCable,

    KeysNone,
    KeysTaken,
    AutostartBlocked,

    FirstRun1,
    FirstRun2,
    FirstRun3,
    FirstRun3Connected,
    /// First run on a fresh PC: neither way out is installed.
    FirstRunFresh1,
    FirstRunFresh2,
    FirstRunFresh3,
    FirstRunSetup,
    FirstRunDeclined,
    FirstRunDenied1,
    /// As FirstRunFresh, and Windows keeps the microphone.
    FirstRunDenied2,
    /// As FirstRunFresh, on a processor that can't run HushMic.
    FirstRunProcessor1,
    FirstRunProcessor2,
    FirstRunProcessor3,
}

impl Windows {
    pub const ALL: [Windows; 64] = [
        Windows::InCall,
        Windows::NoApp,
        Windows::CableInCall,
        Windows::CableMissing,
        Windows::CableBundled,
        Windows::CableMissingOff,
        Windows::CableOld,
        Windows::CableSwitchedOff,
        Windows::CableStuck,
        Windows::CableRestart,
        Windows::CableTaken,
        Windows::CableTakenNoName,
        Windows::CableShared,
        Windows::CableSetup,
        Windows::CableDeclined,
        Windows::CableWrong,
        Windows::CableFailed,
        Windows::CableRemoval,
        Windows::CableOutputFailed,
        Windows::UsbMissing,
        Windows::UsbMissingOff,
        Windows::UsbSetup,
        Windows::UsbDeclined,
        Windows::UsbWrong,
        Windows::UsbFailed,
        Windows::UsbRemoval,
        Windows::UsbRestart,
        Windows::UsbOld,
        Windows::UsbNew,
        Windows::UsbSwitchedOff,
        Windows::UsbMicOff,
        Windows::UsbStuck,
        Windows::UsbOutputFailed,
        Windows::MicDenied,
        Windows::MicTaken,
        Windows::MicTakenNoName,
        Windows::MicGone,
        Windows::MicFailed,
        Windows::SoundGone,
        Windows::Processor,
        Windows::EngineFailed,
        Windows::MicDeniedNoUsb,
        Windows::MicDeniedNoCable,
        Windows::ProcessorNoUsb,
        Windows::ProcessorNoCable,
        Windows::EngineFailedNoUsb,
        Windows::EngineFailedNoCable,
        Windows::KeysNone,
        Windows::KeysTaken,
        Windows::AutostartBlocked,
        Windows::FirstRun1,
        Windows::FirstRun2,
        Windows::FirstRun3,
        Windows::FirstRun3Connected,
        Windows::FirstRunFresh1,
        Windows::FirstRunFresh2,
        Windows::FirstRunFresh3,
        Windows::FirstRunSetup,
        Windows::FirstRunDeclined,
        Windows::FirstRunDenied1,
        Windows::FirstRunDenied2,
        Windows::FirstRunProcessor1,
        Windows::FirstRunProcessor2,
        Windows::FirstRunProcessor3,
    ];

    /// The `--mock` word.
    pub fn word(self) -> &'static str {
        match self {
            Windows::InCall => "win-in-call",
            Windows::NoApp => "win-no-app",
            Windows::CableInCall => "win-cable-in-call",
            Windows::CableMissing => "win-cable-missing",
            Windows::CableBundled => "win-cable-bundled",
            Windows::CableMissingOff => "win-cable-missing-off",
            Windows::CableOld => "win-cable-old",
            Windows::CableSwitchedOff => "win-cable-switched-off",
            Windows::CableStuck => "win-cable-stuck",
            Windows::CableRestart => "win-cable-restart",
            Windows::CableTaken => "win-cable-taken",
            Windows::CableTakenNoName => "win-cable-taken-no-name",
            Windows::CableShared => "win-cable-shared",
            Windows::CableSetup => "win-cable-setup",
            Windows::CableDeclined => "win-cable-declined",
            Windows::CableWrong => "win-cable-wrong",
            Windows::CableFailed => "win-cable-failed",
            Windows::CableRemoval => "win-cable-removal",
            Windows::CableOutputFailed => "win-cable-output-failed",
            Windows::UsbMissing => "win-usb-missing",
            Windows::UsbMissingOff => "win-usb-missing-off",
            Windows::UsbSetup => "win-usb-setup",
            Windows::UsbDeclined => "win-usb-declined",
            Windows::UsbWrong => "win-usb-wrong",
            Windows::UsbFailed => "win-usb-failed",
            Windows::UsbRemoval => "win-usb-removal",
            Windows::UsbRestart => "win-usb-restart",
            Windows::UsbOld => "win-usb-old",
            Windows::UsbNew => "win-usb-new",
            Windows::UsbSwitchedOff => "win-usb-switched-off",
            Windows::UsbMicOff => "win-usb-mic-off",
            Windows::UsbStuck => "win-usb-stuck",
            Windows::UsbOutputFailed => "win-usb-output-failed",
            Windows::MicDenied => "win-mic-denied",
            Windows::MicTaken => "win-mic-taken",
            Windows::MicTakenNoName => "win-mic-taken-no-name",
            Windows::MicGone => "win-mic-gone",
            Windows::MicFailed => "win-mic-failed",
            Windows::SoundGone => "win-sound-gone",
            Windows::Processor => "win-processor",
            Windows::EngineFailed => "win-engine-failed",
            Windows::MicDeniedNoUsb => "win-mic-denied-no-usb",
            Windows::MicDeniedNoCable => "win-mic-denied-no-cable",
            Windows::ProcessorNoUsb => "win-processor-no-usb",
            Windows::ProcessorNoCable => "win-processor-no-cable",
            Windows::EngineFailedNoUsb => "win-engine-failed-no-usb",
            Windows::EngineFailedNoCable => "win-engine-failed-no-cable",
            Windows::KeysNone => "win-keys-none",
            Windows::KeysTaken => "win-keys-taken",
            Windows::AutostartBlocked => "win-autostart-blocked",
            Windows::FirstRun1 => "win-first-run-1",
            Windows::FirstRun2 => "win-first-run-2",
            Windows::FirstRun3 => "win-first-run-3",
            Windows::FirstRun3Connected => "win-first-run-3-connected",
            Windows::FirstRunFresh1 => "win-first-run-1-fresh",
            Windows::FirstRunFresh2 => "win-first-run-2-fresh",
            Windows::FirstRunFresh3 => "win-first-run-3-fresh",
            Windows::FirstRunSetup => "win-first-run-3-setup",
            Windows::FirstRunDeclined => "win-first-run-3-declined",
            Windows::FirstRunDenied1 => "win-first-run-1-denied",
            Windows::FirstRunDenied2 => "win-first-run-2-denied",
            Windows::FirstRunProcessor1 => "win-first-run-1-processor",
            Windows::FirstRunProcessor2 => "win-first-run-2-processor",
            Windows::FirstRunProcessor3 => "win-first-run-3-processor",
        }
    }
}

/// `s` as the daemon on Windows would tell it: Windows' ids and names, the
/// HushMic microphone installed and chosen, and keys HushMic keeps itself.
pub fn on_windows(mut s: AppState) -> AppState {
    s.daemon.platform = Platform::Windows;
    let win = |name: &str| match name {
        RODE => Some(RODE_WIN),
        BUILTIN => Some(BUILTIN_WIN),
        HEADSET => Some(HEADSET_WIN),
        _ => None,
    };
    let id = |name: &mut Option<String>| {
        if let Some((id, _)) = name.as_deref().and_then(win) {
            *name = Some(id.into());
        }
    };
    id(&mut s.mic.selected);
    id(&mut s.mic.active);
    id(&mut s.mic.system_default);
    id(&mut s.sound.owner);
    for d in &mut s.mic.devices {
        if let Some((id, name)) = win(&d.name) {
            (d.name, d.description) = (id.into(), name.into());
        }
    }
    for p in &mut s.sound.profiles {
        if let Some((id, name)) = win(&p.device) {
            (p.device, p.description) = (id.into(), name.into());
        }
    }
    // the default microphone stays what the user made it
    s.apps.can_set_default = false;
    s.apps.set_default = false;
    s.apps.default_released = None;
    // HushMic Speakers is Linux' alone
    #[cfg(feature = "speakers")]
    {
        s.speakers = Default::default();
    }
    if s.shortcuts.backend != ShortcutsBackend::Portal
        || s.shortcuts.keys == ShortcutsState::unreported()
    {
        s.shortcuts.keys = keys([None; 4]);
    }
    s.shortcuts.available = true;
    s.shortcuts.backend = ShortcutsBackend::App;
    s.shortcuts.set_up = true;
    s.tray = TrayHost::Registered;
    s.pipewire.live_capture = Some(true);
    s.engine.error = None;
    if !s.pipewire.reachable {
        s.engine.deaf = Some(Fault::AudioService);
    } else if s.engine.phase == Phase::Down {
        s.engine.deaf = Some(engine_fault());
    }
    s.outputs = Outputs {
        cable: Installed::No,
        usb: Installed::Yes {
            version: USB_VERSION.into(),
        },
        ..Outputs::default()
    };
    settle_way_out(&mut s);
    s
}

fn engine_fault() -> Fault {
    Fault::Engine {
        detail: "the sound process ended (exit code 3221225477)".into(),
    }
}

/// A fault that keeps HushMic from hearing the user.
fn deafened_by(s: &mut AppState, fault: Fault) {
    s.engine.tier = None;
    s.engine.deaf = Some(fault);
    settle_way_out(s);
}

/// VB-CABLE is the way out that was chosen; the HushMic microphone isn't
/// installed.
fn choose_cable(s: &mut AppState, cable: Installed) {
    s.outputs.chosen = Output::VbCable;
    s.outputs.cable = cable;
    s.outputs.usb = Installed::No;
}

/// The driver in use is being taken away.
fn removed(s: &mut AppState) {
    s.outputs.setup = Setup::Running {
        job: Job::Remove,
        output: s.outputs.chosen,
    };
    s.engine.phase = Phase::Reconnecting;
}

/// The voice has nowhere to go, though the way out is there. The microphone
/// and the engine run.
fn lost(s: &mut AppState, fault: Fault) {
    s.engine.phase = Phase::Down;
    s.engine.fault = Some(fault);
    s.apps.using.clear();
}

pub(super) fn state(w: Windows) -> AppState {
    let mut s = on_windows(match w {
        Windows::CableMissingOff | Windows::UsbMissingOff => super::state(Scenario::Off),
        Windows::SoundGone => super::state(Scenario::PipewireUnreachable),
        Windows::EngineFailed | Windows::EngineFailedNoUsb | Windows::EngineFailedNoCable => {
            super::state(Scenario::NeedsAttention)
        }
        Windows::FirstRun1
        | Windows::FirstRunFresh1
        | Windows::FirstRunDenied1
        | Windows::FirstRunProcessor1 => first_run(1),
        Windows::FirstRun2
        | Windows::FirstRunFresh2
        | Windows::FirstRunDenied2
        | Windows::FirstRunProcessor2 => first_run(2),
        Windows::FirstRun3
        | Windows::FirstRunFresh3
        | Windows::FirstRunSetup
        | Windows::FirstRunDeclined
        | Windows::FirstRunProcessor3 => first_run(3),
        Windows::FirstRun3Connected => super::state(Scenario::FirstRun3Connected),
        Windows::NoApp => super::state(Scenario::OnNoApp),
        _ => base(),
    });
    let cable = || Installed::Yes {
        version: CABLE_VERSION.into(),
    };
    let install = |output| Setup::Running {
        job: Job::Install,
        output,
    };
    let ended = |output, why| Setup::Failed {
        job: Job::Install,
        output,
        why,
    };
    match w {
        // the HushMic microphone is there ([`on_windows`])
        Windows::InCall
        | Windows::NoApp
        | Windows::SoundGone
        | Windows::EngineFailed
        | Windows::FirstRun1
        | Windows::FirstRun2
        | Windows::FirstRun3
        | Windows::FirstRun3Connected => {}

        Windows::CableInCall => choose_cable(&mut s, cable()),
        Windows::CableMissing
        | Windows::CableMissingOff
        | Windows::MicDeniedNoCable
        | Windows::ProcessorNoCable
        | Windows::EngineFailedNoCable => choose_cable(&mut s, Installed::No),
        Windows::CableBundled => {
            choose_cable(&mut s, Installed::No);
            s.outputs.cable_bundled = true;
        }
        Windows::CableOld => choose_cable(
            &mut s,
            Installed::Old {
                version: "3.3.1.7".into(),
            },
        ),
        Windows::CableSwitchedOff => choose_cable(
            &mut s,
            Installed::Off {
                version: CABLE_VERSION.into(),
            },
        ),
        Windows::CableStuck => choose_cable(
            &mut s,
            Installed::Broken {
                version: CABLE_VERSION.into(),
                problem: 10,
            },
        ),
        Windows::CableRestart => choose_cable(&mut s, Installed::Restart),
        Windows::CableShared => {
            choose_cable(&mut s, cable());
            let by = Some("Soundpad".into());
            s.outputs.shared = Some(Shared::With { by });
        }
        Windows::CableSetup => {
            choose_cable(&mut s, Installed::No);
            s.outputs.cable_bundled = true;
            s.outputs.setup = install(Output::VbCable);
        }
        Windows::CableDeclined | Windows::CableWrong | Windows::CableFailed => {
            choose_cable(&mut s, Installed::No);
            s.outputs.cable_bundled = true;
            let why = match w {
                Windows::CableDeclined => SetupFault::Declined,
                Windows::CableWrong => SetupFault::Wrong,
                _ => SetupFault::Failed,
            };
            s.outputs.setup = ended(Output::VbCable, why);
        }
        Windows::CableRemoval => {
            choose_cable(&mut s, cable());
            removed(&mut s);
        }

        Windows::UsbMissing
        | Windows::UsbMissingOff
        | Windows::MicDeniedNoUsb
        | Windows::ProcessorNoUsb
        | Windows::EngineFailedNoUsb
        | Windows::FirstRunFresh1
        | Windows::FirstRunFresh2
        | Windows::FirstRunFresh3
        | Windows::FirstRunDenied2
        | Windows::FirstRunProcessor1
        | Windows::FirstRunProcessor2
        | Windows::FirstRunProcessor3 => s.outputs.usb = Installed::No,
        Windows::UsbSetup | Windows::FirstRunSetup => {
            s.outputs.usb = Installed::No;
            s.outputs.setup = install(Output::UsbMic);
        }
        Windows::UsbDeclined
        | Windows::UsbWrong
        | Windows::UsbFailed
        | Windows::FirstRunDeclined => {
            s.outputs.usb = Installed::No;
            let why = match w {
                Windows::UsbWrong => SetupFault::Wrong,
                Windows::UsbFailed => SetupFault::Failed,
                _ => SetupFault::Declined,
            };
            s.outputs.setup = ended(Output::UsbMic, why);
        }
        Windows::UsbRemoval => removed(&mut s),
        Windows::UsbRestart => s.outputs.usb = Installed::Restart,
        Windows::UsbOld => {
            s.outputs.usb = Installed::Old {
                version: "0.9.7.7".into(),
            };
        }
        Windows::UsbNew => {
            s.outputs.usb = Installed::New {
                version: "0.9.9.0".into(),
            };
        }
        Windows::UsbSwitchedOff => {
            s.outputs.usb = Installed::Off {
                version: USB_VERSION.into(),
            };
        }
        Windows::UsbStuck => {
            s.outputs.usb = Installed::Broken {
                version: USB_VERSION.into(),
                problem: 39,
            };
        }

        Windows::KeysNone => s.shortcuts.keys = keys([None; 4]),
        Windows::KeysTaken => {
            s.shortcuts.keys = keys([Some("Ctrl+Alt+M"), None, Some("ScrollLock"), None]);
            s.shortcuts.keys[1].keys = Keys::Taken("Ctrl+Alt+B".into());
        }
        Windows::AutostartBlocked => s.prefs.autostart_blocked = true,

        // the rest is set below: these stand beside a way out that is there
        Windows::CableTaken | Windows::CableTakenNoName | Windows::CableOutputFailed => {
            choose_cable(&mut s, cable());
        }
        Windows::UsbMicOff
        | Windows::UsbOutputFailed
        | Windows::MicDenied
        | Windows::MicTaken
        | Windows::MicTakenNoName
        | Windows::MicGone
        | Windows::MicFailed
        | Windows::Processor
        | Windows::FirstRunDenied1 => {}
    }
    settle_way_out(&mut s);
    match w {
        Windows::CableTaken => lost(
            &mut s,
            Fault::CableBusy {
                by: Some("Voicemeeter".into()),
            },
        ),
        Windows::CableTakenNoName => lost(&mut s, Fault::CableBusy { by: None }),
        // the sound process ended before that
        Windows::CableRemoval | Windows::UsbRemoval => s.engine.meter = None,
        Windows::UsbMicOff => {
            lost(&mut s, Fault::UsbOff);
            s.outputs.microphone = None;
        }
        Windows::CableOutputFailed => lost(
            &mut s,
            Fault::OutputFailed {
                detail: "the format of CABLE Input is refused (0x88890008)".into(),
            },
        ),
        Windows::UsbOutputFailed => lost(
            &mut s,
            Fault::OutputFailed {
                detail: "its driver does not answer".into(),
            },
        ),
        Windows::MicDenied
        | Windows::MicDeniedNoUsb
        | Windows::MicDeniedNoCable
        | Windows::FirstRunDenied1
        | Windows::FirstRunDenied2 => deafened_by(&mut s, Fault::MicDenied),
        Windows::MicTaken => deafened_by(
            &mut s,
            Fault::MicBusy {
                by: Some("Audacity".into()),
            },
        ),
        Windows::MicTakenNoName => deafened_by(&mut s, Fault::MicBusy { by: None }),
        Windows::MicGone => {
            deafened_by(&mut s, Fault::MicGone);
            s.mic.selected = None;
            s.mic.active = None;
            s.mic.system_default = None;
            s.mic.devices.clear();
            s.sound = SoundState::default();
        }
        Windows::MicFailed => deafened_by(
            &mut s,
            Fault::MicFailed {
                detail: "0x8889000a".into(),
            },
        ),
        Windows::Processor
        | Windows::ProcessorNoUsb
        | Windows::ProcessorNoCable
        | Windows::FirstRunProcessor1
        | Windows::FirstRunProcessor2
        | Windows::FirstRunProcessor3 => deafened_by(&mut s, Fault::Processor),
        _ => {}
    }
    s
}

/// What the daemon makes of the ways out after something about them
/// changed: the microphone to pick, and the one fault it says first.
pub(super) fn settle_way_out(s: &mut AppState) {
    let usb = s.outputs.chosen == Output::UsbMic;
    let there = if usb {
        &s.outputs.usb
    } else {
        &s.outputs.cable
    };
    let fault = match there {
        Installed::Yes { .. } => None,
        Installed::Restart if usb => Some(Fault::UsbRestart),
        Installed::Old { version } if !usb => Some(Fault::CableOld {
            found: version.clone(),
        }),
        _ if usb => Some(Fault::UsbMissing),
        _ => Some(Fault::CableMissing),
    };
    // Off unplugs the HushMic microphone; the cable stays where it is
    let off = s.mode == Mode::Off;
    s.outputs.microphone = match (&fault, usb) {
        (Some(_), _) => None,
        (None, true) => (!off).then(|| USB_MIC.into()),
        (None, false) => Some(CABLE_MIC.into()),
    };
    // no cable helps without an engine, and nobody hears a microphone
    // without a way out
    let deaf = s.engine.deaf.clone();
    let ended = deaf.clone().filter(|f| {
        matches!(
            f,
            Fault::AudioService | Fault::Processor | Fault::Engine { .. }
        )
    });
    s.engine.meter = (!off && ended.is_none()).then(|| METER.into());
    s.engine.fault = ended.or(fault).or(deaf);
    if off {
        return;
    }
    if s.engine.fault.is_some() {
        s.engine.phase = Phase::Down;
        s.apps.using.clear();
    } else if s.engine.phase == Phase::Down {
        s.engine.phase = Phase::Ready;
    }
}

/// VB-CABLE is there and switched off: that takes no setup. Whether it was.
pub(super) fn switch_on(s: &mut AppState) -> bool {
    let Installed::Off { version } = &s.outputs.cable else {
        return false;
    };
    s.outputs.cable = Installed::Yes {
        version: version.clone(),
    };
    settle_way_out(s);
    true
}

/// The job that ran is through: its device is there, or gone.
pub(super) fn finish_setup(s: &mut AppState) {
    let Setup::Running { job, output } = s.outputs.setup else {
        return;
    };
    s.outputs.setup = Setup::None;
    let (there, version) = match output {
        Output::VbCable => (&mut s.outputs.cable, CABLE_VERSION),
        Output::UsbMic => (&mut s.outputs.usb, USB_VERSION),
    };
    *there = match job {
        Job::Install => Installed::Yes {
            version: version.into(),
        },
        Job::Remove => Installed::No,
    };
    settle_way_out(s);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_states_say_what_the_daemon_would() {
        for w in Windows::ALL {
            let s = state(w);
            assert_eq!(s.daemon.platform, Platform::Windows, "{w:?}");
            assert_eq!(s.shortcuts.backend, ShortcutsBackend::App, "{w:?}");
            assert!(!s.apps.can_set_default, "{w:?}");
            // no PipeWire name is left
            let json = serde_json::to_string(&s).unwrap();
            assert!(!json.contains("alsa_"), "{w:?}: {json}");
            // running means: no fault, and a microphone to pick
            if s.engine.phase == Phase::Ready {
                assert_eq!((&s.engine.fault, &s.engine.deaf), (&None, &None), "{w:?}");
                assert!(s.outputs.microphone.is_some(), "{w:?}");
            } else if s.engine.phase == Phase::Down {
                assert!(s.engine.fault.is_some(), "{w:?}");
            }
        }
        // two faults: the way out is told first, unless nothing would help
        for (w, missing) in [
            (Windows::MicDeniedNoUsb, Fault::UsbMissing),
            (Windows::MicDeniedNoCable, Fault::CableMissing),
        ] {
            let s = state(w);
            assert_eq!(s.engine.fault, Some(missing), "{w:?}");
            assert_eq!(s.engine.deaf, Some(Fault::MicDenied), "{w:?}");
            assert!(s.engine.meter.is_some(), "{w:?}: the sound process runs");
        }
        for w in [Windows::ProcessorNoUsb, Windows::ProcessorNoCable] {
            let s = state(w);
            assert_eq!(s.engine.fault, Some(Fault::Processor), "{w:?}");
            assert_eq!(s.outputs.microphone, None, "{w:?}");
        }
    }

    /// The HushMic microphone is what HushMic uses, unless a state is about
    /// VB-CABLE. Nobody has both.
    #[test]
    fn one_way_out_is_chosen_and_the_other_is_not_installed() {
        for w in Windows::ALL {
            let o = state(w).outputs;
            let (way, other) = match w.word().contains("cable") {
                false => (Output::UsbMic, &o.cable),
                true => (Output::VbCable, &o.usb),
            };
            assert_eq!((o.chosen, other), (way, &Installed::No), "{w:?}");
        }
        for (w, mic) in [
            (Windows::InCall, Some(USB_MIC)),
            (Windows::CableInCall, Some(CABLE_MIC)),
            (Windows::UsbMissing, None),
            (Windows::CableMissing, None),
            (Windows::FirstRun3, Some(USB_MIC)),
            (Windows::FirstRunFresh3, None),
        ] {
            let o = state(w).outputs;
            assert_eq!(o.microphone.as_deref(), mic, "{w:?}");
            let there = [&o.usb, &o.cable].map(|i| *i != Installed::No);
            assert_eq!(there.contains(&true), mic.is_some(), "{w:?}");
        }
    }

    /// The setup a click starts ends with the device there, and HushMic goes
    /// on by itself.
    #[test]
    fn a_setup_ends_with_a_microphone_to_pick() {
        for (w, output, mic) in [
            (Windows::CableBundled, Output::VbCable, CABLE_MIC),
            (Windows::UsbMissing, Output::UsbMic, USB_MIC),
        ] {
            let mut s = state(w);
            assert_eq!(s.engine.phase, Phase::Down);
            assert!(apply(&mut s, &Action::SetupOutput(output)), "{w:?}");
            let job = Job::Install;
            assert_eq!(s.outputs.setup, Setup::Running { job, output });
            settle(&mut s);
            assert_eq!(s.outputs.setup, Setup::None);
            assert_eq!(s.outputs.microphone.as_deref(), Some(mic));
            assert_eq!(s.engine.phase, Phase::Ready);
            assert_eq!(s.engine.fault, None);
        }
        // a removal ends without one
        for w in [Windows::CableRemoval, Windows::UsbRemoval] {
            let mut s = state(w);
            assert_eq!(s.engine.phase, Phase::Reconnecting);
            settle(&mut s);
            assert_eq!(s.outputs.microphone, None);
            assert_eq!(s.engine.phase, Phase::Down);
        }
        // and then the microphone's turn comes
        for w in [Windows::MicDeniedNoUsb, Windows::MicDeniedNoCable] {
            let mut s = state(w);
            s.outputs.cable_bundled = true;
            let way = s.outputs.chosen;
            apply(&mut s, &Action::SetupOutput(way));
            settle(&mut s);
            assert_eq!(s.engine.fault, Some(Fault::MicDenied), "{w:?}");
            assert_eq!(s.engine.phase, Phase::Down, "{w:?}");
        }
        // one that is only switched off is there at once
        let mut s = state(Windows::CableSwitchedOff);
        assert!(!apply(&mut s, &Action::SetupOutput(Output::VbCable)));
        assert_eq!(s.outputs.microphone.as_deref(), Some(CABLE_MIC));
        assert_eq!(s.engine.phase, Phase::Ready);
        // without VB-CABLE's setup its page opens in the browser
        let mut s = state(Windows::CableMissing);
        assert!(!apply(&mut s, &Action::SetupOutput(Output::VbCable)));
        assert_eq!(s.outputs.setup, Setup::None);
    }

    #[test]
    fn choosing_the_other_way_out_moves_the_microphone_to_pick() {
        for (w, way, mic, other, missing) in [
            (
                Windows::InCall,
                Output::UsbMic,
                USB_MIC,
                Output::VbCable,
                Fault::CableMissing,
            ),
            (
                Windows::CableInCall,
                Output::VbCable,
                CABLE_MIC,
                Output::UsbMic,
                Fault::UsbMissing,
            ),
        ] {
            let mut s = state(w);
            apply(&mut s, &Action::SetOutput(other));
            assert_eq!(s.outputs.microphone, None, "{w:?}");
            assert_eq!(s.engine.fault, Some(missing), "{w:?}");
            assert_eq!(s.engine.phase, Phase::Down, "{w:?}");
            apply(&mut s, &Action::SetOutput(way));
            assert_eq!(s.outputs.microphone.as_deref(), Some(mic), "{w:?}");
            assert_eq!(s.engine.phase, Phase::Ready, "{w:?}");
        }
        // off, the HushMic microphone is unplugged
        let mut s = state(Windows::InCall);
        apply(&mut s, &Action::SetMode(Mode::Off));
        assert_eq!(s.outputs.microphone, None);
        let mut s = state(Windows::CableInCall);
        apply(&mut s, &Action::SetMode(Mode::Off));
        assert_eq!(s.outputs.microphone.as_deref(), Some(CABLE_MIC));
    }
}
