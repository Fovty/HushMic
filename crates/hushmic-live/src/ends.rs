// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What a sound device counts as: a microphone, something else one can
//! record, another program's virtual microphone, or HushMic's own. Plain
//! thinking over what Windows says about it, and mostly over what its maker
//! wrote: names are translated, and people change them.

use crate::proto::{Device, Installed, Output};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;

/// One sound endpoint, as Windows lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct End {
    /// The id WASAPI opens (`{0.0.1.00000000}.{…}`).
    pub id: String,
    /// The id Windows keeps over updates. It has one since 24H2, and not for
    /// every device.
    pub stable: Option<String>,
    pub name: String,
    /// It records. Otherwise it plays.
    pub records: bool,
    pub state: State,
    /// Windows' `EndpointFormFactor`.
    pub form: Option<u32>,
    /// What Windows runs it with, as people read it.
    pub format: Option<String>,
    /// The sound device it belongs to, what that hangs on, and so on up to
    /// the computer itself. Empty when Windows does not say.
    pub line: Vec<Thing>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    Active,
    /// Switched off in Windows' sound settings.
    Off,
    /// Its device is unplugged, or switched off as a whole.
    #[default]
    Gone,
    /// Its device is there and nothing is in the jack.
    Unplugged,
}

/// A device in Windows' tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Thing {
    /// Where it sits: `USB\VID_…\…`, `ROOT\MEDIA\0000`.
    pub instance: String,
    pub hardware: Vec<String>,
    /// The name it says itself (a USB device's product name).
    pub says: Option<String>,
    /// Of its driver.
    pub version: Option<String>,
    /// What keeps it from working, as the device manager counts (0: it
    /// works).
    pub problem: u32,
    pub needs_restart: bool,
}

impl Thing {
    fn is(&self, hardware: &str) -> bool {
        self.hardware
            .iter()
            .any(|h| h.eq_ignore_ascii_case(hardware))
    }

    fn sits_on(&self, bus: &str) -> bool {
        let head = self.instance.as_bytes().get(..bus.len());
        head.is_some_and(|h| h.eq_ignore_ascii_case(bus.as_bytes()))
    }

    /// It was removed while a program used it. It works on until the next
    /// start of Windows, and has no name any more.
    fn is_left(&self) -> bool {
        self.instance.is_empty()
    }
}

impl End {
    /// Windows says which device it belongs to. It lists a new end some
    /// hundredths of a second before it knows that, and also one whose
    /// device has just been removed.
    pub fn is_placed(&self) -> bool {
        let first = self.line.first();
        // Remote Desktop's hang on the computer itself.
        self.form == Some(0) || first.is_some_and(|d| !d.sits_on("HTREE\\"))
    }

    fn is_left(&self) -> bool {
        self.line.first().is_some_and(Thing::is_left)
    }
}

// --- VB-CABLE -------------------------------------------------------------------

/// The hardware id of the plain VB-CABLE. A, B, C and D and the Hi-Fi Cable
/// have others.
pub const CABLE: &str = "VBAudioVACWDM";

/// The oldest driver HushMic uses: versions before it have a known hole
/// (CVE-2026-124019).
pub const OLDEST: [u16; 4] = [3, 5, 2, 0];

/// Its driver, by the name Windows keeps it under.
pub const CABLE_DRIVER: &str = "VBAudioVACMME";

/// The device manager's numbers for a device that is just being removed, for
/// one that is switched off, and for one without a driver.
const GOING: u32 = 21;
const SWITCHED_OFF: u32 = 22;
const NO_DRIVER: u32 = 28;

/// `EndpointFormFactor`'s Speakers. "CABLE Input" is one; "CABLE In 16ch",
/// the second playing end of the same device, is a line.
const SPEAKERS: u32 = 1;

/// The cable's two ends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cable {
    pub version: [u16; 4],
    /// The end HushMic plays into ("CABLE Input"), as WASAPI opens it.
    pub play: String,
    /// The end programs record ("CABLE Output").
    pub record: String,
    /// The name programs list for that end.
    pub microphone: String,
    /// What Windows runs the two with: playing, recording.
    pub formats: [String; 2],
}

/// How VB-CABLE stands: what to tell the user, and the cable itself when
/// both its ends are there (also when it is too old). `driver`: its driver
/// is loaded.
pub fn cable(ends: &[End], devices: &[Thing], driver: bool) -> (Installed, Option<Cable>) {
    let all = devices.iter().filter(|d| d.is(CABLE));
    // There is one, unless a setup went wrong. Of two it is the one that
    // needs the least to work: nothing, a click, a restart, a new setup. (A
    // setup that runs before a restart that is due leaves a cable that does
    // not start.)
    let best = all
        .map(|d| one_cable(d, ends))
        .max_by_key(|(there, _)| match there {
            Installed::Yes { .. } => 5,
            Installed::Off { .. } => 4,
            Installed::Restart => 3,
            Installed::Old { .. } => 2,
            Installed::Broken { .. } => 1,
            _ => 0,
        });
    match best {
        // A driver without a device: the cable was removed while a program
        // used it. One that is installed before the next start of Windows
        // does not work (problem 10).
        None if driver => (Installed::Restart, None),
        best => best.unwrap_or((Installed::No, None)),
    }
}

