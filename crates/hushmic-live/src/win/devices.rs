// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The sound devices of this computer: its microphones, the default one,
//! and the two ways out.

use super::com::{enumerator, given_text, wait_for_any, wide, At, Com, Event, Props};
use super::nodes::{sound_devices, Node};
use super::notices::Notices;
use super::privacy::{self, Changes};
use super::services::{self, Services};
use super::Error;
use crate::ends::{kind, End, Facts, Kind, State, Thing, CABLE_DRIVER};
use crate::proto::Installed;
use crate::watch::{watch, Computer};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{Interface, GUID, PCWSTR};
use windows::Win32::Devices::FunctionDiscovery::{
    PKEY_Device_DeviceDesc, PKEY_Device_FriendlyName,
};
use windows::Win32::Devices::Properties::DEVPKEY_Device_BusReportedDeviceDesc;
use windows::Win32::Foundation::{ERROR_NOT_FOUND, PROPERTYKEY};
use windows::Win32::Media::Audio::{
    eAll, eCapture, eConsole, eRender, EDataFlow, IMMDevice, IMMDeviceEnumerator, IMMEndpoint,
    PKEY_AudioEndpoint_FormFactor, PKEY_AudioEngine_DeviceFormat, DEVICE_STATE,
    DEVICE_STATEMASK_ALL, DEVICE_STATE_ACTIVE, DEVICE_STATE_DISABLED, DEVICE_STATE_UNPLUGGED,
};

pub use crate::ends::Sound;

/// The id Windows keeps for a device over updates of itself and of drivers;
/// the endpoint's own id does not survive all of them. Windows 11 has it
/// since 24H2, and not for every device.
pub(super) const STABLE_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e),
    pid: 12,
};

/// [`Error::code`] for a device that is not there: unplugged, switched off,
/// or never seen (`ERROR_NOT_FOUND` as an `HRESULT`).
pub const GONE: i32 = 0x8007_0490_u32 as i32;

// --- one look -----------------------------------------------------------------------

/// Looks now. Takes some 10 ms; more when a driver is slow to answer.
pub fn look() -> Sound {
    facts().sound()
}

/// Everything [`look`] goes by, for `--doctor`: also the ends that are
/// switched off or not there.
pub fn facts() -> Facts {
    let mut tree = Tree::default();
    let mut facts = drivers(&mut tree);
    // What there is no answer to stays empty.
    let _ = ask(&mut facts, &mut tree);
    facts
}

/// What of [`facts`] Windows says without its sound service. That one can
/// stand still, and whoever asks it waits as long.
pub fn facts_without_service() -> Facts {
    drivers(&mut Tree::default())
}

fn drivers(tree: &mut Tree) -> Facts {
    Facts {
        allowed: privacy::denied().is_none(),
        usb: usb(),
        cable_driver: services::driver_runs(CABLE_DRIVER),
        devices: sound_devices()
            .into_iter()
            .filter(|n| n.status().is_some())
            .map(|n| tree.thing(n))
            .collect(),
        ..Default::default()
    }
}

fn usb() -> Installed {
    use hushmic_usbmic::driver::{state, State};
    match state() {
        State::No => Installed::No,
        State::Old(version) => Installed::Old { version },
        State::New(version) => Installed::New { version },
        State::Restart => Installed::Restart,
        State::Yes(version) => Installed::Yes { version },
    }
}

fn ask(facts: &mut Facts, tree: &mut Tree) -> Result<(), Error> {
    let _com = Com::enter()?;
    let all = enumerator()?;
    for device in list(&all, eAll, DEVICE_STATE(DEVICE_STATEMASK_ALL))? {
        // One that goes away while it is asked is not there.
        if let Ok(end) = end(&device, tree) {
            facts.ends.push(end);
        }
    }
    // While the sound service is stopped Windows lists the ends all the
    // same, and refuses this question: `service` stays false then.
    facts.default = default(&all)?;
    facts.service = services::sound_runs()?;
    Ok(())
}

pub(super) fn list(
    all: &IMMDeviceEnumerator,
    flow: EDataFlow,
    states: DEVICE_STATE,
) -> Result<Vec<IMMDevice>, Error> {
    // SAFETY: plain calls on live objects.
    unsafe {
        let list = all
            .EnumAudioEndpoints(flow, states)
            .at("IMMDeviceEnumerator::EnumAudioEndpoints")?;
        let count = list.GetCount().at("IMMDeviceCollection::GetCount")?;
        Ok((0..count).filter_map(|i| list.Item(i).ok()).collect())
    }
}

