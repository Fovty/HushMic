// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What the app and the sound process tell each other: one JSON value per
//! line, [`Order`] in, [`Event`] out. And what the window shows of it, which
//! is why these types exist on Linux too.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// How the cleaned voice reaches other programs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Output {
    /// The HushMic microphone: a USB microphone that HushMic itself plays
    /// (through the usbip-win2 driver).
    #[default]
    UsbMic,
    /// VB-CABLE: HushMic plays into "CABLE Input", programs record "CABLE
    /// Output".
    VbCable,
}

impl Output {
    pub const VALUES: [&'static str; 2] = ["usb-mic", "vb-cable"];

    pub fn as_str(self) -> &'static str {
        match self {
            Output::UsbMic => "usb-mic",
            Output::VbCable => "vb-cable",
        }
    }

    pub fn parse(s: &str) -> Option<Output> {
        match s {
            "usb-mic" => Some(Output::UsbMic),
            "vb-cable" => Some(Output::VbCable),
            _ => None,
        }
    }
}

/// What programs that record HushMic hear.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// The cleaned voice.
    Suppress,
    /// The microphone as it is, as late as the cleaned voice.
    Bypass,
    /// Nothing. (The default: a sound process that was told nothing yet
    /// must not let anything out.)
    #[default]
    Mute,
}

/// Everything the sound process needs to know. The app always sends all of
/// it; the process compares and changes only what is different, in place:
/// programs that record HushMic keep their microphone, silent meanwhile.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The microphone to clean: a [`Device::id`]. The app follows the
    /// system's default and picks a stand-in for one that is gone; the
    /// process opens exactly this one. None: there is no microphone now.
    pub mic: Option<String>,
    /// Take it without the effects its maker put into Windows, where it can
    /// do that.
    pub raw: bool,
    pub output: Output,
    /// Always leave the cable open to other programs' sound. Otherwise the
    /// process takes it for itself where Windows lets it: less delay, and a
    /// shared screen's sound does not carry the voice a second time.
    pub cable_shared: bool,
    pub mode: Mode,
    /// Our own window looks at the level or records a mic check: run, though
    /// no program records HushMic (and though there may be no way out yet).
    pub listen: bool,
    /// How much noise may be taken away, dB.
    pub attn_db: f32,
    /// The noise gate's threshold (dBFS, RMS); none while it is off.
    pub gate_db: Option<f32>,
    /// "Stay on my voice".
    pub voice_hold: bool,
    /// The model (`….onnx`; its weights lie next to it), and the light one
    /// for a computer that does not keep up.
    pub model: PathBuf,
    pub light: Option<PathBuf>,
    /// What the meter's shared memory is named after (`hushmic_shm`).
    pub meter: Option<PathBuf>,
}

/// From the app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum Order {
    /// Be like this from now on.
    Set(Settings),
    /// Something may have changed that nobody tells about (a setup ran, the
    /// user came back from Windows' settings): try again now what is waiting
    /// for its next try.
    Retry,
    /// Say [`Event::Pong`] with this number once everything before it is
    /// done, or is given up. A process that no longer answers is ended: it
    /// may be the one that was told to be silent.
    Ping { n: u64 },
    /// Close everything and end. (The end of the input means the same.)
    Quit,
}

/// To the app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "kebab-case")]
pub enum Event {
    /// Programs can record HushMic now. After a [`Event::Fault`] that took
    /// the microphone away it is said again.
    Ready {
        /// Its name, as other programs list it.
        microphone: String,
    },
    /// The programs that record HushMic, without our own.
    Using { by: Vec<User> },
    /// The programs that record the real microphone themselves, without our
    /// own.
    Direct { by: Vec<User> },
    /// The microphone is open (its id), or closed because nobody listens.
    Mic { open: Option<String> },
    /// VB-CABLE is open to other programs' sound too, for this reason;
    /// none: HushMic has it for itself, or it is closed.
    Shared { why: Option<Shared> },
    /// What is wrong; none: it is well again. The process keeps trying by
    /// itself where a try can help.
    Fault { fault: Option<Fault> },
    /// For `hushmic --doctor`: at the start, after a change, and every ten
    /// seconds while sound flows.
    Stats(Stats),
    /// The answer to [`Order::Ping`].
    Pong { n: u64 },
}

