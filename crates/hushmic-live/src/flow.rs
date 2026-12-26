// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! When to run and what to do next: the rules of the sound process, without
//! its threads, its clock and Windows. What happened goes in ([`Heard`]),
//! what is to be done comes out ([`Do`]).
//!
//! Everything that is opened may fail, end by itself or answer late. So
//! nothing is done step by step: after every message [`Flow::settle`]
//! compares what there is with what there should be, and orders the
//! difference. Every order has a number, and an answer to one that was taken
//! back meanwhile is none.

use crate::proto::{Event, Fault, Order, Output, Settings, Shared, User};
use std::mem::discriminant;
use std::path::PathBuf;

/// Milliseconds on a clock that never goes back.
pub type Time = u64;

/// Programs close microphones and open them again all the time: after the
/// last listener left, everything stays open for so long.
const LINGER: Time = 10_000;
/// Something that is gone for less than this is no fault: devices vanish for
/// a moment when Windows switches them over.
const SURE: Time = 1_000;
/// The next try where another program or the user has to do something first.
const AGAIN: Time = 2_000;
/// The pauses between tries that fail one after the other. The third try
/// comes shortly before [`SURE`] is over: what is told was just seen.
const PAUSES: [Time; 7] = [300, 600, 1_000, 2_000, 4_000, 8_000, 10_000];
/// What ran for so long was well, and is opened again at once when it ends:
/// whoever looks around in Windows' sound settings ends a microphone's
/// streams with every click.
const WELL: Time = 1_000;
/// Where HushMic had the cable alone and that ended sooner, it shares it.
const STEADY: Time = 10_000;
/// Every change in Windows' list of devices is a reason to try again, but a
/// try can cause such a change itself.
const BREATH: Time = 500;
/// How often the numbers for `--doctor` are sent while sound flows.
const STATS: Time = 10_000;

/// Where the cleaned voice goes, and what others see of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Way {
    /// The endpoint HushMic plays into. Empty for the USB microphone, which
    /// has none.
    pub play: String,
    /// The endpoint other programs record.
    pub record: String,
    /// The name they list it by.
    pub microphone: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Engine {
    pub model: PathBuf,
    pub light: Option<PathBuf>,
    pub voice_hold: bool,
    pub meter: Option<PathBuf>,
}

/// Whose users a watch tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    /// Those who record HushMic's microphone.
    Listeners,
    /// Those who play into the cable.
    Players,
    /// Those who record the real microphone.
    Direct,
}

/// Something that takes time and may fail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Open {
    /// Build an engine; the one that runs goes on until the new one takes
    /// over.
    Engine(Engine),
    /// Look where the cable's ends are.
    Look,
    /// Tell who uses an endpoint, now and on every change.
    Watch(Who, String),
    /// The microphone. `not`: HushMic's own end, whatever `id` turns out to
    /// be.
    Mic {
        id: String,
        raw: bool,
        not: Option<String>,
    },
    Cable {
        play: String,
        exclusive: bool,
    },
    /// Plug in the USB microphone.
    Usb,
}

/// What can be closed again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Mic,
    Cable,
    Usb,
    Watch(Who),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Answered by [`Heard::Opened`] or [`Heard::Found`] with this number.
    Open(u64, Open),
    /// Also while it is still being opened.
    Close(Part),
    Say(Event),
    /// Say how the sound flows.
    Stats,
    /// Close everything and leave.
    End,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    Order(Order),
    /// Windows' list of sound devices changed, or its sound service came or
    /// went.
    Devices {
        service: bool,
    },
    /// What was ordered is open (a stream: its device asked for sound, or
    /// brought the first), or cannot be had.
    Opened(u64, Result<(), Fault>),
    /// The answer to [`Open::Look`] and [`Open::Usb`].
    Found(u64, Result<Way, Fault>),
    /// It ended by itself.
    Ended(u64, Fault),
    /// From a watch. `ours`: one of HushMic's own processes, too.
    Users {
        n: u64,
        others: Vec<User>,
        ours: bool,
    },
    /// Windows takes the USB microphone's sound, or does no more.
    Listened(u64, bool),
    /// The user switched the USB microphone on in Windows' sound settings,
    /// or off. It stays plugged in. One that is off from the start: this
    /// comes before it is found.
    Switched(u64, bool),
}