/// The endpoint id of the default microphone: the one programs get that ask
/// for none in particular (the console role).
fn default(all: &IMMDeviceEnumerator) -> Result<Option<String>, Error> {
    // SAFETY: a plain call.
    match unsafe { all.GetDefaultAudioEndpoint(eCapture, eConsole) } {
        Ok(d) => id(&d).map(Some),
        Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(None),
        Err(e) => Err(e).at("IMMDeviceEnumerator::GetDefaultAudioEndpoint"),
    }
}

fn id(device: &IMMDevice) -> Result<String, Error> {
    // SAFETY: a plain call; the string is ours to free.
    unsafe { device.GetId().map(|p| given_text(p)) }.at("IMMDevice::GetId")
}

fn state(device: &IMMDevice) -> Result<State, Error> {
    // SAFETY: a plain call.
    unsafe { device.GetState() }
        .at("IMMDevice::GetState")
        .map(state_of)
}

/// Whether the user switched the device with that id off in Windows' sound
/// settings. No if Windows does not say.
pub(super) fn is_off(id: &str) -> bool {
    let ask = || -> Result<State, Error> {
        let _com = Com::enter()?;
        let id = wide(id);
        // SAFETY: a plain call with a NUL-terminated id.
        let device = unsafe { enumerator()?.GetDevice(PCWSTR(id.as_ptr())) };
        state(&device.at("IMMDeviceEnumerator::GetDevice")?)
    };
    matches!(ask(), Ok(State::Off))
}

fn state_of(state: DEVICE_STATE) -> State {
    match state {
        DEVICE_STATE_ACTIVE => State::Active,
        DEVICE_STATE_DISABLED => State::Off,
        DEVICE_STATE_UNPLUGGED => State::Unplugged,
        _ => State::Gone,
    }
}

fn flow(device: &IMMDevice) -> Result<EDataFlow, Error> {
    let end: IMMEndpoint = device.cast().at("IMMDevice::QueryInterface(IMMEndpoint)")?;
    // SAFETY: a plain call.
    unsafe { end.GetDataFlow() }.at("IMMEndpoint::GetDataFlow")
}

pub(super) fn end(device: &IMMDevice, tree: &mut Tree) -> Result<End, Error> {
    let id = id(device)?;
    let props = Props::of(device)?;
    let name = match props.text(&PKEY_Device_FriendlyName)? {
        Some(name) => name,
        None => props
            .text(&PKEY_Device_DeviceDesc)?
            .unwrap_or_else(|| id.clone()),
    };
    Ok(End {
        // An error here must not make another id of the same device.
        stable: props.text(&STABLE_ID)?,
        name,
        records: flow(device)? == eCapture,
        state: state(device)?,
        form: props.number(&PKEY_AudioEndpoint_FormFactor)?,
        format: props
            .format(&PKEY_AudioEngine_DeviceFormat)?
            .map(|f| f.to_string()),
        line: Node::endpoint(&id)
            .and_then(Node::parent)
            .map(|n| n.line().map(|n| tree.thing(n)).collect())
            .unwrap_or_default(),
        id,
    })
}

/// What was asked of the device tree already: the ends of a look hang on a
/// few devices.
#[derive(Default)]
pub(super) struct Tree(HashMap<Node, Thing>);

impl Tree {
    fn thing(&mut self, node: Node) -> Thing {
        let ask = || {
            let status = node.status().unwrap_or_default();
            Thing {
                instance: node.instance().unwrap_or_default(),
                hardware: node.hardware_ids(),
                says: node.text(&DEVPKEY_Device_BusReportedDeviceDesc),
                version: node.driver_version(),
                problem: status.problem,
                needs_restart: status.needs_restart,
            }
        };
        self.0.entry(node).or_insert_with(ask).clone()
    }
}

// --- to open one --------------------------------------------------------------------

/// The microphone with that [`crate::proto::Device::id`] (the endpoint's own
/// id is fine too), if it is there now. [`GONE`] otherwise, and for
/// HushMic's own: it must never hear itself. COM must have been entered on
/// this thread.
pub fn endpoint(id: &str) -> Result<IMMDevice, Error> {
    let device = listed(id, eCapture)?;
    match kind(&end(&device, &mut Tree::default())?) {
        Kind::Own(_) => Err(Error {
            call: "HushMic's own microphone",
            code: GONE,
        }),
        _ => Ok(device),
    }
}

