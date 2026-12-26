// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The threads of the sound process that ask drivers. Each opens one thing,
//! says so, keeps it until it is told to end or it ends by itself, and says
//! that. What the voice needs to live on (the engine, the queue, the mute)
//! is not theirs: they have it for as long as sound flows.

use super::com::{given_text, At, Com};
use super::nodes::Node;
use super::wasapi::{cable_fault, mic_fault, now, Capture, Packet, Render};
use super::worker::{Sign, Woken, Worker, LATE};
use super::{devices, log, privacy, process, Error};
use crate::flow::{self, Heard};
use crate::proto::{Fault, Installed};
use crate::voice::{Controls, Desk, Garage, Inlet, Numbers, Outlet, Taken, Voice};
use hushmic_engine::load::{init_engine, EngineConfig, LoadError};
use hushmic_engine::os::windows::{contract, ProAudio};
use hushmic_engine::{EngineView, HopPump, LiveEngine, TapSlot};
use hushmic_shm::tap;
use hushmic_usbmic::{Mic, Source};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering::*};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// So long without a sign from a device, and it is asked whether it is still
/// there.
pub(super) const LOOK: Duration = Duration::from_millis(100);
/// So long without a sign, and it counts as broken; at the beginning a
/// headset may have to switch over first.
pub(super) const DEAD: Duration = Duration::from_secs(2);
pub(super) const FIRST: Duration = Duration::from_secs(5);
/// Until the stream before has put its end of the voice back.
const HANDOVER: Duration = Duration::from_secs(2);

/// The cable asks every 5 ms where HushMic has it alone. When this thread
/// comes so late, the whole computer stood still, and whoever records did
/// too. The cable went on: what it took meanwhile stays in it, and the voice
/// comes later by that much for the rest of the call, more with every time
/// (30 ms do no harm, 35 can).
const STOOD_STILL: Duration = Duration::from_millis(30);
/// The cable runs empty while nobody plays: for as long as the standstill
/// was, and a little more. It holds 0.35 s at most.
const EMPTY: [Duration; 2] = [Duration::from_millis(10), Duration::from_millis(400)];

/// What the threads tell the one that decides.
pub enum Told {
    Heard(Heard),
    /// The stream with that number runs: with what, for people, and whether
    /// it has Windows' multimedia priority.
    Runs {
        n: u64,
        says: String,
        priority: bool,
    },
}

/// What the threads share.
pub struct All {
    pub controls: Arc<Controls>,
    pub numbers: Arc<Numbers>,
    desk: Arc<Desk<LiveEngine>>,
    inlet: Arc<Garage<Inlet<LiveEngine>>>,
    outlet: Arc<Garage<Outlet>>,
    /// See [`Tap`]. None: no engine yet, or one without a meter.
    tap: Mutex<Option<Tap>>,
    tell: Sender<Told>,
    /// When a microphone was opened anew because it had fallen silent.
    mended: AtomicI64,
    /// The last error of each kind of stream: said once, not at every try.
    said: [Mutex<String>; 2],
}