/// One thing that is opened, may fail or end, and is tried again.
struct Thing<W> {
    n: u64,
    state: State<W>,
    /// Tries that failed one after the other, and ends of what was open.
    failed: usize,
    /// It was open since it is wanted.
    ran: bool,
    /// What is wrong, and since when it is not well.
    fault: Option<(Fault, Time)>,
    /// The last try.
    tried: Time,
}

enum State<W> {
    Closed,
    Opening(W),
    Open(W, Time),
    /// The next try.
    Waiting(W, Time),
}

struct Change {
    close: bool,
    open: Option<u64>,
}

impl<W: PartialEq> Thing<W> {
    fn new() -> Thing<W> {
        Thing {
            n: 0,
            state: State::Closed,
            failed: 0,
            ran: false,
            fault: None,
            tried: 0,
        }
    }

    /// What there should be, against what there is.
    fn be(&mut self, want: Option<W>, now: Time, orders: &mut u64) -> Change {
        let (same, due) = match (&self.state, &want) {
            (State::Closed, None) => (true, false),
            (State::Opening(w) | State::Open(w, _), Some(want)) => (w == want, false),
            (State::Waiting(w, at), Some(want)) => (w == want, now >= *at),
            _ => (false, false),
        };
        if same && !due {
            return Change {
                close: false,
                open: None,
            };
        }
        if !same {
            self.failed = 0;
            self.ran = false;
            self.fault = None;
        }
        let close = matches!(self.state, State::Opening(_) | State::Open(..));
        let open = want.is_some().then(|| {
            *orders += 1;
            *orders
        });
        self.n = open.unwrap_or(0);
        self.tried = now;
        self.state = want.map_or(State::Closed, State::Opening);
        Change { close, open }
    }

    fn is_open(&self) -> bool {
        matches!(self.state, State::Open(..))
    }

    fn wrong(&self) -> Option<(Fault, Time)> {
        let trying = matches!(self.state, State::Opening(_));
        wrong(&self.fault, trying.then_some(self.tried))
    }

    fn is_wanted(&self) -> bool {
        !matches!(self.state, State::Closed)
    }

    fn opened(&mut self, now: Time) {
        self.state = match std::mem::replace(&mut self.state, State::Closed) {
            State::Opening(w) => State::Open(w, now),
            other => other,
        };
        self.fault = None;
    }

    /// It could not be opened, or ended.
    fn broke(&mut self, fault: Fault, now: Time) {
        let since = self.fault.take().map_or(now, |(_, since)| since);
        self.state = match std::mem::replace(&mut self.state, State::Closed) {
            State::Open(w, from) => {
                self.ran = true;
                if now >= from + WELL {
                    self.failed = 0;
                }
                let pause = match self.failed {
                    0 => 0,
                    k => PAUSES[(k - 1).min(PAUSES.len() - 1)],
                };
                State::Waiting(w, now + pause)
            }
            State::Opening(w) | State::Waiting(w, _) => {
                // The try that came at once has no pause of its own.
                let failed = self.failed.saturating_sub(self.ran.into());
                State::Waiting(w, now + pause(&fault, failed))
            }
            State::Closed => State::Closed,
        };
        self.failed += 1;
        self.fault = Some((fault, since));
    }

    /// Something changed: do not wait any longer. `anew`: what failed before
    /// says nothing about the next try.
    fn hurry(&mut self, now: Time, anew: bool) {
        if let State::Waiting(_, at) = &mut self.state {
            let soon = if anew {
                now
            } else {
                now.max(self.tried + BREATH)
            };
            *at = soon.min(*at);
        }
        if anew {
            self.failed = 0;
        }
    }
}

/// How long to wait after a try that failed, the `failed`th after the first.
fn pause(fault: &Fault, failed: usize) -> Time {
    match fault {
        Fault::MicDenied | Fault::MicBusy { .. } => AGAIN,
        Fault::CableBusy { .. } => PAUSES[(failed + 3).min(PAUSES.len() - 1)],
        // These come back when the user does something, and Windows tells.
        // Should it forget to:
        Fault::CableOld { .. } | Fault::UsbMissing | Fault::UsbRestart => PAUSES[PAUSES.len() - 1],
        // Also what is gone: of a device that was away for a moment only,
        // nobody may tell.
        _ => PAUSES[failed.min(PAUSES.len() - 1)],
    }
}