fn one_cable(device: &Thing, ends: &[End]) -> (Installed, Option<Cable>) {
    let Some(version) = device.version.clone() else {
        // Something of that name without a driver is no cable yet.
        return (Installed::No, None);
    };
    if device.needs_restart {
        return (Installed::Restart, None);
    }
    match device.problem {
        0 => {}
        GOING => return (Installed::Restart, None),
        NO_DRIVER => return (Installed::No, None),
        SWITCHED_OFF => return (Installed::Off { version }, None),
        problem => return (Installed::Broken { version, problem }, None),
    }
    let mine = |e: &&End| {
        e.line.first().is_some_and(|d| {
            d.instance.eq_ignore_ascii_case(&device.instance) && e.state != State::Gone
        })
    };
    let record = ends.iter().filter(mine).find(|e| e.records);
    let play = || ends.iter().filter(mine).filter(|e| !e.records);
    let play = play()
        .find(|e| e.form == Some(SPEAKERS))
        .or_else(|| play().find(|e| !e.name.contains("16")));
    let (Some(play), Some(record)) = (play, record) else {
        // The device runs and its ends are missing: a setup that has not
        // ended, or one that did not end well.
        return (Installed::Restart, None);
    };
    if play.state != State::Active || record.state != State::Active {
        return (Installed::Off { version }, None);
    }
    let number = parse(&version);
    let cable = Cable {
        version: number,
        play: play.id.clone(),
        record: record.id.clone(),
        microphone: record.name.clone(),
        formats: [play, record].map(|e| e.format.clone().unwrap_or_default()),
    };
    if number < OLDEST {
        return (Installed::Old { version }, Some(cable));
    }
    (Installed::Yes { version }, Some(cable))
}

/// `3.5.2.0` as numbers. What is missing or no number counts as 0.
pub fn parse(version: &str) -> [u16; 4] {
    let mut parts = version.trim().split('.');
    std::array::from_fn(|_| parts.next().and_then(|p| p.parse().ok()).unwrap_or(0))
}

// --- microphones ------------------------------------------------------------------

/// The name HushMic's USB microphone gives itself, and the driver it hangs
/// on. Another computer's device can hang there too.
const OURS: &str = "HushMic";
const USB_IP: &str = "ROOT\\USBIP_WIN2\\UDE";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Somebody speaks into it.
    Microphone,
    /// A line input, a digital one, a phone's sound over Bluetooth: there
    /// may be a voice in it.
    Other,
    /// Another program's.
    Virtual,
    /// The end of the cable or of the USB microphone that programs record.
    Own(Output),
}

impl Kind {
    /// The lowest come first in the list, and have an id that several
    /// devices share.
    pub fn rank(self) -> u8 {
        match self {
            Kind::Microphone => 0,
            Kind::Other => 1,
            Kind::Virtual => 2,
            Kind::Own(_) => 3,
        }
    }
}

pub fn kind(end: &End) -> Kind {
    let on = |hardware: &str| end.line.iter().any(|d| d.is(hardware));
    let usb_ip = on(USB_IP);
    if end.line.first().is_some_and(|d| d.is(CABLE)) {
        return Kind::Own(Output::VbCable);
    }
    if usb_ip && end.line.iter().any(|d| d.says.as_deref() == Some(OURS)) {
        return Kind::Own(Output::UsbMic);
    }
    // Remote Desktop's microphone has no hardware here and is a real one.
    if end.form == Some(0) {
        return Kind::Microphone;
    }
    // All hardware hangs on one of these in the end.
    let buses = ["PCI\\", "ACPI\\", "ACPI_HAL\\"];
    let real = usb_ip
        || end.line.is_empty()
        || end.line.iter().any(|d| buses.iter().any(|b| d.sits_on(b)));
    if !real {
        return Kind::Virtual;
    }
    match end.form {
        _ if is_a_phones(end) => Kind::Other,
        // Line, a digital input that is passed through, S/PDIF, HDMI.
        Some(2 | 7 | 8 | 9) => Kind::Other,
        _ => Kind::Microphone,
    }
}

/// Bluetooth services of a phone: "Handsfree Audio Gateway" is the other
/// side of its calls, "Audio Source" its music.
fn is_a_phones(end: &End) -> bool {
    let phone = ["{0000111f-", "{0000110a-"];
    end.line.iter().flat_map(|d| &d.hardware).any(|h| {
        let h = h.to_ascii_lowercase();
        phone.iter().any(|p| h.contains(p))
    })
}

// --- the user's ears ----------------------------------------------------------------

/// The output a page plays on, as a look finds it. `D` is what opens it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ear<D> {
    pub id: String,
    pub device: D,
    /// Windows does not say yet whose it is. It may be HushMic's.
    pub unknown: bool,
    /// Windows will know more soon and gives no word then: look again.
    pub for_now: bool,
}