#[derive(Clone, Copy)]
enum Kind {
    Mic,
    Way,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl All {
    pub fn new(tell: Sender<Told>) -> All {
        let voice = Voice::new();
        All {
            controls: voice.controls,
            numbers: voice.numbers,
            desk: voice.desk,
            inlet: Arc::new(Garage::new(voice.inlet)),
            outlet: Arc::new(Garage::new(voice.outlet)),
            tap: Mutex::new(None),
            tell,
            mended: AtomicI64::new(i64::MIN / 2),
            said: Default::default(),
        }
    }

    pub fn tell(&self, heard: Heard) {
        let _ = self.tell.send(Told::Heard(heard));
    }

    pub fn tap(&self) -> Option<Tap> {
        lock(&self.tap).clone()
    }

    fn failed(&self, kind: Kind, why: String) {
        let mut said = lock(&self.said[kind as usize]);
        if *said != why {
            let what = match kind {
                Kind::Mic => "microphone",
                Kind::Way => "way out",
            };
            log::say(format_args!("{what}: {why}"));
            *said = why;
        }
    }

    fn mic_failed(&self, e: Error) -> Fault {
        self.failed(Kind::Mic, e.to_string());
        mic_fault(&e)
    }

    fn way_failed(&self, e: Error) -> Error {
        self.failed(Kind::Way, e.to_string());
        e
    }

    /// It runs, with `says`.
    fn runs(&self, kind: Kind, n: u64, says: String, priority: bool, heard: Heard) {
        lock(&self.said[kind as usize]).clear();
        // Nobody hears it any more only when the process ends.
        let _ = self.tell.send(Told::Runs { n, says, priority });
        self.tell(heard);
    }

    /// The end of the voice that belongs to a stream. The one before has a
    /// moment to put it back; one that hangs in a driver never will, and
    /// then only another process helps.
    fn take<T>(&self, garage: &Arc<Garage<T>>, whose: &str) -> Taken<T> {
        garage.take(HANDOVER).unwrap_or_else(|| {
            process::end(
                process::STUCK,
                format_args!("the {whose} before hangs in its driver"),
            )
        })
    }
}

// --- the microphone -------------------------------------------------------------------

/// Opens the microphone and runs the engine on it.
pub fn microphone(sign: &Sign, n: u64, want: Wanted, all: &All) {
    if let Err(fault) = record(sign, n, &want, all) {
        all.tell(Heard::Opened(n, Err(fault)));
    }
}

/// How a stream ended. To be told before it is let go of: with a driver that
/// hangs, that may never come to an end.
fn over(n: u64, opened: bool, fault: Fault) -> Heard {
    match opened {
        true => Heard::Ended(n, fault),
        false => Heard::Opened(n, Err(fault)),
    }
}

pub struct Wanted {
    pub id: String,
    pub raw: bool,
    /// HushMic's own end.
    pub not: Option<String>,
}

/// Fails where there is no stream yet; the end of one it tells itself.
fn record(sign: &Sign, n: u64, want: &Wanted, all: &All) -> Result<(), Fault> {
    let failed = |e| all.mic_failed(e);
    let _com = Com::enter().map_err(failed)?;
    let mic = devices::endpoint(&want.id).map_err(failed)?;
    // SAFETY: a plain call; the string is ours to free.
    let id = unsafe { mic.GetId().map(|p| given_text(p)) }
        .at("IMMDevice::GetId")
        .map_err(failed)?;
    if want.not.as_ref() == Some(&id) {
        return Err(Fault::MicFailed {
            detail: "this is HushMic's own microphone".into(),
        });
    }
    // With some drivers such a microphone opens all the same, and is silent.
    let denied = privacy::denied().is_some();
    let mut stream = Capture::open(&mic, want.raw).map_err(failed)?;
    if sign.is_stop() {
        return Ok(());
    }
    let mut inlet = all.take(&all.inlet, "microphone");
    let pro = ProAudio::enter();
    say_priority(&contract(&pro));
    inlet.begin(now());
    let mut opened = false;
    let done = listen(sign, &mut stream, &mut inlet, denied, all, |says| {
        opened = true;
        let heard = Heard::Opened(n, Ok(()));
        all.runs(Kind::Mic, n, says.into(), pro.is_ok(), heard);
    });
    inlet.end();
    if let Err(fault) = done {
        if opened {
            inlet.lost();
        }
        drop(inlet);
        all.tell(over(n, opened, fault));
    }
    Ok(())
}

/// `runs` is called when the first sound has come.
fn listen(
    sign: &Sign,
    stream: &mut Capture,
    inlet: &mut Inlet<LiveEngine>,
    denied: bool,
    all: &All,
    runs: impl FnOnce(&str),
) -> Result<(), Fault> {
    let failed = |e| all.mic_failed(e);
    stream.start().map_err(failed)?;
    let mut runs = Some(runs);
    let (mut last, mut quiet) = (Instant::now(), Quiet::default());
    let started = last;
    loop {
        sign.beat();
        if sign.wait_for(stream.came(), LOOK) == Woken::Stop {
            return Ok(());
        }
        let came = stream.read(|p| take(inlet, &mut quiet, p));
        if came.map_err(failed)? == 0 {
            if last.elapsed() > if runs.is_none() { DEAD } else { FIRST } {
                return Err(failed(Error {
                    call: "the microphone",
                    code: LATE,
                }));
            }
            continue;
        }
        last = Instant::now();
        inlet.woke();
        while inlet.hop(now()) {
            // What came meanwhile waits behind: from that the engine knows
            // how far behind it is itself.
            stream
                .read(|p| take(inlet, &mut quiet, p))
                .map_err(failed)?;
            sign.beat();
            if sign.is_stop() {
                return Ok(());
            }
        }
        if denied && !quiet.sound && runs.is_some() {
            if started.elapsed() < QUIET_IF_DENIED {
                continue;
            }
            return Err(Fault::MicDenied);
        }
        if let Some(runs) = runs.take() {
            runs(stream.says());
        }
        if quiet.is_denied() {
            return Err(Fault::MicDenied);
        }
        if quiet.needs_another(&all.mended) {
            log::say("microphone: opened anew, nothing but silence for 10 s");
            return Err(Fault::MicFailed {
                detail: "nothing but silence".into(),
            });
        }
    }
}

fn take(inlet: &mut Inlet<LiveEngine>, quiet: &mut Quiet, p: Packet) {
    if p.gap {
        inlet.lost();
    }
    quiet.see(&p);
    inlet.take(p.frames, p.sound, p.heard, now());
}

/// The log says it when it changes, not with every stream.
fn say_priority(line: &str) {
    static SAID: Mutex<String> = Mutex::new(String::new());
    let mut said = lock(&SAID);
    if *said != line {
        hushmic_engine::log::contract_line(line);
        *said = line.into();
    }
}

/// So long a microphone may be silent before the user hears that Windows
/// keeps it from HushMic (when its settings say so).
pub(super) const QUIET_IF_DENIED: Duration = Duration::from_millis(500);
/// Zeros for so long after sound: either the user or the other program
/// behind the microphone wants it, or the driver did not get over the
/// computer's sleep or a change of its settings.
const QUIET_FOR_LONG: usize = 10 * 48_000;
/// Against the latter a new stream helps. More often than this it would only
/// be a gap for the others.
const MEND_AGAIN: i64 = 600 * 10_000_000;

/// Exact zeros, which no microphone hears.
#[derive(Default)]
pub(super) struct Quiet {
    /// So many in a row.
    frames: usize,
    /// The stream had other ones.
    pub(super) sound: bool,
    /// Windows' settings were looked at since.
    looked: bool,
}

impl Quiet {
    pub(super) fn see(&mut self, p: &Packet) {
        if p.sound.is_some_and(|s| s.iter().any(|v| *v != 0.0)) {
            *self = Quiet {
                sound: true,
                ..Quiet::default()
            };
        } else {
            self.frames += p.frames;
        }
    }