/// Whether a fault can pass within a moment by itself.
fn may_pass(fault: &Fault) -> bool {
    !matches!(
        fault,
        Fault::MicDenied
            | Fault::CableOld { .. }
            | Fault::UsbMissing
            | Fault::UsbRestart
            | Fault::UsbOff
            | Fault::Processor
            | Fault::Engine { .. }
    )
}

/// Somebody is there, or was a moment ago.
#[derive(Default)]
struct Linger {
    there: bool,
    until: Time,
}

impl Linger {
    fn see(&mut self, there: bool, now: Time) -> bool {
        if self.there && !there {
            self.until = now + LINGER;
        }
        self.there = there;
        there || now < self.until
    }
}

/// The microphone as it is wanted.
#[derive(Clone, PartialEq)]
struct Mic {
    id: String,
    raw: bool,
}

/// The cable as it is wanted: into which endpoint, and whether the settings
/// leave it to others too.
#[derive(Clone, PartialEq)]
struct Cable {
    play: String,
    shared: bool,
}

/// Where the cable is. The last answer counts until the next one.
#[derive(Default)]
struct Look {
    n: u64,
    /// When it was asked for, if there is no answer yet.
    asked: Option<Time>,
    /// Something changed since it was asked for.
    again: bool,
    found: Option<Way>,
    fault: Option<(Fault, Time)>,
    failed: usize,
    next: Option<Time>,
}

/// The engine that runs, and the one that was ordered last.
#[derive(Default)]
struct Build {
    n: u64,
    ordered: Option<Engine>,
    building: bool,
    runs: bool,
    fault: Option<(Fault, Time)>,
}

/// Windows' sound service.
enum Service {
    Up,
    /// It does not answer: try again then.
    Down {
        since: Time,
        until: Time,
    },
    /// It may be back: the first thing that opens proves it.
    Trying {
        since: Time,
    },
}

/// What was said last.
#[derive(Default)]
struct Said {
    ready: Option<String>,
    using: Vec<User>,
    direct: Vec<User>,
    mic: Option<String>,
    shared: Option<Shared>,
    fault: Option<Fault>,
    /// What was open at the last numbers, and when they went out.
    open: Option<(u64, u64, u64)>,
    stats: Time,
}

pub struct Flow {
    settings: Option<Settings>,
    ended: bool,
    /// Orders given so far.
    orders: u64,
    engine: Build,
    service: Service,
    service_failed: usize,
    look: Look,
    usb: Thing<()>,
    /// Where the plugged microphone is, whether Windows takes its sound, and
    /// since when it is switched off.
    plugged: Option<Way>,
    listened: bool,
    off: Option<Time>,
    listeners: Thing<String>,
    /// Who records HushMic, and whether one of our own processes does.
    using: (Vec<User>, bool),
    players: Thing<String>,
    /// None: the watch has not said yet.
    playing: Option<Vec<User>>,
    direct: Thing<String>,
    recording: Vec<User>,
    cable: Thing<Cable>,
    /// Why the cable's stream leaves it to others too. None: it was asked
    /// for HushMic alone.
    shared: Option<Shared>,
    /// Windows did not give the cable to HushMic alone. Asked again when the
    /// next listener comes.
    refused: bool,
    mic: Thing<Mic>,
    /// There is no microphone that could be opened, for this reason.
    no_mic: Option<(Fault, Time)>,
    /// Programs that record HushMic; and they or our own window.
    programs: Linger,
    anybody: Linger,
    said: Said,
    wake: Option<Time>,
}

impl Default for Flow {
    fn default() -> Flow {
        Flow::new()
    }
}

impl Flow {
    pub fn new() -> Flow {
        Flow {
            settings: None,
            ended: false,
            orders: 0,
            engine: Build::default(),
            service: Service::Up,
            service_failed: 0,
            look: Look::default(),
            usb: Thing::new(),
            plugged: None,
            listened: false,
            off: None,
            listeners: Thing::new(),
            using: Default::default(),
            players: Thing::new(),
            playing: None,
            direct: Thing::new(),
            recording: Vec::new(),
            cable: Thing::new(),
            shared: None,
            refused: false,
            mic: Thing::new(),
            no_mic: None,
            programs: Linger::default(),
            anybody: Linger::default(),
            said: Said::default(),
            wake: None,
        }
    }