impl<D> Ear<D> {
    /// Windows' `default` output: the user hears that one, as from every
    /// other program, and nobody in a call does. Not so with the end HushMic
    /// plays into, or with what is left of one: a page would play into the
    /// user's calls there. Then it is the one of the `others` Windows would
    /// use without it. `chosen` is its own count of them: the higher, the
    /// later somebody chose it. Without one, speakers and headphones come
    /// first.
    pub fn find<E>(
        (default, device): (End, D),
        others: impl FnOnce() -> Result<Vec<(End, D)>, E>,
        chosen: impl Fn(&End) -> u64,
    ) -> Result<Option<Ear<D>>, E> {
        let known = default.is_placed();
        if known && !default.is_left() && !matches!(kind(&default), Kind::Own(_)) {
            return Ok(Some(Ear {
                id: default.id,
                device,
                unknown: false,
                for_now: false,
            }));
        }
        let rank = |e: &End| match kind(e) {
            // Only where there is nothing else.
            _ if !e.is_placed() => Some((false, 0, false)),
            _ if e.is_left() || is_a_phones(e) => None,
            // (speakers and headphones count as microphones do)
            Kind::Microphone => Some((true, chosen(e), true)),
            Kind::Other => Some((true, chosen(e), false)),
            Kind::Virtual | Kind::Own(_) => None,
        };
        let others = others()?.into_iter();
        let ranked = others.filter_map(|(end, device)| Some((rank(&end)?, end, device)));
        // The first of equals, as Windows lists them.
        let best = ranked.min_by_key(|(rank, ..)| Reverse(*rank));
        Ok(best.map(|(_, end, device)| Ear {
            unknown: !end.is_placed(),
            for_now: !known || !end.is_placed(),
            id: end.id,
            device,
        }))
    }

    /// What another look means for a sound that plays here. True: it goes on
    /// over there. An error: nor may it stay.
    pub fn follow<E>(&mut self, now: Result<Ear<D>, E>) -> Result<bool, E> {
        match now {
            Ok(now) if now.id == self.id => *self = now,
            Ok(now) if !now.for_now => return Ok(true),
            // So it was one of HushMic's.
            Err(e) if self.unknown => return Err(e),
            // It stays until there is more to go by. An output that is gone
            // says so itself.
            _ => self.for_now = true,
        }
        Ok(false)
    }
}

// --- the look ---------------------------------------------------------------------

/// Everything one look gathers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// Windows' sound service answers.
    pub service: bool,
    /// All endpoints, also those that are not there now, in Windows' order.
    pub ends: Vec<End>,
    /// The sound devices, with ends or without.
    pub devices: Vec<Thing>,
    /// The endpoint id of the default microphone.
    pub default: Option<String>,
    /// Windows' privacy settings let desktop programs use the microphone.
    pub allowed: bool,
    pub usb: Installed,
    /// The cable's driver is loaded.
    pub cable_driver: bool,
}

/// One look at everything the app shows of it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sound {
    /// Windows' sound service answers. (Otherwise there are no microphones
    /// and no names here, and the cable is as far as its driver says.)
    pub service: bool,
    /// The microphones that are there now, without HushMic's own ends:
    /// first those somebody speaks into, then line inputs and the like, then
    /// other programs' virtual ones, each in Windows' order.
    pub microphones: Vec<Device>,
    /// The id of the one Windows uses by default. None: there is none, or it
    /// is HushMic's own.
    pub default: Option<String>,
    /// Windows' default microphone is HushMic's own.
    pub default_is_ours: bool,
    /// Windows' privacy settings let desktop programs use the microphone.
    pub allowed: bool,
    pub cable: Installed,
    pub usb: Installed,
    /// The names other programs list HushMic's microphone by, for each way
    /// out that has one now.
    pub cable_microphone: Option<String>,
    pub usb_microphone: Option<String>,
    /// What Windows runs the cable's ends with: the one HushMic plays into,
    /// the one programs record.
    pub cable_formats: Option<[String; 2]>,
}

impl Facts {
    pub fn cable(&self) -> (Installed, Option<Cable>) {
        cable(&self.ends, &self.devices, self.cable_driver)
    }

    /// What is just being set up or taken away: the ends that Windows has not
    /// placed yet (or no longer), by their ids, and a cable that has a driver
    /// and not both its ends. As a rule that is over within a second.
    pub fn moving(&self) -> Vec<String> {
        let new = |e: &&End| e.state == State::Active && !e.is_placed();
        let ends = self.ends.iter().filter(new).map(|e| e.id.clone());
        // Only the next start of Windows changes that.
        let for_good = self.devices.iter().any(|d| d.is(CABLE) && d.needs_restart)
            || self.ends.iter().any(End::is_left);
        let cable = self.cable().0 == Installed::Restart && !for_good;
        ends.chain(cable.then(|| CABLE.into())).collect()
    }

    /// Whether there is any of that.
    pub fn moves(&self) -> bool {
        !self.moving().is_empty()
    }

    pub fn sound(&self) -> Sound {
        let (installed, cable) = self.cable();
        let mut sound = Sound {
            service: self.service,
            allowed: self.allowed,
            cable: installed,
            usb: self.usb.clone(),
            ..Default::default()
        };
        if !self.service {
            // Without its ends nobody can say how the cable stands.
            if self.ends.is_empty() && sound.cable != Installed::No {
                sound.cable = Installed::Unknown;
            }
            return sound;
        }
        let mut found: Vec<(Kind, &End)> = self
            .ends
            .iter()
            .filter(|e| e.records && e.state == State::Active && !e.is_left())
            .map(|e| (kind(e), e))
            .collect();
        found.sort_by_key(|(kind, _)| kind.rank());
        for (kind, end) in found {
            let is_default = self.default.as_deref() == Some(&end.id);
            if let Kind::Own(way) = kind {
                sound.default_is_ours |= is_default;
                let name = match way {
                    Output::VbCable => &mut sound.cable_microphone,
                    Output::UsbMic => &mut sound.usb_microphone,
                };
                *name = Some(end.name.clone());
                continue;
            }
            let device = device(end, kind, &sound.microphones);
            if is_default {
                sound.default = Some(device.id.clone());
            }
            sound.microphones.push(device);
        }
        // One end alone is no way out, nor is a cable that is too old.
        if !matches!(sound.cable, Installed::Yes { .. }) {
            sound.cable_microphone = None;
        }
        sound.cable_formats = cable.map(|c| c.formats);
        sound
    }
}