/// The output with that id: the cable's playing end (`Cable::play`), or
/// another.
pub fn output(id: &str) -> Result<IMMDevice, Error> {
    listed(id, eRender)
}

/// The device with that id, by either kind of id, as Windows has it in its
/// list of those that are there now. Not by `GetDevice`: Windows takes the
/// same device under another spelling of its id for another device, and two
/// programs that open one microphone under two spellings keep each other
/// from it (`IAudioClient::Initialize: 0x887c001a`, seen in build 26200).
/// The list's spelling is the one all programs have.
pub(super) fn listed(wanted: &str, flow: EDataFlow) -> Result<IMMDevice, Error> {
    let list = list(&enumerator()?, flow, DEVICE_STATE_ACTIVE)?;
    let own = |d: &&IMMDevice| id(d).is_ok_and(|id| id.eq_ignore_ascii_case(wanted));
    let stable = |d: &&IMMDevice| {
        let stable = Props::of(d).and_then(|p| p.text(&STABLE_ID));
        stable.is_ok_and(|id| id.as_deref() == Some(wanted))
    };
    // Should several have that one, it is the first of the lowest rank, as
    // in what is listed ([`Facts::sound`]).
    let shared = || {
        let mut tree = Tree::default();
        let mut rank = |d: &&IMMDevice| end(d, &mut tree).map_or(u8::MAX, |e| kind(&e).rank());
        list.iter().filter(stable).min_by_key(|d| rank(d))
    };
    let found = list.iter().find(own).or_else(shared);
    found.cloned().ok_or(Error {
        call: "IMMDeviceEnumerator::EnumAudioEndpoints",
        code: GONE,
    })
}

// --- the watch ----------------------------------------------------------------------

/// Notices come in lumps (a plugged-in headset makes some twenty): the look
/// waits until they stop for a moment, but not for ever.
const QUIET: Duration = Duration::from_millis(100);
const LUMP: Duration = Duration::from_millis(600);

/// Looks, tells, and tells again whenever something changed
/// ([`crate::watch`]). Letting it go ends it without waiting for a driver
/// that does not answer: no new call of `tell` begins then, one under way
/// goes on to its end.
pub struct Watch(Option<Arc<Signal>>);

struct Signal {
    /// Something may have changed.
    wake: Arc<Event>,
    /// The sound service stopped or started.
    service: Event,
    /// Tell even when nothing changed.
    again: AtomicBool,
    ended: AtomicBool,
}

impl Signal {
    fn new() -> Result<Signal, Error> {
        Ok(Signal {
            wake: Arc::new(Event::new()?),
            service: Event::new()?,
            again: AtomicBool::new(false),
            ended: AtomicBool::new(false),
        })
    }
}

impl Watch {
    /// `tell` runs on the watch's own thread, first with the look at the
    /// start.
    pub fn start(tell: impl FnMut(Sound) + Send + 'static) -> Watch {
        let begin = || -> Result<Arc<Signal>, String> {
            let signal = Arc::new(Signal::new().map_err(|e| e.to_string())?);
            let theirs = signal.clone();
            std::thread::Builder::new()
                .name("hushmic-devices".into())
                .spawn(move || follow(&theirs, tell))
                .map_err(|e| e.to_string())?;
            Ok(signal)
        };
        match begin() {
            Ok(signal) => Watch(Some(signal)),
            Err(e) => {
                eprintln!("hushmic: cannot follow the sound devices: {e}");
                Watch(None)
            }
        }
    }

    /// Look again now, and tell even when nothing changed.
    pub fn look_again(&self) {
        if let Some(s) = &self.0 {
            s.again.store(true, Ordering::Release);
            s.wake.set();
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(s) = &self.0 {
            s.ended.store(true, Ordering::Release);
            s.wake.set();
        }
    }
}

fn follow(signal: &Signal, tell: impl FnMut(Sound)) {
    // Also when it fails: the looks say then that nothing answers.
    let _com = Com::enter();
    let log = |e: Error| eprintln!("hushmic: some changes of the sound devices come late: {e}");
    let _services = Services::watch(&signal.service).map_err(log);
    watch(&mut Here {
        signal,
        switches: Changes::new().map_err(log).ok(),
        tell,
    });
}

/// This computer, for [`watch`].
struct Here<'a, T> {
    signal: &'a Signal,
    switches: Option<Changes>,
    tell: T,
}