    /// Something happened (none: it is [`Flow::wake`]'s time). Returns what
    /// to do, in this order.
    pub fn step(&mut self, heard: Option<Heard>, now: Time) -> Vec<Do> {
        let mut todo = Vec::new();
        if self.ended {
            return todo;
        }
        match heard {
            Some(Heard::Order(Order::Quit)) => {
                self.ended = true;
                self.wake = None;
                todo.push(Do::End);
                return todo;
            }
            Some(Heard::Order(Order::Ping { n })) => todo.push(Do::Say(Event::Pong { n })),
            Some(heard) => self.hear(heard, now),
            None => {}
        }
        self.settle(now, &mut todo);
        todo
    }

    /// When to call [`Flow::step`] at the latest. None: only when something
    /// happens.
    pub fn wake(&self) -> Option<Time> {
        self.wake
    }

    fn hear(&mut self, heard: Heard, now: Time) {
        match heard {
            Heard::Order(Order::Set(settings)) => {
                if self.settings.as_ref().map(|s| s.cable_shared) != Some(settings.cable_shared) {
                    self.refused = false;
                }
                // The app forgets the microphone's name with such an order. It
                // has to hear it again, also when the user takes the change
                // back before the other way out is there.
                if self.settings.as_ref().map(|s| s.output) != Some(settings.output) {
                    self.said.ready = None;
                }
                self.settings = Some(settings);
            }
            Heard::Order(Order::Retry) => {
                self.hurry(now, true);
                if let Service::Down { since, .. } = self.service {
                    self.service = Service::Trying { since };
                }
                if matches!(self.engine.fault, Some((Fault::Engine { .. }, _))) {
                    self.engine.ordered = None;
                }
            }
            Heard::Order(Order::Ping { .. } | Order::Quit) => {}
            Heard::Devices { service: true } => {
                self.hurry(now, false);
                if let Service::Down { since, .. } = self.service {
                    self.service = Service::Trying { since };
                }
            }
            Heard::Devices { service: false } => self.service_gone(now),
            Heard::Opened(n, Ok(())) => self.opened(n, now),
            Heard::Found(n, Ok(way)) => self.found(n, way, now),
            Heard::Opened(n, Err(fault)) | Heard::Found(n, Err(fault)) => {
                self.not_opened(n, fault, now)
            }
            Heard::Ended(n, fault) => self.ended(n, fault, now),
            Heard::Users { n, others, ours } => {
                if n == self.listeners.n {
                    self.using = (others, ours);
                } else if n == self.players.n {
                    self.playing = Some(others);
                } else if n == self.direct.n {
                    self.recording = others;
                }
            }
            Heard::Listened(n, listened) => {
                if n == self.usb.n {
                    self.listened = listened;
                }
            }
            Heard::Switched(n, on) => {
                if n == self.usb.n {
                    self.off = (!on).then_some(now);
                }
            }
        }
    }

    /// The USB microphone is gone, or another one comes.
    fn unplugged(&mut self) {
        self.plugged = None;
        self.listened = false;
        self.off = None;
    }

    fn hurry(&mut self, now: Time, anew: bool) {
        self.look.again = true;
        self.usb.hurry(now, anew);
        self.listeners.hurry(now, anew);
        self.players.hurry(now, anew);
        self.direct.hurry(now, anew);
        self.cable.hurry(now, anew);
        self.mic.hurry(now, anew);
    }

    fn found(&mut self, n: u64, way: Way, now: Time) {
        if n == self.usb.n {
            // Its driver does not need the service: no sign that it is back.
            self.usb.opened(now);
            self.plugged = Some(way);
        } else if n == self.look.n && self.look.asked.is_some() {
            self.look = Look {
                again: self.look.again,
                found: Some(way),
                ..Look::default()
            };
            self.service_answers();
        }
    }