fn device(end: &End, kind: Kind, others: &[Device]) -> Device {
    // The command line and the settings hold an id as one word; and no two
    // devices share one, whatever a driver made Windows believe.
    let stable = end
        .stable
        .as_ref()
        .filter(|s| !s.contains(char::is_whitespace))
        .filter(|s| !others.iter().any(|d| d.id == **s));
    Device {
        id: stable.unwrap_or(&end.id).clone(),
        name: end.name.clone(),
        is_virtual: kind == Kind::Virtual,
        also: stable.map(|_| end.id.clone()),
        format: end.format.clone().unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thing(instance: &str, hardware: &[&str]) -> Thing {
        Thing {
            instance: instance.into(),
            hardware: hardware.iter().map(|h| h.to_string()).collect(),
            version: Some("10.0.26100.1".into()),
            ..Default::default()
        }
    }

    /// The way from a card on the board up to the computer.
    fn board() -> Vec<Thing> {
        vec![
            thing("PCI\\VEN_8086&DEV_293E\\5&1", &["PCI\\VEN_8086&DEV_293E"]),
            thing("ACPI\\PNP0A08\\0", &["ACPI\\VEN_PNP&DEV_0A08"]),
            thing("ACPI_HAL\\PNP0C08\\0", &["ACPI_HAL\\PNP0C08"]),
            thing("ROOT\\ACPI_HAL\\0000", &["acpiapic"]),
            top(),
        ]
    }

    fn top() -> Thing {
        thing("HTREE\\ROOT\\0", &[])
    }

    fn on(first: Thing, rest: Vec<Thing>) -> Vec<Thing> {
        std::iter::once(first).chain(rest).collect()
    }

    fn mic(id: &str, name: &str, form: u32, line: Vec<Thing>) -> End {
        End {
            id: id.into(),
            name: name.into(),
            records: true,
            state: State::Active,
            form: Some(form),
            format: Some("48000 Hz, 1 ch, 16 bit".into()),
            line,
            ..Default::default()
        }
    }

    fn codec() -> Vec<Thing> {
        on(
            thing("HDAUDIO\\FUNC_01\\6&2", &["HDAUDIO\\FUNC_01"]),
            board(),
        )
    }

    fn bluetooth(service: &str) -> Vec<Thing> {
        let mut line = vec![
            thing("BTHHFENUM\\BthHFPAudio\\8&1", &["BTHHFENUM\\BthHFPAudio"]),
            thing("BTHENUM\\x\\7&1", &[service]),
            thing("BTH\\MS_BTHBRB\\6&1", &["BTH\\MS_BTHBRB"]),
            thing("USB\\VID_8087&PID_0026\\5&1", &["USB\\VID_8087&PID_0026"]),
        ];
        line.extend(board());
        line
    }

    fn driver(instance: &str, hardware: &str) -> Vec<Thing> {
        on(thing(instance, &[hardware]), vec![top()])
    }

    /// A USB microphone plugged in through usbip-win2.
    fn usb_ip(product: &str) -> Vec<Thing> {
        let mut device = thing("USB\\VID_1209&PID_0001\\HM01", &["USB\\VID_1209&PID_0001"]);
        device.says = Some(product.into());
        vec![
            thing("USB\\VID_1209&PID_0001&MI_00\\3&1", &["USB\\VID_1209"]),
            device,
            thing("USB\\ROOT_HUB30\\1&2", &["USB\\ROOT_HUB30"]),
            thing("ROOT\\USB\\0000", &["ROOT\\USBIP_WIN2\\UDE"]),
            top(),
        ]
    }

    fn vb_cable(version: &str) -> Thing {
        Thing {
            version: Some(version.into()),
            ..thing("ROOT\\MEDIA\\0000", &["VBAudioVACWDM"])
        }
    }

    /// The three ends of 3.5.2.0, as Windows lists them, under a name the
    /// user gave them.
    fn cable_ends(of: &Thing) -> Vec<End> {
        let line = || on(of.clone(), vec![top()]);
        let end = |id: &str, name: &str, form| End {
            records: false,
            ..mic(id, name, form, line())
        };
        vec![
            mic("rec", "Voice (VB-Audio Virtual Cable)", 2, line()),
            end("play16", "CABLE In 16ch (VB-Audio Virtual Cable)", 2),
            end("play", "Pipe (VB-Audio Virtual Cable)", 1),
        ]
    }

    #[test]
    fn a_device_counts_by_what_it_hangs_on() {
        let kind = |form, line| super::kind(&mic("x", "Any name", form, line));
        assert_eq!(kind(4, codec()), Kind::Microphone);
        assert_eq!(kind(2, codec()), Kind::Other, "a line input");
        assert_eq!(kind(8, codec()), Kind::Other, "S/PDIF");
        assert_eq!(kind(10, codec()), Kind::Microphone, "an interface's input");
        // Windows does not say what it hangs on.
        assert_eq!(kind(4, vec![]), Kind::Microphone);
        // A headset, and a phone.
        let headset = "BTHENUM\\{0000111e-0000-1000-8000-00805f9b34fb}_VID&0001054c";
        let phone = "BTHENUM\\{0000111F-0000-1000-8000-00805F9B34FB}_VID&0001004c";
        assert_eq!(kind(5, bluetooth(headset)), Kind::Microphone);
        assert_eq!(kind(5, bluetooth(phone)), Kind::Other);
        // Remote Desktop's.
        assert_eq!(kind(0, vec![top()]), Kind::Microphone);
        // Other programs' drivers, among them VB-Audio's other cables.
        for (instance, hardware) in [
            ("ROOT\\MEDIA\\0001", "Steam Streaming Microphone"),
            ("ROOT\\MEDIA\\0002", "VBAudioVACAWDM"),
            ("ROOT\\MEDIA\\0003", "VBAudioHiFiCable"),
            ("SWD\\SOMETHING\\1", "Krisp"),
        ] {
            assert_eq!(kind(4, driver(instance, hardware)), Kind::Virtual);
        }
    }

    /// An output: the form Windows gives it, and what it hangs on.
    fn output(id: &str, form: u32, line: Vec<Thing>) -> End {
        End {
            records: false,
            ..mic(id, "Any name", form, line)
        }
    }

    /// Where a page plays: which of `outputs` it is, whether nobody knows
    /// whose, and whether to look again.
    fn heard_on(
        default: &End,
        outputs: &[End],
        count: &[(&str, u64)],
    ) -> Option<(String, bool, bool)> {
        let others = || Ok(outputs.iter().map(|e| (e.clone(), ())).collect());
        let chosen = |e: &End| count.iter().find(|c| c.0 == e.id).map_or(0, |c| c.1);
        let ear = Ear::find::<()>((default.clone(), ()), others, chosen).unwrap()?;
        Some((ear.id, ear.unknown, ear.for_now))
    }

    fn playing_ends() -> Vec<End> {
        let mut ends = cable_ends(&vb_cable("3.5.2.0"));
        ends.retain(|e| !e.records);
        assert_eq!(ends.len(), 2);
        ends
    }

    #[test]
    fn a_page_plays_where_the_user_hears_windows() {
        // Whatever it is: he chose it himself.
        let game = driver("ROOT\\MEDIA\\0001", "Steam Streaming Speakers");
        for (form, line) in [(1, codec()), (9, codec()), (1, game), (0, vec![top()])] {
            let all = || -> Result<_, ()> { panic!("there is nothing more to ask") };
            let default = (output("x", form, line), 7);
            let ear = Ear::find(default, all, |_| 0).unwrap().unwrap();
            assert_eq!((ear.id.as_str(), ear.device), ("x", 7));
            assert!(!ear.unknown && !ear.for_now);
        }
    }

    /// What is played into the cable goes into the user's calls, and some
    /// program may still record what is left of one.
    #[test]
    fn a_page_never_plays_into_the_way_out() {
        let phone = "BTHENUM\\{0000111F-0000-1000-8000-00805F9B34FB}_VID&0001004c";
        let mut ends = playing_ends();
        ends.extend([
            output("phone", 5, bluetooth(phone)),
            output("other", 1, driver("ROOT\\MEDIA\\0003", "VBAudioVACAWDM")),
            output("left", 1, on(Thing::default(), vec![top()])),
            output("left too", 1, on(Thing::default(), board())),
        ]);
        let ours: Vec<End> = [0, 1, 4, 5].map(|i| ends[i].clone()).into();
        let mut count = vec![("play", 9), ("phone", 8), ("other", 7), ("left", 6)];
        for default in &ours {
            assert_eq!(heard_on(default, &ends, &count), None);
        }
        // There Windows would play without it: where it did last,
        let real = [("screen", 9), ("speakers", 1), ("headset", 5)];
        ends.extend(real.map(|(id, form)| output(id, form, codec())));
        let there = |id: &str| Some((id.to_string(), false, false));
        for default in &ours {
            for last in ["screen", "speakers", "headset"] {
                count.truncate(4);
                count.extend([(last, 3), ("screen", 1), ("speakers", 2)]);
                assert_eq!(heard_on(default, &ends, &count), there(last));
            }
            // or where that is most likely.
            assert_eq!(heard_on(default, &ends, &[]), there("speakers"));
        }
    }

    #[test]
    fn an_output_nobody_knows_yet_waits_for_its_turn() {
        for line in [vec![], vec![top()]] {
            let new = output("new", 1, line);
            let speakers = output("speakers", 1, codec());
            let both = [new.clone(), speakers.clone()];
            let count = [("new", 9)];
            // The new one is the default, or the cable is.
            for (default, soon) in [(&new, true), (&playing_ends()[0], false)] {
                let on = heard_on(default, &both, &count);
                assert_eq!(on, Some(("speakers".into(), false, soon)));
                let on = heard_on(default, &both[..1], &count);
                assert_eq!(on, Some(("new".into(), true, true)), "nothing else");
            }
        }
    }

    #[test]
    fn a_sound_follows_the_user_and_stays_until_it_is_known_where_to() {
        let ear = |id: &str, unknown, for_now| Ear {
            id: id.into(),
            device: (),
            unknown,
            for_now,
        };
        // Whether it stays and looks again, or goes.
        let after = |mut here: Ear<()>, now: Result<Ear<()>, u8>| {
            let goes = here.follow(now)?;
            Ok((!goes).then_some(here.for_now))
        };
        let (stays, looks, goes) = (Ok(Some(false)), Ok(Some(true)), Ok(None));
        let known = || ear("a", false, false);
        assert_eq!(after(known(), Ok(known())), stays);
        assert_eq!(after(known(), Ok(ear("b", false, false))), goes);
        // It is not known yet where to, or there is no answer.
        assert_eq!(after(known(), Ok(ear("b", false, true))), looks);
        assert_eq!(after(known(), Ok(ear("b", true, true))), looks);
        assert_eq!(after(known(), Err(1)), looks);
        assert_eq!(after(ear("a", false, true), Ok(known())), stays);
        // One nobody knew turns out to be fine, or to be HushMic's.
        let unknown = || ear("a", true, true);
        assert_eq!(after(unknown(), Ok(unknown())), looks);
        assert_eq!(after(unknown(), Ok(known())), stays);
        assert_eq!(after(unknown(), Ok(ear("b", false, false))), goes);
        assert_eq!(after(unknown(), Err(1)), Err(1));
    }

    #[test]
    fn hushmics_own_ends_are_told_whatever_they_are_called() {
        let line = driver("ROOT\\MEDIA\\0000", "vbaudiovacwdm");
        let own = super::kind(&mic("x", "My cable", 2, line));
        assert_eq!(own, Kind::Own(Output::VbCable));
        let own = super::kind(&mic("x", "Voice (HushMic)", 4, usb_ip("HushMic")));
        assert_eq!(own, Kind::Own(Output::UsbMic));
        // The same driver brings other devices too: these are real.
        let test = super::kind(&mic("x", "Mic", 4, usb_ip("HushMic Test Microphone")));
        assert_eq!(test, Kind::Microphone);
        // A real device cannot pass for ours by its name.
        let mut line = usb_ip("HushMic");
        line.splice(3.., board());
        assert_eq!(super::kind(&mic("x", "HushMic", 4, line)), Kind::Microphone);
    }

    #[test]
    fn versions_are_numbers() {
        assert_eq!(parse("3.5.2.0"), OLDEST);
        assert_eq!(parse(" 3.5 "), [3, 5, 0, 0]);
        assert_eq!(parse(""), [0; 4]);
        assert_eq!(parse("3.x.70000.4"), [3, 0, 0, 4]);
        assert!(parse("3.10.0.0") > OLDEST && parse("3.5.1.9") < OLDEST);
        assert!(parse("1.0.3.5") < OLDEST, "the driver of 2014");
    }

    #[test]
    fn the_cable_is_found_by_its_hardware_id() {
        let device = vb_cable("3.5.2.0");
        let mut ends = cable_ends(&device);
        let (state, found) = cable(&ends, std::slice::from_ref(&device), true);
        let version = || "3.5.2.0".to_string();
        assert_eq!(state, Installed::Yes { version: version() });
        let found = found.unwrap();
        assert_eq!((&*found.play, &*found.record), ("play", "rec"));
        assert_eq!(found.microphone, "Voice (VB-Audio Virtual Cable)");
        assert_eq!(found.version, OLDEST);
        // Not every driver says what kind of end it is.
        ends.iter_mut().for_each(|e| e.form = None);
        let (_, found) = cable(&ends, std::slice::from_ref(&device), true);
        assert_eq!(found.unwrap().play, "play");
        // Its relatives are others.
        let other = Thing {
            hardware: vec!["VBAudioVACAWDM".into()],
            ..device.clone()
        };
        let ends = cable_ends(&other);
        assert_eq!(cable(&ends, &[other], false), (Installed::No, None));
        assert_eq!(cable(&[], &[], false), (Installed::No, None));
    }

    #[test]
    fn a_cable_that_cannot_be_used_says_why() {
        let version = || "3.5.2.0".to_string();
        let state = |device: &Thing, change: &dyn Fn(&mut Vec<End>)| {
            let mut ends = cable_ends(device);
            change(&mut ends);
            cable(&ends, std::slice::from_ref(device), true).0
        };
        let good = vb_cable("3.5.2.0");
        let off = Installed::Off { version: version() };
        // Either end switched off; the third does not matter.
        assert_eq!(state(&good, &|e| e[0].state = State::Off), off);
        assert_eq!(state(&good, &|e| e[2].state = State::Off), off);
        let yes = state(&good, &|e| e[1].state = State::Off);
        assert_eq!(yes, Installed::Yes { version: version() });
        // The driver runs, its ends are not there.
        assert_eq!(state(&good, &|e| e.clear()), Installed::Restart);
        let gone = state(&good, &|e| e.iter_mut().for_each(|e| e.state = State::Gone));
        assert_eq!(gone, Installed::Restart);
        // What the device manager says.
        let with = |problem, needs_restart| Thing {
            problem,
            needs_restart,
            ..vb_cable("3.5.2.0")
        };
        assert_eq!(state(&with(22, false), &|_| {}), off);
        assert_eq!(state(&with(14, true), &|_| {}), Installed::Restart);
        assert_eq!(state(&with(21, false), &|_| {}), Installed::Restart);
        assert_eq!(state(&with(28, false), &|_| {}), Installed::No);
        let broken = Installed::Broken {
            version: version(),
            problem: 52,
        };
        assert_eq!(state(&with(52, false), &|_| {}), broken);
        let none = Thing {
            version: None,
            ..good.clone()
        };
        assert_eq!(state(&none, &|_| {}), Installed::No);
        // One too old is told with its version, and found.
        let old = vb_cable("3.3.1.7");
        let both = [old.clone(), with(10, false)];
        let (state, found) = cable(&cable_ends(&old), &both, true);
        let version = "3.3.1.7".to_string();
        assert_eq!(state, Installed::Old { version });
        assert_eq!(found.unwrap().version, [3, 3, 1, 7]);
    }

    fn facts() -> Facts {
        let device = vb_cable("3.5.2.0");
        let mut ends = vec![
            mic("line", "Line In (Card)", 2, codec()),
            mic("krisp", "Krisp", 4, driver("ROOT\\MEDIA\\0007", "krisp")),
        ];
        ends.extend(cable_ends(&device));
        ends.push(End {
            stable: Some("stable".into()),
            ..mic("usb", "Microphone (USB)", 4, codec())
        });
        ends.push(mic("ours", "Microphone (HushMic)", 4, usb_ip("HushMic")));
        for (id, state) in [("off", State::Off), ("jack", State::Unplugged)] {
            ends.push(End {
                state,
                ..mic(id, "Not there", 4, codec())
            });
        }
        Facts {
            service: true,
            ends,
            devices: vec![device],
            default: Some("usb".into()),
            allowed: true,
            usb: Installed::No,
            cable_driver: true,
        }
    }

    #[test]
    fn microphones_come_first_and_ours_not_at_all() {
        let s = facts().sound();
        let list = s.microphones.iter().map(|d| (&*d.id, d.is_virtual));
        assert_eq!(
            list.collect::<Vec<_>>(),
            [("stable", false), ("line", false), ("krisp", true)]
        );
        let mut f = facts();
        f.ends.swap(0, 1);
        assert_eq!(f.sound().microphones, s.microphones, "in whatever order");
        assert_eq!(s.default.as_deref(), Some("stable"));
        assert!(!s.default_is_ours && s.service && s.allowed);
        assert!(s.microphones[0].is("usb"), "also by the endpoint's id");
        assert_eq!(s.microphones[1].also, None);
        assert_eq!(s.microphones[1].format, "48000 Hz, 1 ch, 16 bit");
        let name = s.cable_microphone.as_deref();
        assert_eq!(name, Some("Voice (VB-Audio Virtual Cable)"));
        assert_eq!(s.usb_microphone.as_deref(), Some("Microphone (HushMic)"));
        assert!(s.cable_formats.is_some());
    }

    /// Built into the computer, without a card.
    #[test]
    fn hardware_hangs_on_the_board_too() {
        for bus in ["ACPI\\10EC5682\\1", "ACPI_HAL\\PNP0C08\\0"] {
            let line = on(thing(bus, &["x"]), vec![top()]);
            assert_eq!(kind(&mic("x", "Any name", 4, line)), Kind::Microphone);
        }
        for form in [7, 9] {
            assert_eq!(kind(&mic("x", "Digital", form, codec())), Kind::Other);
        }
        let music = "BTHENUM\\{0000110A-0000-1000-8000-00805F9B34FB}_VID&0001004c";
        let phone = mic("x", "Phone", 4, bluetooth(music));
        assert_eq!(kind(&phone), Kind::Other, "what a phone plays");
    }

    /// As after a setup that went wrong.
    #[test]
    fn of_two_cables_the_one_that_works_counts() {
        let place = |mut device: Thing, n: usize| {
            device.instance = format!("ROOT\\MEDIA\\000{n}");
            let mut ends = cable_ends(&device);
            ends.iter_mut().for_each(|e| e.id += &n.to_string());
            (device, ends)
        };
        let problem = |problem| Thing {
            problem,
            ..vb_cable("3.5.2.0")
        };
        let restart = Thing {
            needs_restart: true,
            ..vb_cable("3.5.2.0")
        };
        // From the best down.
        let all = [
            vb_cable("3.5.2.0"),
            problem(22),
            restart,
            vb_cable("3.3.1.7"),
            problem(10),
            problem(28),
        ];
        for (i, better) in all.iter().enumerate() {
            for worse in &all[i + 1..] {
                let alone = |d: &Thing| {
                    let (d, ends) = place(d.clone(), 1);
                    cable(&ends, &[d], true).0
                };
                for (first, second) in [(better, worse), (worse, better)] {
                    let (a, mut ends) = place(first.clone(), 1);
                    let (b, more) = place(second.clone(), 2);
                    ends.extend(more);
                    let (there, way) = cable(&ends, &[a, b], true);
                    assert_eq!(there, alone(better));
                    let n = if first == better { "1" } else { "2" };
                    assert!(way.is_none_or(|w| w.play == format!("play{n}")));
                }
            }
        }
    }

    /// The user may give all three any name.
    #[test]
    fn hushmic_plays_into_the_end_that_is_speakers() {
        let device = vb_cable("3.5.2.0");
        let mut ends = cable_ends(&device);
        ends[1].name = "Second (VB-Audio Virtual Cable)".into();
        ends[2].name = "Desk 16 (VB-Audio Virtual Cable)".into();
        let way = cable(&ends, &[device], true).1.unwrap();
        assert_eq!((&*way.play, &*way.record), ("play", "rec"));
    }

    #[test]
    fn our_own_microphone_is_no_default_to_use() {
        for id in ["rec", "ours"] {
            let s = Facts {
                default: Some(id.into()),
                ..facts()
            };
            let s = s.sound();
            assert_eq!((s.default, s.default_is_ours), (None, true));
        }
        let s = Facts {
            default: None,
            ..facts()
        };
        assert!(!s.sound().default_is_ours);
    }

    #[test]
    fn a_cable_that_is_no_way_out_has_no_microphone() {
        let mut f = facts();
        f.ends[4].state = State::Off;
        let s = f.sound();
        assert!(matches!(s.cable, Installed::Off { .. }));
        assert_eq!(s.cable_microphone, None);
        assert_eq!(s.cable_formats, None);
        assert_eq!(s.microphones.len(), 3, "its other end is still ours");
    }

    /// As it was seen while the cable's setup ran, and when it was removed.
    #[test]
    fn what_comes_and_goes_is_waited_for() {
        assert!(!facts().moves());
        let change = |change: &dyn Fn(&mut Facts)| {
            let mut f = facts();
            change(&mut f);
            f
        };
        let names = |f: &Facts| f.sound().microphones.len();
        // The end programs record is there, and its device not yet, or no
        // longer.
        for line in [vec![], vec![top()]] {
            let f = change(&|f| f.ends[2].line = line.clone());
            assert!(f.moves() && !f.ends[2].is_placed());
        }
        let playing = change(&|f| f.ends.retain(|e| e.id != "play"));
        assert!(playing.moves());
        let going = change(&|f| f.devices[0].problem = 21);
        assert!(going.moves());
        let gone = change(&|f| {
            f.ends
                .retain(|e| !matches!(kind(e), Kind::Own(Output::VbCable)));
            f.devices.clear();
        });
        assert!(gone.moves() && gone.cable().0 == Installed::Restart);
        // Each of them by itself.
        let mut both = gone.clone();
        both.ends[0].line = vec![top()];
        assert_eq!(both.moving(), ["line", CABLE]);
        let gone = Facts {
            cable_driver: false,
            ..gone
        };
        assert!(!gone.moves() && gone.cable().0 == Installed::No);

        // Removed while a program recorded it: its ends work on, without a
        // device, and only a new start of Windows ends that.
        let left = change(&|f| {
            let of = Thing {
                needs_restart: true,
                ..Default::default()
            };
            let ours = f.ends[2..5].iter_mut();
            ours.for_each(|e| e.line = vec![of.clone(), top()]);
            f.devices.clear();
        });
        assert!(!left.moves(), "nothing to wait for");
        assert_eq!(left.sound().cable, Installed::Restart);
        assert_eq!(names(&left), names(&facts()), "it is nobody's microphone");
        let wanted = change(&|f| f.devices[0].needs_restart = true);
        assert!(!wanted.moves() && wanted.cable().0 == Installed::Restart);
        // An end that is switched off and Remote Desktop's are in place.
        let calm = change(&|f| {
            f.ends[0].line.clear();
            f.ends[0].state = State::Off;
            f.ends[1] = mic("rdp", "Remote Audio", 0, vec![top()]);
        });
        assert!(!calm.moves());
    }

    #[test]
    fn an_id_is_one_word_and_belongs_to_one_device() {
        let mut f = facts();
        for e in f.ends.iter_mut().filter(|e| e.records) {
            e.stable = Some("same".into());
        }
        f.ends[0].stable = Some("two words".into());
        let ids = |s: Sound| s.microphones.into_iter().map(|d| d.id).collect::<Vec<_>>();
        assert_eq!(ids(f.sound()), ["same", "line", "krisp"]);
    }

    /// Of several devices with one stable id the list gives it to the first
    /// of the lowest rank, in whatever order Windows has them:
    /// `win::devices::listed` opens that one.
    #[test]
    fn an_id_that_two_share_opens_the_one_that_is_listed() {
        let there = |e: &End| e.records && e.state == State::Active;
        let all: Vec<End> = facts().ends.into_iter().filter(there).collect();
        for a in &all {
            for b in all.iter().filter(|b| b.id != a.id) {
                let mut f = facts();
                f.ends = vec![a.clone(), b.clone()];
                f.ends
                    .iter_mut()
                    .for_each(|e| e.stable = Some("same".into()));
                let first = f.ends.iter().min_by_key(|e| kind(e).rank()).unwrap();
                let listed = f.sound().microphones.into_iter();
                match listed.clone().find(|d| d.id == "same") {
                    Some(d) => assert_eq!(d.also.as_ref(), Some(&first.id)),
                    None => assert!(matches!(kind(first), Kind::Own(_))),
                }
            }
        }
    }

    /// Windows lists the ends even while its sound service is stopped.
    #[test]
    fn without_the_sound_service_there_is_nothing_to_record() {
        let f = Facts {
            service: false,
            ..facts()
        };
        let s = f.sound();
        assert!(s.microphones.is_empty() && !s.service);
        assert_eq!((s.default, s.cable_microphone), (None, None));
        assert!(matches!(s.cable, Installed::Yes { .. }) && s.allowed);
        let f = Facts { ends: vec![], ..f };
        assert_eq!(f.sound().cable, Installed::Unknown);
        let none = Facts {
            devices: vec![],
            cable_driver: false,
            ..f
        };
        assert_eq!(none.sound().cable, Installed::No, "that much is certain");
    }
}