    /// Whether it is Windows that makes the silence. Its settings are looked
    /// at once in a silence that lasts.
    pub(super) fn is_denied(&mut self) -> bool {
        let look = self.frames > 48_000 && !self.looked;
        self.looked |= look;
        look && privacy::denied().is_some()
    }

    /// Whether another stream may end it. `mended`: when one was opened for
    /// that reason last.
    fn needs_another(&self, mended: &AtomicI64) -> bool {
        let long = self.sound && self.frames > QUIET_FOR_LONG;
        let need = long && now() - mended.load(Relaxed) > MEND_AGAIN;
        if need {
            mended.store(now(), Relaxed);
        }
        need
    }
}

// --- the way out ------------------------------------------------------------------------

/// Plays into the cable. `before`: streams that are on their way out of it.
pub fn cable(sign: &Sign, n: u64, play: &str, alone: bool, before: &[Worker], all: &All) {
    // As long as one of them has the cable alone, no other can have it.
    wait_for_all(before);
    if let Err(e) = play_into(sign, n, play, alone, all) {
        all.tell(Heard::Opened(n, Err(cable_fault(&e))));
    }
}

fn wait_for_all(before: &[Worker]) {
    let until = Instant::now() + HANDOVER;
    for w in before {
        w.over_within(until.saturating_duration_since(Instant::now()));
    }
}

/// As [`record`].
fn play_into(sign: &Sign, n: u64, cable: &str, alone: bool, all: &All) -> Result<(), Error> {
    let failed = |e| all.way_failed(e);
    let _com = Com::enter().map_err(failed)?;
    let cable = devices::output(cable).map_err(failed)?;
    let stream = if alone {
        Render::alone(&cable)
    } else {
        Render::beside(&cable)
    };
    let mut stream = stream.map_err(failed)?;
    if sign.is_stop() {
        return Ok(());
    }
    let outlet = all.take(&all.outlet, "way out");
    let pro = ProAudio::enter();
    let mut opened = false;
    let done = play(sign, &mut stream, outlet, all, |says| {
        opened = true;
        let heard = Heard::Opened(n, Ok(()));
        all.runs(Kind::Way, n, says, pro.is_ok(), heard);
    });
    if let Err(e) = done {
        all.tell(over(n, opened, cable_fault(&e)));
    }
    Ok(())
}

/// `runs` is called when the cable has asked for sound.
fn play(
    sign: &Sign,
    stream: &mut Render,
    mut outlet: Taken<Outlet>,
    all: &All,
    runs: impl FnOnce(String),
) -> Result<(), Error> {
    let failed = |e| all.way_failed(e);
    outlet.begin();
    stream.silence().map_err(failed)?;
    stream.start().map_err(failed)?;

    let mut runs = Some(runs);
    let mut last = Instant::now();
    loop {
        sign.beat();
        match sign.wait_for(stream.wants(), LOOK) {
            Woken::Stop => {
                // The USB microphone may be waiting for it.
                drop(outlet);
                return stream.flush().map_err(failed);
            }
            Woken::Event if runs.is_none() && stream.is_alone() && last.elapsed() > STOOD_STILL => {
                stream.stop().map_err(failed)?;
                let late = last.elapsed();
                let ms = late.as_millis();
                log::say(format_args!("way out: everything stood still for {ms} ms"));
                let [more, most] = EMPTY;
                // Told to end meanwhile, it hears of it in the next round.
                sign.rest((late + more).min(most));
                outlet.go_on();
                stream.silence().map_err(failed)?;
                stream.start().map_err(failed)?;
                last = Instant::now();
            }
            Woken::Event => {
                let mut fill = |out: &mut [f32]| outlet.fill(out, now());
                stream.fill(&mut fill).map_err(failed)?;
                if let Some(runs) = runs.take() {
                    runs(stream.says());
                }
                // Telling that may take a while, and is no standstill.
                last = Instant::now();
            }
            Woken::Late => {
                // Fails when the device has gone.
                stream.waiting().map_err(failed)?;
                if last.elapsed() > if runs.is_none() { DEAD } else { FIRST } {
                    return Err(failed(Error {
                        call: "the cable",
                        code: LATE,
                    }));
                }
            }
        }
    }
}

/// How often the USB microphone is asked whether it is still there, and
/// whether it is switched on.
const ALIVE: Duration = Duration::from_secs(2);

/// Plugs in the USB microphone and keeps it. `before`: the one before, which
/// is being unplugged.
pub fn usb(sign: &Sign, n: u64, before: &[Worker], all: &Arc<All>) {
    wait_for_all(before);
    let source = Speech {
        n,
        all: Arc::clone(all),
        outlet: None,
        sound: vec![0.0; 480],
    };
    let mic = match Mic::plug(Box::new(source)) {
        Ok(mic) => mic,
        Err(e) => {
            all.failed(Kind::Way, e.to_string());
            return all.tell(Heard::Found(n, Err(usb_fault(e))));
        }
    };
    if sign.is_stop() {
        return;
    }
    let (id, name) = mic.endpoint();
    let way = flow::Way {
        play: String::new(),
        record: id.into(),
        microphone: name.into(),
    };
    let mut off = false;
    let mut look = || {
        if let Some(now) = is_off(id).filter(|now| *now != off) {
            off = now;
            log::say(match off {
                true => "way out: the USB microphone is switched off in Windows",
                false => "way out: the USB microphone is switched on again",
            });
            all.tell(Heard::Switched(n, !off));
        }
    };
    // First of all: one that is off is not ready.
    look();
    // Its thread takes care of the priority itself.
    all.runs(Kind::Way, n, "usb".into(), true, Heard::Found(n, Ok(way)));
    while !sign.rest(ALIVE) {
        sign.beat();
        if !mic.alive() {
            let detail = "the USB microphone was unplugged".to_string();
            all.failed(Kind::Way, detail.clone());
            return all.tell(Heard::Ended(n, Fault::OutputFailed { detail }));
        }
        look();
    }
}

/// Whether the user switched that microphone off in Windows' sound settings.
/// None: Windows does not say just now. One that is off is not in the tree
/// of devices, and none is while Windows' sound services are stopped. So
/// they are asked only about one that is missing there: they may hang, and
/// this thread with them.
fn is_off(endpoint: &str) -> Option<bool> {
    let there = Node::endpoint(endpoint).and_then(Node::status);
    match there {
        Some(_) => Some(false),
        None => devices::is_off(endpoint).then_some(true),
    }
}

fn usb_fault(e: hushmic_usbmic::Error) -> Fault {
    use hushmic_usbmic::Error;
    match e {
        Error::NoDriver => Fault::UsbMissing,
        Error::Restart => Fault::UsbRestart,
        e => Fault::OutputFailed {
            detail: e.to_string(),
        },
    }
}

/// What the USB microphone hears.
struct Speech {
    n: u64,
    all: Arc<All>,
    /// While a program records it.
    outlet: Option<Taken<Outlet>>,
    sound: Vec<f32>,
}

impl Source for Speech {
    fn listened(&mut self, on: bool) {
        self.outlet = None;
        self.all.tell(Heard::Listened(self.n, on));
    }