/// A program that records a microphone.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct User {
    pub pid: u32,
    /// What tells it from others: its program file's name in lower case
    /// without `.exe` (`discord`), or a service's own (`frameserver`): they
    /// all run in the same file. Empty when Windows does not say.
    pub id: String,
    /// The name to show (`Discord`): the file's own description, or what
    /// Windows calls it. None when it has none.
    pub name: Option<String>,
}

/// Why HushMic does not have VB-CABLE for itself. Whoever shares a screen
/// with sound then sends the voice a second time, even while muted there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "why", rename_all = "kebab-case")]
pub enum Shared {
    /// The settings leave it to others.
    Asked,
    /// Another program plays into it.
    With {
        #[serde(default)]
        by: Option<String>,
    },
    /// Windows does not give it to HushMic alone.
    Refused,
}

/// What can keep HushMic from working on Windows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "kebab-case")]
pub enum Fault {
    /// The microphone is not there.
    MicGone,
    /// Windows' privacy settings keep desktop programs from the microphone.
    MicDenied,
    /// Another program has it for itself alone.
    MicBusy {
        #[serde(default)]
        by: Option<String>,
    },
    /// It cannot be opened for another reason.
    MicFailed { detail: String },
    /// Windows' sound service does not answer.
    AudioService,
    /// VB-CABLE is not installed, or switched off.
    CableMissing,
    /// VB-CABLE is older than 3.5.2.0: those versions have a known hole.
    CableOld { found: String },
    /// Another program has the cable for itself alone.
    CableBusy {
        #[serde(default)]
        by: Option<String>,
    },
    /// The driver behind the USB microphone is not installed.
    UsbMissing,
    /// It is, and Windows wants a restart first.
    UsbRestart,
    /// The USB microphone is plugged in, and switched off in Windows' sound
    /// settings.
    UsbOff,
    /// The cleaned voice has nowhere to go for another reason.
    OutputFailed { detail: String },
    /// The processor lacks what the engine needs (AVX2 and FMA).
    Processor,
    /// The engine did not start or has ended.
    Engine { detail: String },
}

impl Fault {
    /// About how the voice gets out, not about the microphone or the engine.
    pub fn is_of_the_way_out(&self) -> bool {
        matches!(
            self,
            Fault::CableMissing
                | Fault::CableOld { .. }
                | Fault::CableBusy { .. }
                | Fault::UsbMissing
                | Fault::UsbRestart
                | Fault::UsbOff
                | Fault::OutputFailed { .. }
        )
    }
}

/// One microphone in Windows' list.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Device {
    /// What the settings keep: Windows' stable id, else the endpoint's id.
    /// No spaces in it.
    pub id: String,
    /// The name Windows shows.
    pub name: String,
    /// Another program's virtual microphone: offered, never picked by
    /// itself. (HushMic's own ends are not in the list at all.)
    pub is_virtual: bool,
    /// The endpoint's own id where `id` is the stable one: settings from
    /// before Windows gave it a stable one hold this. See [`Device::is`].
    pub also: Option<String>,
    /// What Windows runs it with ("48000 Hz, 1 ch, 24 bit"). Empty when it
    /// does not say.
    pub format: String,
}

impl Device {
    /// Whether settings that hold `id` mean this one.
    pub fn is(&self, id: &str) -> bool {
        self.id == id || self.also.as_deref() == Some(id)
    }
}

/// The ways out, as they are on this computer. Empty on Linux.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Outputs {
    /// The one chosen in the settings.
    pub chosen: Output,
    pub cable: Installed,
    pub usb: Installed,
    /// HushMic's microphone, as other programs list it. None while there is
    /// none to pick.
    pub microphone: Option<String>,
    /// VB-CABLE is open to other programs' sound at the moment.
    pub shared: Option<Shared>,
    /// VB-CABLE's own setup came with HushMic: it can be started from here.
    /// Otherwise its maker's page is opened.
    pub cable_bundled: bool,
    /// A setup that runs, or how the last one ended.
    pub setup: Setup,
}