    fn opened(&mut self, n: u64, now: Time) {
        if n == self.engine.n {
            self.engine.building = false;
            self.engine.runs = true;
            self.engine.fault = None;
            return;
        }
        // A watch goes on without the service, and says nothing about it.
        if n == self.listeners.n {
            self.listeners.opened(now);
        } else if n == self.players.n {
            self.players.opened(now);
        } else if n == self.direct.n {
            self.direct.opened(now);
        } else if n == self.cable.n {
            self.cable.opened(now);
            self.service_answers();
        } else if n == self.mic.n {
            self.mic.opened(now);
            self.service_answers();
        }
    }

    fn service_answers(&mut self) {
        self.service = Service::Up;
        self.service_failed = 0;
    }

    fn not_opened(&mut self, n: u64, fault: Fault, now: Time) {
        if n == self.engine.n {
            self.engine.building = false;
            self.engine.fault = Some((fault, now));
        } else if n == self.look.n && self.look.asked.is_some() {
            self.look.asked = None;
            if fault == Fault::AudioService {
                let flows = self.mic.is_open() || self.cable.is_open();
                if flows && self.look.found.is_some() {
                    // It is slow and not gone: the streams of a call would
                    // say so. What was found before counts.
                    self.look.next = Some(now + PAUSES[PAUSES.len() - 1]);
                    return;
                }
                return self.service_gone(now);
            }
            if self.settings.as_ref().map(|s| s.output) == Some(Output::UsbMic) {
                // It was about the service alone, and that answers.
                return self.service_answers();
            }
            let look = &mut self.look;
            let since = look.fault.take().map_or(now, |(_, since)| since);
            look.next = Some(now + pause(&fault, look.failed));
            look.failed += 1;
            look.found = None;
            look.fault = Some((fault, since));
        } else if n == self.cable.n && self.shared.is_none() && !gone(&fault) {
            // To share it with others is better than nothing.
            self.refused = true;
            self.cable.state = State::Closed;
        } else {
            self.broke(n, fault, now);
        }
    }

    fn ended(&mut self, n: u64, fault: Fault, now: Time) {
        if n == self.cable.n && self.shared.is_none() && !gone(&fault) {
            if let State::Open(_, from) = self.cable.state {
                self.refused |= now < from + STEADY;
            }
        }
        self.broke(n, fault, now);
    }

    fn broke(&mut self, n: u64, fault: Fault, now: Time) {
        if fault == Fault::AudioService && self.knows(n) {
            return self.service_gone(now);
        }
        if n == self.usb.n {
            self.usb.broke(fault, now);
            self.unplugged();
        } else if n == self.listeners.n {
            self.listeners.broke(fault, now);
            self.using = Default::default();
        } else if n == self.players.n {
            self.players.broke(fault, now);
            self.playing = None;
        } else if n == self.direct.n {
            self.direct.broke(fault, now);
            self.recording.clear();
        } else if n == self.cable.n {
            self.cable.broke(fault, now);
        } else if n == self.mic.n {
            self.mic.broke(fault, now);
        }
    }

    fn knows(&self, n: u64) -> bool {
        [
            self.usb.n,
            self.listeners.n,
            self.players.n,
            self.direct.n,
            self.cable.n,
            self.mic.n,
        ]
        .contains(&n)
    }

    /// Windows' sound service does not answer. Everything that hangs on it
    /// is dead, whether it said so or not.
    fn service_gone(&mut self, now: Time) {
        let since = match self.service {
            Service::Up => now,
            // Several things find out one after the other.
            Service::Down { .. } => return,
            Service::Trying { since } => since,
        };
        let pause = PAUSES[(self.service_failed + 1).min(PAUSES.len() - 1)];
        self.service_failed += 1;
        self.service = Service::Down {
            since,
            until: now + pause,
        };
    }