    fn fill(&mut self, out: &mut [i16]) {
        if self.outlet.is_none() {
            // The cable may still have it for a moment.
            self.outlet = self.all.outlet.try_take();
            if let Some(outlet) = &mut self.outlet {
                outlet.begin();
            }
        }
        let Some(outlet) = &mut self.outlet else {
            return out.fill(0);
        };
        let length = self.sound.len();
        for out in out.chunks_mut(length) {
            let sound = &mut self.sound[..out.len()];
            outlet.fill(sound, now());
            for (o, v) in out.iter_mut().zip(sound) {
                *o = (v.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
            }
        }
    }
}

// --- the engine --------------------------------------------------------------------------

/// How the window's Mic check gets at the engine that runs.
#[derive(Clone)]
pub struct Tap {
    pub slot: Arc<TapSlot>,
    pub request: PathBuf,
    pub instance: u64,
}

/// Builds the engines that are asked for, one after the other, until nobody
/// can ask any more.
pub fn build(orders: Receiver<(u64, flow::Engine)>, all: &All) {
    // What the view of the one that runs is called.
    let mut meter: Option<Option<PathBuf>> = None;
    while let Ok(order) = orders.recv() {
        let (n, want) = orders.try_iter().last().unwrap_or(order);
        let mut cfg = EngineConfig::new(&want.model);
        cfg.fallback_model = want.light;
        cfg.voice_hold = want.voice_hold;
        let engine = match init_engine(&cfg) {
            Ok(engine) => engine,
            Err(e) => {
                log::say(format_args!("engine: {e}"));
                let fault = match e {
                    LoadError::Processor(_) => Fault::Processor,
                    e => Fault::Engine {
                        detail: e.to_string(),
                    },
                };
                all.tell(Heard::Opened(n, Err(fault)));
                continue;
            }
        };
        if meter.as_ref() == Some(&want.meter) {
            all.desk.engine(engine);
        } else {
            let view = want.meter.as_deref().and_then(view);
            *lock(&all.tap) = view.as_ref().zip(want.meter.as_deref()).map(tap_of);
            all.desk.pump(HopPump::new(engine, view));
            meter = Some(want.meter);
        }
        all.inlet.visit(|inlet| inlet.renew());
        all.tell(Heard::Opened(n, Ok(())));
        // The one that ran comes back within a hop, and is dropped here.
        for _ in 0..50 {
            if all.desk.clear() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn view(meter: &Path) -> Option<EngineView> {
    let view = EngineView::create(meter);
    view.map_err(|e| {
        let line = format!("meter: not available ({}: {e})", meter.display());
        hushmic_engine::log::contract_line(&line);
    })
    .ok()
}

fn tap_of((view, meter): (&EngineView, &Path)) -> Tap {
    Tap {
        slot: Arc::clone(view.tap_slot()),
        request: tap::request_path(meter),
        instance: view.instance(),
    }
}

// --- where the cable is ---------------------------------------------------------------------

pub fn look(n: u64, all: &All) {
    let facts = devices::facts();
    let found = match facts.cable() {
        _ if !facts.service => Err(Fault::AudioService),
        (Installed::Yes { .. }, Some(cable)) => Ok(flow::Way {
            play: cable.play,
            record: cable.record,
            microphone: cable.microphone,
        }),
        (Installed::Old { version: found }, _) => Err(Fault::CableOld { found }),
        _ => Err(Fault::CableMissing),
    };
    all.tell(Heard::Found(n, found));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(sound: Option<&[f32]>) -> Packet<'_> {
        Packet {
            frames: 480,
            sound,
            heard: None,
            gap: false,
        }
    }

    /// A microphone that falls silent after sound is opened anew, once.
    #[test]
    fn silence_that_never_ends() {
        let mended = AtomicI64::new(i64::MIN / 2);
        let mut quiet = Quiet::default();
        let silent = |quiet: &mut Quiet, seconds: usize| {
            (0..seconds * 100).any(|k| {
                quiet.see(&packet((k % 2 == 0).then_some(&[0.0; 480])));
                quiet.needs_another(&mended)
            })
        };
        assert!(!silent(&mut quiet, 60), "it never had sound");
        quiet.see(&packet(Some(&[0.0, 1e-6])));
        assert!(!silent(&mut quiet, 10));
        assert!(silent(&mut quiet, 1));
        // The next one, silent again.
        let mut quiet = Quiet::default();
        quiet.see(&packet(Some(&[0.5])));
        assert!(!silent(&mut quiet, 60), "that was not it");
    }

    #[test]
    fn what_the_usb_microphone_can_say() {
        use hushmic_usbmic::Error;
        assert_eq!(usb_fault(Error::NoDriver), Fault::UsbMissing);
        assert_eq!(usb_fault(Error::Restart), Fault::UsbRestart);
        let detail = "usbip-win2 1.0 is not a version HushMic knows".into();
        let fault = usb_fault(Error::Version("1.0".into()));
        assert_eq!(fault, Fault::OutputFailed { detail });
    }
}