impl<T: FnMut(Sound)> Computer for Here<'_, T> {
    type Notices = Notices;

    fn ask(&mut self) -> Option<Notices> {
        Notices::ask(&self.signal.wake).ok()
    }

    fn again(&mut self) -> bool {
        self.signal.again.swap(false, Ordering::AcqRel)
    }

    fn look(&mut self) -> Facts {
        facts()
    }

    fn now(&mut self) -> Instant {
        Instant::now()
    }

    fn tell(&mut self, sound: Sound) {
        (self.tell)(sound);
    }

    fn ended(&mut self) -> bool {
        self.signal.ended.load(Ordering::Acquire)
    }

    fn wait(&mut self, time: Duration) -> bool {
        let signal = self.signal;
        let mut handles = vec![signal.wake.handle(), signal.service.handle()];
        handles.extend(self.switches.iter().flat_map(|s| s.handles()));
        // SAFETY: all of them belong to values that live longer than this.
        let place = unsafe { wait_for_any(&handles, Some(time)) };
        match (place, &mut self.switches) {
            (Some(0 | 1), _) => {
                let end = Instant::now() + LUMP;
                let now =
                    || signal.ended.load(Ordering::Acquire) || signal.again.load(Ordering::Acquire);
                while !now() && Instant::now() < end && signal.wake.wait(Some(QUIET)) {}
            }
            (Some(place), Some(s)) => {
                if let Err(e) = s.heard(place - 2) {
                    eprintln!("hushmic: the privacy settings are looked at now and then: {e}");
                    self.switches = None;
                }
            }
            _ => {}
        }
        place == Some(1) || signal.service.wait(Some(Duration::ZERO))
    }
}

#[cfg(test)]
mod tests {
    use super::super::policy;
    use super::super::privacy::tests::Mine;
    use super::*;
    use crate::ends::Cable;
    use std::sync::mpsc::channel;
    use windows::Win32::Media::Audio::DEVICE_STATE_NOTPRESENT;

    const LONG: Duration = Duration::from_secs(30);

    /// Whatever this computer has: what is listed can be opened, by each of
    /// its ids and however they are spelled, and HushMic's own ends cannot.
    #[test]
    fn what_is_listed_can_be_opened() {
        let _com = Com::enter().unwrap();
        let opens = |r: Result<IMMDevice, Error>| match r {
            Ok(_) => true,
            Err(e) => {
                assert_eq!(e.code, GONE, "{e}");
                false
            }
        };
        let check = |facts: &Facts| {
            let sound = facts.sound();
            let listed = |id: &str| sound.microphones.iter().any(|d| d.is(id));
            let mut wrong = Vec::new();
            for d in &sound.microphones {
                for id in [Some(&d.id), d.also.as_ref()].into_iter().flatten() {
                    if !opens(endpoint(id)) || opens(output(id)) {
                        wrong.push(id.clone());
                    }
                }
                let own = d.also.as_ref().unwrap_or(&d.id);
                let found = endpoint(&own.to_ascii_uppercase()).and_then(|d| super::id(&d));
                if found.as_ref() != Ok(own) {
                    wrong.push(format!("{own} in capitals: {found:?}"));
                }
            }
            if let Some(cable) = facts.cable().1 {
                let Cable { record, play, .. } = cable;
                if opens(endpoint(&record)) || listed(&record) || !opens(output(&play)) {
                    wrong.push(record);
                }
            }
            wrong.extend(sound.default.clone().filter(|id| !listed(id)));
            match policy::defaults() {
                Ok(d) if d.record[0] == facts.default => {}
                // Windows does not say while its sound service is stopped.
                Err(_) if !facts.service => {}
                other => wrong.push(format!("{other:?}")),
            }
            let works = matches!(sound.cable, Installed::Yes { .. } | Installed::Old { .. });
            if works && !facts.cable_driver {
                wrong.push("the cable's driver".into());
            }
            let away = facts.ends.iter().filter(|e| e.state != State::Active);
            wrong.extend(away.map(|e| e.id.clone()).filter(|id| opens(endpoint(id))));
            let mut ends = facts.ends.iter();
            let switch = ends.find(|e| is_off(&e.id) != (e.state == State::Off));
            wrong.extend(switch.map(|e| format!("{}: switched off or not", e.id)));
            wrong
        };
        // Somebody may plug one in or out meanwhile: what counts is a look
        // during which everything stayed as it was.
        loop {
            let before = facts();
            let wrong = check(&before);
            if facts() == before {
                assert!(wrong.is_empty(), "{wrong:?} of {before:#?}");
                break;
            }
        }
        for nothing in ["", "x", "{0.0.1.00000000}.{no-such-device}"] {
            assert!(!opens(endpoint(nothing)) && !opens(output(nothing)));
            assert!(!is_off(nothing));
        }
    }