    /// Orders what is missing and closes what is too much.
    fn settle(&mut self, now: Time, todo: &mut Vec<Do>) {
        self.wake = None;
        let Some(s) = self.settings.clone() else {
            return;
        };
        self.build(&s, todo);
        if let Service::Down { since, until } = self.service {
            if now >= until {
                self.service = Service::Trying { since };
            }
        }
        let service = !matches!(self.service, Service::Down { .. });
        let usb = s.output == Output::UsbMic;

        // The USB microphone needs no look; whether the service is back shows
        // there best.
        let trying = matches!(self.service, Service::Trying { .. });
        self.look_for_cable(service && (!usb || trying), now, todo);
        let plug = self.usb.be(usb.then_some(()), now, &mut self.orders);
        if plug.close {
            todo.push(Do::Close(Part::Usb));
        }
        if plug.close || plug.open.is_some() {
            self.unplugged();
        }
        if let Some(n) = plug.open {
            todo.push(Do::Open(n, Open::Usb));
        }
        let way = if usb { &self.plugged } else { &self.look.found }.clone();

        let record = way.as_ref().map(|w| w.record.clone());
        let play = way.as_ref().map(|w| w.play.clone());
        self.watch(Who::Listeners, record.clone(), service, now, todo);
        let others = play.clone().filter(|_| !usb && !s.cable_shared);
        self.watch(Who::Players, others, service, now, todo);
        let real = s.mic.clone().filter(|_| s.mic != record);
        self.watch(Who::Direct, real, service, now, todo);

        let (others, ours) = (!self.using.0.is_empty(), self.using.1);
        let programs = if usb {
            // Windows does not say here who takes the sound, the watch does.
            self.listened && (others || !ours)
        } else {
            others
        };
        // An engine that cannot run needs no microphone.
        let engine = self.engine.runs || self.engine.building;
        let to_programs = self.programs.see(programs, now) && engine && service;
        let to_anybody = self.anybody.see(programs || s.listen, now) && engine && service;

        let cable = play.filter(|_| to_programs && !usb).map(|play| Cable {
            play,
            shared: s.cable_shared,
        });
        self.play_into_cable(cable, now, todo);
        self.open_mic(&s, to_anybody, record, now, todo);

        if matches!(self.service, Service::Trying { .. }) && !self.tries() {
            self.service_answers(); // nothing is left that says otherwise
        }
        self.report(&s, way, now, todo);
        self.wake = self.next(now);
    }

    fn build(&mut self, s: &Settings, todo: &mut Vec<Do>) {
        let want = Engine {
            model: s.model.clone(),
            light: s.light.clone(),
            voice_hold: s.voice_hold,
            meter: s.meter.clone(),
        };
        if self.engine.ordered.as_ref() != Some(&want) {
            self.orders += 1;
            self.engine.n = self.orders;
            self.engine.building = true;
            self.engine.ordered = Some(want.clone());
            todo.push(Do::Open(self.orders, Open::Engine(want)));
        }
    }

    fn look_for_cable(&mut self, wanted: bool, now: Time, todo: &mut Vec<Do>) {
        let look = &mut self.look;
        if !wanted {
            *look = Look::default();
            return;
        }
        let first = look.found.is_none() && look.fault.is_none();
        let due = look.next.is_some_and(|at| now >= at);
        if look.asked.is_none() && (first || due || look.again) {
            self.orders += 1;
            look.n = self.orders;
            look.asked = Some(now);
            look.again = false;
            look.next = None;
            todo.push(Do::Open(look.n, Open::Look));
        }
    }

    fn watch(
        &mut self,
        who: Who,
        endpoint: Option<String>,
        service: bool,
        now: Time,
        todo: &mut Vec<Do>,
    ) {
        let thing = match who {
            Who::Listeners => &mut self.listeners,
            Who::Players => &mut self.players,
            Who::Direct => &mut self.direct,
        };
        let endpoint = endpoint.filter(|_| service);
        let change = thing.be(endpoint.clone(), now, &mut self.orders);
        if change.close {
            todo.push(Do::Close(Part::Watch(who)));
            match who {
                Who::Listeners => self.using = Default::default(),
                Who::Players => self.playing = None,
                Who::Direct => self.recording.clear(),
            }
        }
        if let Some((n, endpoint)) = change.open.zip(endpoint) {
            todo.push(Do::Open(n, Open::Watch(who, endpoint)));
        }
    }