impl Outputs {
    /// HushMic's microphone as other programs list it: what the user picks
    /// there. While there is none, the name it will have.
    pub fn listed(&self) -> String {
        if let Some(name) = &self.microphone {
            return name.clone();
        }
        match self.chosen {
            Output::VbCable => "CABLE Output (VB-Audio Virtual Cable)".into(),
            // Windows puts its own word for "Microphone" around it, in the
            // user's language
            Output::UsbMic => "HushMic".into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum Installed {
    /// Nobody looked yet, or nobody can say: Windows' sound service does not
    /// answer and lists no devices.
    #[default]
    Unknown,
    No,
    /// Too old to be used.
    Old {
        version: String,
    },
    /// Newer than the versions HushMic knows how to speak to (the driver of
    /// the USB microphone).
    New {
        version: String,
    },
    /// There, but Windows wants a restart before it works.
    Restart,
    /// There, but switched off in Windows: one of the cable's ends in the
    /// sound settings, or the device in the device manager.
    Off {
        version: String,
    },
    /// There, but Windows cannot start it. The device manager shows this
    /// number and what it means.
    Broken {
        version: String,
        problem: u32,
    },
    Yes {
        version: String,
    },
}

/// What is done about a way out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Job {
    Install,
    /// Take away again what HushMic installed.
    Remove,
}

impl Job {
    pub fn word(self) -> &'static str {
        match self {
            Job::Install => "install",
            Job::Remove => "remove",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum Setup {
    #[default]
    None,
    /// The job is under way.
    Running { job: Job, output: Output },
    /// The last one did not work.
    Failed {
        job: Job,
        output: Output,
        why: SetupFault,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SetupFault {
    /// The user said no to Windows' question.
    Declined,
    /// The files are not the ones their maker signed.
    Wrong,
    /// The setup ended without the device being there.
    Failed,
}

/// Numbers for `hushmic --doctor`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stats {
    /// The microphone's own format and period, as Windows runs it.
    pub mic_format: String,
    /// How the voice leaves: "exclusive, 5 ms", "shared, 30 ms", "usb".
    pub way_out: String,
    /// What waits between the engine and the output, ms.
    pub queued_ms: f32,
    /// How far the two clocks are apart, parts per million.
    pub drift_ppm: f32,
    /// Since sound flows: gaps the output heard, and pieces the microphone
    /// lost.
    pub gaps: u64,
    pub lost: u64,
    /// The sound threads run with Windows' multimedia priority.
    pub priority: bool,
}

/// One line for the other side.
pub fn line<T: Serialize>(v: &T) -> String {
    let mut s = serde_json::to_string(v).expect("plain data");
    s.push('\n');
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_over_the_line_comes_back() {
        let set = Order::Set(Settings {
            mic: Some("{0.0.1.00000000}.{8ae4}".into()),
            attn_db: 24.0,
            gate_db: Some(-60.0),
            output: Output::UsbMic,
            mode: Mode::Suppress,
            ..Default::default()
        });
        for o in [set, Order::Retry, Order::Ping { n: 3 }, Order::Quit] {
            let l = line(&o);
            assert_eq!(l.matches('\n').count(), 1, "{l}");
            assert_eq!(serde_json::from_str::<Order>(&l).unwrap(), o);
        }
        for e in [
            Event::Ready {
                microphone: "CABLE Output (VB-Audio Virtual Cable)".into(),
            },
            Event::Using {
                by: vec![User {
                    pid: 7,
                    id: "discord".into(),
                    name: Some("Discord".into()),
                }],
            },
            Event::Mic { open: None },
            Event::Shared { why: None },
            Event::Shared {
                why: Some(Shared::Asked),
            },
            Event::Shared {
                why: Some(Shared::With {
                    by: Some("Soundpad".into()),
                }),
            },
            Event::Fault { fault: None },
            Event::Fault {
                fault: Some(Fault::CableOld {
                    found: "3.3.1.7".into(),
                }),
            },
            Event::Stats(Stats::default()),
            Event::Pong { n: 3 },
        ] {
            assert_eq!(serde_json::from_str::<Event>(&line(&e)).unwrap(), e);
        }
    }

    /// A microphone chosen before Windows had stable ids is found again.
    #[test]
    fn a_device_is_known_by_both_its_ids() {
        let d = Device {
            id: "stable".into(),
            also: Some("{0.0.1.00000000}.{8ae4}".into()),
            ..Default::default()
        };
        assert!(d.is("stable") && d.is("{0.0.1.00000000}.{8ae4}"));
        assert!(!d.is("") && !d.is("STABLE") && !Device::default().is("stable"));
    }

    /// A process that hears nothing, or half a sentence, stays silent.
    #[test]
    fn settings_nobody_gave_are_mute() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.mode, Mode::Mute);
        assert_eq!(s.mic, None);
    }
}