    #[test]
    fn an_end_that_is_switched_off_is_not_gone() {
        let states = [
            (DEVICE_STATE_ACTIVE, State::Active),
            (DEVICE_STATE_DISABLED, State::Off),
            (DEVICE_STATE_UNPLUGGED, State::Unplugged),
            (DEVICE_STATE_NOTPRESENT, State::Gone),
            // Switched off, and its device is unplugged.
            (DEVICE_STATE(0x1000_0002), State::Gone),
        ];
        for (theirs, ours) in states {
            assert_eq!(state_of(theirs), ours);
        }
    }

    #[test]
    fn a_watch_tells_at_the_start_and_when_asked() {
        let (tx, rx) = channel();
        let watch = Watch::start(move |s| drop(tx.send(s)));
        rx.recv_timeout(LONG).expect("the look at the start");
        watch.look_again();
        rx.recv_timeout(LONG).expect("the one that was asked for");
        drop(watch);
        // The thread ends, and with it the sender.
        while rx.recv_timeout(LONG).is_ok() {}
    }

    /// Letting go waits for nobody: here `tell` is what does not come back.
    #[test]
    fn a_watch_is_let_go_at_once() {
        let (begun, begins) = channel();
        let (go, wait) = channel::<()>();
        let watch = Watch::start(move |_| {
            begun.send(()).unwrap();
            let _ = wait.recv();
        });
        begins.recv_timeout(LONG).unwrap();
        watch.look_again();
        drop(watch);
        go.send(()).unwrap();
        assert!(begins.recv_timeout(LONG).is_err(), "nothing is told after");
    }

    /// The user does what the app asks for, and the app says so at once.
    #[test]
    fn a_privacy_switch_is_told_long_before_the_next_look() {
        let Some(mine) = Mine::new() else {
            return;
        };
        let (tx, rx) = channel();
        let _watch = Watch::start(move |s| {
            let _ = tx.send(s.allowed);
        });
        let told = |allowed: bool| {
            let end = Instant::now() + Duration::from_secs(10);
            let left = || end.saturating_duration_since(Instant::now());
            // Something else may happen on this computer too.
            while rx.recv_timeout(left()).expect("it is told in time") != allowed {}
        };
        told(true);
        for value in ["Deny", "Allow", "Deny"] {
            mine.set(value);
            told(value == "Allow");
        }
        assert_eq!(privacy::denied(), Some(privacy::Denied::Program));
        mine.remove();
        told(true);
    }

    #[test]
    fn a_lump_of_notices_is_waited_for_but_not_for_ever() {
        let signal = Signal::new().unwrap();
        let mut here = Here {
            signal: &signal,
            switches: None,
            tell: |_: Sound| {},
        };
        let mut wait = |time| {
            let begin = Instant::now();
            (here.wait(time), begin.elapsed())
        };
        // Clocks differ a little.
        let nearly = |time: Duration| time - Duration::from_millis(20);
        let short = Duration::from_millis(100);
        let (service, time) = wait(short);
        assert!(!service && time > nearly(short));
        signal.wake.set();
        let (service, time) = wait(LONG);
        assert!(!service && time > nearly(QUIET) && time < LONG);
        signal.service.set();
        assert!(wait(LONG).0, "the sound service");
        // It comes in the middle of a lump.
        signal.wake.set();
        signal.service.set();
        assert!(wait(LONG).0);
        assert!(!wait(short).0, "told once");
        // One after the other, without an end.
        let over = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                let end = Instant::now() + LONG;
                while !over.load(Ordering::Relaxed) && Instant::now() < end {
                    signal.wake.set();
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
            assert!(wait(LONG).1 < LONG / 2);
            over.store(true, Ordering::Relaxed);
        });
    }
}