    fn play_into_cable(&mut self, want: Option<Cable>, now: Time, todo: &mut Vec<Do>) {
        if want.is_none() {
            self.refused = false;
        }
        // Who plays there would be silenced if HushMic took it alone. That
        // is known in a moment, or it is not to be known.
        let known = self.playing.is_some()
            || want.as_ref().is_none_or(|w| w.shared)
            || matches!(self.players.state, State::Waiting(..))
            || now >= self.players.tried + BREATH;
        if !known {
            return; // what is open stays as it is until then
        }
        let why = want.as_ref().and_then(|w| match self.playing.as_deref() {
            _ if w.shared => Some(Shared::Asked),
            Some([other, ..]) => Some(Shared::With { by: named(other) }),
            _ => self.refused.then_some(Shared::Refused),
        });
        if let (State::Opening(c) | State::Open(c, _), Some(w)) = (&mut self.cable.state, &want) {
            if c.play == w.play && self.shared.is_some() && why.is_some() {
                // Open to others already, and it is to stay so: nobody's
                // stream has to end because the reason is another one.
                *c = w.clone();
                self.shared = why;
                return;
            }
        }
        let change = self.cable.be(want.clone(), now, &mut self.orders);
        if change.close {
            todo.push(Do::Close(Part::Cable));
        }
        if let Some((n, want)) = change.open.zip(want) {
            self.shared = why;
            todo.push(Do::Open(
                n,
                Open::Cable {
                    play: want.play,
                    exclusive: self.shared.is_none(),
                },
            ));
        }
    }

    fn open_mic(
        &mut self,
        s: &Settings,
        wanted: bool,
        own: Option<String>,
        now: Time,
        todo: &mut Vec<Do>,
    ) {
        // Whatever the settings or Windows' default say: what HushMic plays
        // never comes back in.
        let feedback = s.mic.is_some() && s.mic == own;
        let want = s
            .mic
            .clone()
            .filter(|_| wanted && !feedback)
            .map(|id| Mic { id, raw: s.raw });
        self.no_mic = (wanted && want.is_none()).then(|| {
            let fault = if feedback {
                Fault::MicFailed {
                    detail: "this is HushMic's own microphone".into(),
                }
            } else {
                Fault::MicGone
            };
            (fault, self.no_mic.take().map_or(now, |(_, since)| since))
        });
        let change = self.mic.be(want.clone(), now, &mut self.orders);
        if change.close {
            todo.push(Do::Close(Part::Mic));
        }
        if let Some((n, want)) = change.open.zip(want) {
            todo.push(Do::Open(
                n,
                Open::Mic {
                    id: want.id,
                    raw: want.raw,
                    not: own,
                },
            ));
        }
    }

    /// Whether an answer is still to come that shows if the service is back.
    fn tries(&self) -> bool {
        fn opening<W>(t: &Thing<W>) -> bool {
            matches!(t.state, State::Opening(_))
        }
        self.look.asked.is_some() || opening(&self.cable) || opening(&self.mic)
    }

    fn report(&mut self, s: &Settings, way: Option<Way>, now: Time, todo: &mut Vec<Do>) {
        let mic = match (&self.mic.state, self.mic.wrong()) {
            (State::Closed, _) => None,
            (State::Open(mic, _), _) => Some(mic.id.clone()),
            (_, Some((_, certain))) if now >= certain => None,
            _ => self.said.mic.clone(), // in a moment
        };
        if mic != self.said.mic {
            self.said.mic = mic.clone();
            todo.push(Do::Say(Event::Mic { open: mic }));
        }
        let shared = self.shared.clone().filter(|_| self.cable.is_open());
        if shared != self.said.shared {
            self.said.shared = shared.clone();
            todo.push(Do::Say(Event::Shared { why: shared }));
        }
        if self.using.0 != self.said.using {
            let by = self.using.0.clone();
            self.said.using = by.clone();
            todo.push(Do::Say(Event::Using { by }));
        }
        if self.recording != self.said.direct {
            let by = self.recording.clone();
            self.said.direct = by.clone();
            todo.push(Do::Say(Event::Direct { by }));
        }

        // The microphone other programs pick is there, and we see who does.
        let usb = s.output == Output::UsbMic;
        let there = way.is_some() && self.off.is_none() && (self.listeners.is_open() || usb);
        let fault = self.fault(now);
        if fault != self.said.fault {
            self.said.fault = fault.clone();
            todo.push(Do::Say(Event::Fault { fault }));
        }
        if self.said.fault.is_some() && !there {
            self.said.ready = None;
        }
        if let Some(way) = way.filter(|_| there) {
            if self.said.ready.as_ref() != Some(&way.microphone) {
                self.said.ready = Some(way.microphone.clone());
                todo.push(Do::Say(Event::Ready {
                    microphone: way.microphone,
                }));
            }
        }

        let number = |open: bool, n| if open { n } else { 0 };
        let open = (
            number(self.mic.is_open(), self.mic.n),
            number(self.cable.is_open(), self.cable.n),
            number(self.usb.is_open(), self.usb.n),
        );
        let due = self.mic.is_open() && now >= self.said.stats + STATS;
        if self.said.open != Some(open) || due {
            self.said.open = Some(open);
            self.said.stats = now;
            todo.push(Do::Stats);
        }
    }

    /// Everything that is wrong and from when on that is certain, what
    /// matters most first.
    fn faults(&self) -> impl Iterator<Item = (Fault, Time)> {
        let service = match self.service {
            Service::Up => None,
            Service::Down { since, .. } | Service::Trying { since } => {
                Some((Fault::AudioService, since + SURE))
            }
        };
        let who = |users: &[User]| users.first().and_then(named);
        let by = |mut wrong: (Fault, Time)| {
            match &mut wrong.0 {
                Fault::MicBusy { by: by @ None } => *by = who(&self.recording),
                Fault::CableBusy { by: by @ None } => *by = self.playing.as_deref().and_then(who),
                _ => {}
            }
            wrong
        };
        [
            service,
            wrong(&self.engine.fault, None),
            wrong(&self.look.fault, self.look.asked),
            self.usb.wrong(),
            self.off.map(|since| (Fault::UsbOff, since)),
            self.listeners.wrong(),
            self.cable.wrong().map(by),
            self.mic.wrong().map(by),
            wrong(&self.no_mic, None),
        ]
        .into_iter()
        .flatten()
    }

    /// What to tell. What was told stays until it is over.
    fn fault(&self, now: Time) -> Option<Fault> {
        let told = self.said.fault.as_ref().map(discriminant);
        self.faults()
            .find(|(fault, certain)| now >= *certain || told == Some(discriminant(fault)))
            .map(|(fault, _)| fault)
    }

    fn next(&self, now: Time) -> Option<Time> {
        fn waiting<W>(t: &Thing<W>) -> Option<Time> {
            match t.state {
                State::Waiting(_, at) => Some(at),
                _ => None,
            }
        }
        let service = match self.service {
            Service::Down { until, .. } => Some(until),
            _ => None,
        };
        let stats = self.mic.is_open().then_some(self.said.stats + STATS);
        // A fault that passes meanwhile is never told.
        let certain = self.faults().map(|(_, certain)| certain);
        [
            service,
            self.look.next,
            waiting(&self.usb),
            waiting(&self.listeners),
            waiting(&self.players),
            waiting(&self.direct),
            waiting(&self.cable),
            waiting(&self.mic),
            self.players
                .is_wanted()
                .then_some(self.players.tried + BREATH),
            stats,
            Some(self.programs.until),
            Some(self.anybody.until),
        ]
        .into_iter()
        .flatten()
        .chain(certain)
        .filter(|at| *at > now)
        .min()
    }
}

/// What to call it, if Windows says who it is.
fn named(user: &User) -> Option<String> {
    let id = Some(user.id.clone()).filter(|id| !id.is_empty());
    user.name.clone().or(id)
}

/// The device itself is not there, or nothing answers: another way to open
/// it does not help.
fn gone(fault: &Fault) -> bool {
    matches!(fault, Fault::AudioService | Fault::CableMissing)
}

/// What is wrong since then, and from when on that is certain. A try under
/// way shows in a moment whether it still is.
fn wrong(fault: &Option<(Fault, Time)>, tried: Option<Time>) -> Option<(Fault, Time)> {
    let (fault, since) = fault.clone()?;
    let passes = if may_pass(&fault) { SURE } else { 0 };
    let seen = tried.map_or(0, |at| at + BREATH);
    Some((fault, seen.max(since + passes)))
}

#[cfg(test)]
mod tests;
