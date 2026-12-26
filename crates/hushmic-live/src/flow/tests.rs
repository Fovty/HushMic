// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

use super::*;
use crate::proto::Mode;
use std::collections::VecDeque;

const MIC: &str = "{mic}";
const CABLE: &str = "CABLE Output (VB-Audio Virtual Cable)";

/// A computer as the orders find it, and what they made of it.
struct Computer {
    flow: Flow,
    now: Time,
    /// Answers on their way.
    coming: VecDeque<(Time, Heard)>,

    // How things are.
    service: bool,
    cable: Result<Way, Fault>,
    usb: Result<Way, Fault>,
    /// The USB microphone is switched off in Windows.
    usb_off: bool,
    engine: Result<(), Fault>,
    mics: Vec<&'static str>,
    /// Why a microphone that is there cannot be opened.
    mic_fault: Option<Fault>,
    /// Why the cable cannot be opened: for HushMic alone, and shared.
    alone_fault: Option<Fault>,
    shared_fault: Option<Fault>,
    listeners: (Vec<User>, bool),
    players: Vec<User>,
    /// When it last changed who plays, or whether that can be seen.
    news: Time,
    direct: Vec<User>,
    /// The watch over who plays into the cable never answers.
    deaf: bool,
    /// The microphone's driver never answers.
    stuck: bool,

    // What runs.
    mic: Option<(u64, String)>,
    /// Its number, and whether HushMic has it alone.
    out: Option<(u64, bool)>,
    plug: Option<u64>,
    watches: Vec<(u64, Who, String)>,

    log: Vec<(Time, Do)>,
}

fn way(record: &str, name: &str) -> Way {
    Way {
        play: "{play}".into(),
        record: record.into(),
        microphone: name.into(),
    }
}

fn user(id: &str) -> User {
    User {
        pid: 7,
        id: id.into(),
        name: Some(id.to_uppercase()),
    }
}

/// Through the cable: it has the most to go wrong.
fn settings() -> Settings {
    Settings {
        mic: Some(MIC.into()),
        output: Output::VbCable,
        mode: Mode::Suppress,
        model: "dpdfnet.onnx".into(),
        ..Settings::default()
    }
}

/// What the answers take.
const QUICK: Time = 20;

impl Computer {
    fn new() -> Computer {
        Computer {
            flow: Flow::new(),
            now: 1_000_000,
            coming: VecDeque::new(),
            service: true,
            cable: Ok(way("{cable}", CABLE)),
            usb: Ok(way("{usb}", "Microphone (HushMic)")),
            usb_off: false,
            engine: Ok(()),
            mics: vec![MIC, "{other}"],
            mic_fault: None,
            alone_fault: None,
            shared_fault: None,
            listeners: Default::default(),
            players: Vec::new(),
            news: 0,
            direct: Vec::new(),
            deaf: false,
            stuck: false,
            mic: None,
            out: None,
            plug: None,
            watches: Vec::new(),
            log: Vec::new(),
        }
    }

    /// A process that got its first settings and had time to start.
    fn with(settings: Settings) -> Computer {
        let mut c = Computer::new();
        c.set(settings);
        c.run(500);
        c
    }

    fn hear(&mut self, heard: Heard) {
        let todo = self.flow.step(Some(heard), self.now);
        self.carry_out(todo);
    }

    fn set(&mut self, settings: Settings) {
        self.hear(Heard::Order(Order::Set(settings)));
    }

    /// Lets time pass.
    fn run(&mut self, ms: Time) {
        let end = self.now + ms;
        for steps in 0.. {
            assert!(steps < 10_000, "it goes round in circles");
            let answer = self.coming.front().map(|(at, _)| *at);
            let wake = self.flow.wake();
            if let Some(at) = wake {
                assert!(at > self.now, "a wake that is over");
            }
            let next = answer.into_iter().chain(wake).min();
            let Some(at) = next.filter(|at| *at <= end) else {
                break;
            };
            self.now = at;
            let heard = (answer == Some(at)).then(|| self.coming.pop_front().unwrap().1);
            let todo = self.flow.step(heard, at);
            self.carry_out(todo);
        }
        self.now = end;
    }

    fn answer(&mut self, heard: Heard) {
        self.coming.push_back((self.now + QUICK, heard));
    }

    fn carry_out(&mut self, todo: Vec<Do>) {
        for d in todo {
            self.log.push((self.now, d.clone()));
            match d {
                Do::Open(n, open) => self.open(n, open),
                Do::Close(Part::Mic) => self.mic = None,
                Do::Close(Part::Cable) => self.out = None,
                Do::Close(Part::Usb) => self.plug = None,
                Do::Close(Part::Watch(who)) => self.watches.retain(|w| w.1 != who),
                Do::Say(_) | Do::Stats | Do::End => {}
            }
        }
    }

    fn open(&mut self, n: u64, open: Open) {
        let service =
            |r: Result<(), Fault>, up: bool| if up { r } else { Err(Fault::AudioService) };
        let up = self.service;
        match open {
            Open::Engine(_) => self.answer(Heard::Opened(n, self.engine.clone())),
            Open::Look => {
                let found = if up {
                    self.cable.clone()
                } else {
                    Err(Fault::AudioService)
                };
                self.answer(Heard::Found(n, found));
            }
            Open::Usb => {
                assert_eq!(self.plug, None, "plugged in twice");
                self.plug = self.usb.is_ok().then_some(n);
                if self.usb_off {
                    self.answer(Heard::Switched(n, false));
                }
                self.answer(Heard::Found(n, self.usb.clone()));
            }
            Open::Watch(who, endpoint) => {
                assert!(!self.watches.iter().any(|w| w.1 == who), "two watches");
                self.watches.push((n, who, endpoint));
                if who == Who::Players && self.deaf {
                    return;
                }
                self.answer(Heard::Opened(n, Ok(())));
                self.tell(who);
            }
            Open::Mic { id, not, .. } => {
                assert_eq!(self.mic, None, "two microphones");
                assert_ne!(Some(&id), not.as_ref(), "feedback");
                if self.stuck {
                    return;
                }
                let there = self.mics.contains(&id.as_str());
                let r = match (there, &self.mic_fault) {
                    (false, _) => Err(Fault::MicGone),
                    (_, Some(f)) => Err(f.clone()),
                    _ => Ok(()),
                };
                let r = service(r, up);
                self.mic = r.is_ok().then_some((n, id));
                self.answer(Heard::Opened(n, r));
            }
            Open::Cable { exclusive, .. } => {
                assert_eq!(self.out, None, "two streams into the cable");
                let seen = up && !self.deaf && self.now >= self.news + BREATH;
                let silences = exclusive && !self.players.is_empty();
                assert!(!(silences && seen), "it ends another program's stream");
                let fault = if exclusive {
                    &self.alone_fault
                } else {
                    &self.shared_fault
                };
                let r = service(fault.clone().map_or(Ok(()), Err), up);
                self.out = r.is_ok().then_some((n, exclusive));
                self.answer(Heard::Opened(n, r));
            }
        }
    }

    /// What the watches say now. They go on without the service, and see
    /// nobody then.
    fn tell(&mut self, who: Who) {
        let Some(n) = self.watches.iter().find(|w| w.1 == who).map(|w| w.0) else {
            return;
        };
        let (others, ours) = match who {
            _ if !self.service => Default::default(),
            Who::Listeners => self.listeners.clone(),
            Who::Players => (self.players.clone(), false),
            Who::Direct => (self.direct.clone(), false),
        };
        self.answer(Heard::Users { n, others, ours });
    }

    fn players(&mut self, ids: &[&str]) {
        self.players = ids.iter().map(|id| user(id)).collect();
        self.news = self.now;
        self.tell(Who::Players);
    }

    fn listeners(&mut self, ids: &[&str]) {
        self.listeners.0 = ids.iter().map(|id| user(id)).collect();
        self.tell(Who::Listeners);
    }

    fn mic_ends(&mut self, fault: Fault) {
        let (n, _) = self.mic.take().expect("it is open");
        self.hear(Heard::Ended(n, fault));
    }

    fn out_ends(&mut self, fault: Fault) {
        let (n, _) = self.out.take().expect("it is open");
        self.hear(Heard::Ended(n, fault));
    }

    /// The sound service has no devices for now. Returns the microphones.
    fn nothing_there(&mut self) -> Vec<&'static str> {
        self.cable = Err(Fault::CableMissing);
        self.alone_fault = Some(Fault::CableMissing);
        self.shared_fault = Some(Fault::CableMissing);
        std::mem::take(&mut self.mics)
    }

    fn there(&mut self, mics: Vec<&'static str>) {
        self.cable = Ok(way("{cable}", CABLE));
        (self.alone_fault, self.shared_fault) = (None, None);
        self.mics = mics;
    }

    fn devices(&mut self) {
        self.hear(Heard::Devices {
            service: self.service,
        });
    }

    fn runs(&self) -> (bool, bool) {
        (self.mic.is_some(), self.out.is_some())
    }

    fn since(&mut self) -> Vec<(Time, Do)> {
        std::mem::take(&mut self.log)
    }

    fn said(&self) -> Vec<Event> {
        let say = |(_, d): &(Time, Do)| match d {
            Do::Say(e) => Some(e.clone()),
            _ => None,
        };
        self.log.iter().filter_map(say).collect()
    }

    fn faults(&self) -> Vec<Option<Fault>> {
        let fault = |e| match e {
            Event::Fault { fault } => Some(fault),
            _ => None,
        };
        self.said().into_iter().filter_map(fault).collect()
    }

    /// When it was tried to open the microphone.
    fn mic_tries(&self) -> Vec<Time> {
        self.opens(|o| matches!(o, Open::Mic { .. }))
    }

    fn opens(&self, which: fn(&Open) -> bool) -> Vec<Time> {
        let one = |(at, d): &(Time, Do)| match d {
            Do::Open(_, o) if which(o) => Some(*at),
            _ => None,
        };
        self.log.iter().filter_map(one).collect()
    }

    /// Why the cable was not HushMic's alone, as it was told.
    fn shared(&self) -> Vec<Option<Shared>> {
        let one = |e| match e {
            Event::Shared { why } => Some(why),
            _ => None,
        };
        self.said().into_iter().filter_map(one).collect()
    }

    /// Whether each try to open the cable was for HushMic alone.
    fn alone(&self) -> Vec<bool> {
        let one = |(_, d): &(Time, Do)| match d {
            Do::Open(_, Open::Cable { exclusive, .. }) => Some(*exclusive),
            _ => None,
        };
        self.log.iter().filter_map(one).collect()
    }
}

fn gaps(times: &[Time]) -> Vec<Time> {
    times.windows(2).map(|w| w[1] - w[0]).collect()
}

// --- what runs when -------------------------------------------------------------

#[test]
fn before_the_first_settings_nothing_is_open_or_said() {
    let mut c = Computer::new();
    c.devices();
    c.hear(Heard::Order(Order::Retry));
    c.run(60_000);
    assert_eq!(c.log, []);
    assert_eq!(c.flow.wake(), None);
}

#[test]
fn nobody_listens_and_nothing_is_open() {
    let mut c = Computer::with(settings());
    assert_eq!(c.runs(), (false, false));
    let ready = Event::Ready {
        microphone: CABLE.into(),
    };
    assert_eq!(
        c.said(),
        [ready],
        "the microphone can be picked all the same"
    );
    // And nothing wakes it up until something happens.
    c.run(BREATH);
    assert_eq!(c.flow.wake(), None);
    c.since();
    c.run(3_600_000);
    assert_eq!(c.log, []);
}

#[test]
fn a_program_that_records_starts_both_streams_at_once() {
    let mut c = Computer::with(settings());
    c.since();
    c.listeners(&["discord"]);
    c.run(3 * QUICK);
    assert_eq!(c.runs(), (true, true));
    let times: Vec<_> = c
        .log
        .iter()
        .filter(|l| matches!(l.1, Do::Open(..)))
        .collect();
    assert_eq!(times.len(), 2);
    assert_eq!(times[0].0, times[1].0);
    let using = Event::Using {
        by: vec![user("discord")],
    };
    let mic = Event::Mic {
        open: Some(MIC.into()),
    };
    assert_eq!(c.said(), [using, mic]);
}

#[test]
fn ten_seconds_after_the_last_listener_it_closes() {
    let mut c = Computer::with(settings());
    c.listeners(&["discord", "obs64"]);
    c.run(5_000);
    let open = c.mic.clone();
    // One of two leaves; then the last one, and comes back.
    c.listeners(&["obs64"]);
    c.run(20_000);
    c.listeners(&[]);
    c.run(9_000);
    c.listeners(&["obs64"]);
    c.run(20_000);
    assert_eq!(c.mic, open, "never closed meanwhile");
    c.listeners(&[]);
    c.run(LINGER + QUICK - 1);
    assert_eq!(c.runs(), (true, true));
    c.since();
    c.run(1);
    assert_eq!(c.runs(), (false, false));
    assert_eq!(c.said(), [Event::Mic { open: None }]);
    assert_eq!(c.flow.wake(), None);
}

#[test]
fn our_own_processes_start_nothing_and_are_not_told() {
    let mut c = Computer::with(settings());
    c.since();
    c.listeners.1 = true;
    c.listeners(&[]);
    c.run(5_000);
    assert_eq!(c.runs(), (false, false));
    assert_eq!(c.said(), []);

    let mut c = Computer::with(Settings {
        output: Output::UsbMic,
        ..settings()
    });
    c.listeners.1 = true;
    c.listeners(&[]);
    c.run(100);
    c.hear(Heard::Listened(c.plug.unwrap(), true));
    c.run(5_000);
    assert_eq!(c.runs(), (false, false));
}

/// Meter and mic check work before there is a way out. And while there is
/// one, nobody needs it open.
#[test]
fn our_window_runs_microphone_and_engine_alone() {
    for cable in [Err(Fault::CableMissing), Ok(way("{cable}", CABLE))] {
        let mut c = Computer::new();
        c.cable = cable;
        c.set(Settings {
            listen: true,
            ..settings()
        });
        c.run(500);
        assert_eq!(c.runs(), (true, false));
        c.set(settings());
        c.run(LINGER - 1);
        assert_eq!(c.runs(), (true, false));
        c.run(1);
        assert_eq!(c.runs(), (false, false));
    }
}

/// The window looks on, the program leaves: only its stream closes.
#[test]
fn a_program_leaves_and_our_window_stays() {
    let mut c = Computer::with(Settings {
        listen: true,
        ..settings()
    });
    c.listeners(&["discord"]);
    c.run(1_000);
    assert_eq!(c.runs(), (true, true));
    let mic = c.mic.clone();
    c.listeners(&[]);
    c.run(LINGER + QUICK);
    assert_eq!(c.runs(), (true, false));
    assert_eq!(c.mic, mic);
}

#[test]
fn the_usb_microphone_is_plugged_in_as_long_as_it_is_chosen() {
    let mut c = Computer::with(Settings {
        output: Output::UsbMic,
        ..settings()
    });
    let ready = Event::Ready {
        microphone: "Microphone (HushMic)".into(),
    };
    assert_eq!(c.said(), [ready]);
    assert!(
        c.opens(|o| *o == Open::Look).is_empty(),
        "no cable is needed"
    );
    let plug = c.plug;
    assert!(plug.is_some());
    c.run(3_600_000);
    assert_eq!((c.plug, c.runs()), (plug, (false, false)));

    // Windows takes the sound; who, the watch tells.
    c.since();
    c.hear(Heard::Listened(plug.unwrap(), true));
    c.listeners(&["zoom"]);
    c.run(100);
    assert_eq!(c.runs(), (true, false));
    let using = Event::Using {
        by: vec![user("zoom")],
    };
    assert!(c.said().contains(&using));
    c.hear(Heard::Listened(plug.unwrap(), false));
    c.run(LINGER);
    assert_eq!((c.plug, c.runs()), (plug, (false, false)));

    // The other way out: it is unplugged, and the cable is the microphone.
    c.since();
    c.set(settings());
    c.run(500);
    assert_eq!(c.plug, None);
    let ready = Event::Ready {
        microphone: CABLE.into(),
    };
    assert!(c.said().contains(&ready));
}

/// The app forgets the microphone's name with every change of the way out, and
/// shows "Reconnecting" until it hears one.
#[test]
fn a_change_that_is_taken_back_at_once_ends_ready() {
    let usb = Settings {
        output: Output::UsbMic,
        ..settings()
    };
    for (one, other) in [(settings(), usb.clone()), (usb, settings())] {
        // (the other one is there after 20 to 40 ms)
        for ms in [0, 1, 10, 25, 50, 500] {
            let mut c = Computer::with(one.clone());
            let ready = c.said().last().cloned();
            assert!(matches!(ready, Some(Event::Ready { .. })));
            c.set(other.clone());
            c.run(ms);
            c.since();
            c.set(one.clone());
            c.run(1_000);
            assert_eq!(c.said().last().cloned(), ready, "after {ms} ms");
        }
    }
}

// --- the way out ----------------------------------------------------------------

#[test]
fn the_cable_is_ours_alone_where_that_works() {
    let start = |change: fn(&mut Computer), settings: Settings| {
        let mut c = Computer::new();
        change(&mut c);
        c.set(settings);
        c.listeners(&["discord"]);
        c.run(1_000);
        assert!(c.out.is_some());
        c
    };
    let c = start(|_| {}, settings());
    assert_eq!((c.alone(), c.shared()), (vec![true], vec![]));
    let shared = Settings {
        cable_shared: true,
        ..settings()
    };
    let mut c = start(|_| {}, shared);
    assert_eq!(c.alone(), [false]);
    assert_eq!(c.shared(), [Some(Shared::Asked)]);
    // Closed, it carries nobody's voice.
    c.listeners(&[]);
    c.run(LINGER + 100);
    assert_eq!(c.shared(), [Some(Shared::Asked), None]);
    // Somebody plays into it, which was so before we came: known in time.
    let c = start(|c| c.players = vec![user("soundpad")], settings());
    let by = Some("SOUNDPAD".into());
    assert_eq!(c.alone(), [false]);
    assert_eq!(c.shared(), [Some(Shared::With { by })]);

    // Windows refuses: shared at once, and no fault.
    let refused = |c: &mut Computer| {
        c.alone_fault = Some(Fault::OutputFailed {
            detail: "IAudioClient::Initialize: 0x8889000e".into(),
        })
    };
    let mut c = start(refused, settings());
    assert_eq!(c.alone(), [true, false]);
    assert_eq!(gaps(&c.opens(|o| matches!(o, Open::Cable { .. }))), [QUICK]);
    // A stream that runs is not taken away to try again. The next one is.
    c.alone_fault = None;
    c.run(60_000);
    c.devices();
    c.run(1_000);
    assert_eq!(c.alone(), [true, false]);
    c.listeners(&[]);
    c.run(LINGER + 100);
    c.listeners(&["discord"]);
    c.run(1_000);
    assert_eq!(c.alone(), [true, false, true]);
    assert_eq!(c.shared(), [Some(Shared::Refused), None]);
    assert_eq!(c.faults(), []);
}

/// The watch that says who plays there does not answer, or there is none:
/// then nothing is to be waited for.
#[test]
fn the_cable_does_not_wait_for_ever_to_hear_who_plays() {
    for (fails, after) in [(false, QUICK + BREATH), (true, 2 * QUICK)] {
        let mut c = Computer::new();
        c.deaf = true;
        c.set(settings());
        c.listeners(&["discord"]);
        let start = c.now;
        c.run(QUICK);
        if fails {
            let players = c.watches.iter().position(|w| w.1 == Who::Players);
            let (n, ..) = c.watches.remove(players.unwrap());
            let fault = Fault::OutputFailed { detail: "x".into() };
            c.hear(Heard::Opened(n, Err(fault)));
        }
        c.run(1_000);
        let opened = c.opens(|o| matches!(o, Open::Cable { .. }));
        assert_eq!(opened, [start + after]);
    }
}

#[test]
fn a_stream_of_our_own_that_breaks_soon_is_shared_next() {
    let mut c = Computer::with(settings());
    c.listeners(&["discord"]);
    c.run(1_000);
    c.out_ends(Fault::OutputFailed {
        detail: "no answer for 2 s".into(),
    });
    c.run(1_000);
    assert_eq!(c.alone(), [true, false]);
    assert_eq!(c.faults(), []);
}

/// A cable that was away for a moment says nothing about having it alone.
#[test]
fn a_cable_that_goes_and_comes_back_is_ours_alone_again() {
    for fault in [Fault::CableMissing, Fault::AudioService] {
        let mut c = Computer::with(settings());
        c.listeners(&["discord"]);
        c.run(1_000);
        c.out_ends(fault);
        c.run(5_000);
        assert_eq!(c.alone(), [true, true]);
    }
}

/// Taking the cable back ends nobody's sound: the stream that is open to
/// others stays as long as one of them plays there, for another reason.
#[test]
fn whoever_plays_into_the_cable_goes_on() {
    let shared = |cable_shared| Settings {
        cable_shared,
        ..settings()
    };
    let mut c = Computer::new();
    c.players(&["soundpad"]);
    c.set(shared(true));
    c.listeners(&["discord"]);
    c.run(1_000);
    let (n, alone) = c.out.unwrap();
    assert!(!alone);
    c.since();
    for on in [false, true, false] {
        c.set(shared(on));
        c.run(1_000);
    }
    assert_eq!((c.out, c.alone()), (Some((n, false)), vec![]));
    let with = |name: &str| {
        Some(Shared::With {
            by: Some(name.into()),
        })
    };
    let asked = Some(Shared::Asked);
    assert_eq!(c.shared(), [with("SOUNDPAD"), asked, with("SOUNDPAD")]);
    // Another one plays instead, and then nobody. A stream that runs is not
    // taken away for that: the next one is HushMic's alone.
    c.since();
    c.players(&["voicemod"]);
    c.run(1_000);
    assert_eq!(c.shared(), [with("VOICEMOD")]);
    c.players(&[]);
    c.run(60_000);
    assert_eq!(c.out, Some((n, false)));
    c.listeners(&[]);
    c.run(LINGER + 100);
    c.listeners(&["discord"]);
    c.run(1_000);
    assert_eq!(c.alone(), [true]);
}

/// As long as it is not known who plays there, the stream stays as it is.
#[test]
fn the_cable_is_taken_back_when_it_is_known_who_plays() {
    for (deaf, first) in [(false, QUICK), (true, BREATH)] {
        let mut c = Computer::new();
        c.set(Settings {
            cable_shared: true,
            ..settings()
        });
        c.listeners(&["discord"]);
        c.run(1_000);
        let out = c.out;
        c.deaf = deaf;
        c.set(settings());
        c.run(first - 1);
        assert_eq!((c.out, c.runs()), (out, (true, true)), "deaf: {deaf}");
        c.run(1 + QUICK);
        assert_eq!(c.out.map(|o| o.1), Some(true), "deaf: {deaf}");
        assert_eq!(c.shared(), [Some(Shared::Asked), None]);
    }
}

/// The cable is another one now, and somebody plays into that.
#[test]
fn another_cable_that_somebody_plays_into() {
    for before in [&[][..], &["soundpad"]] {
        let mut c = Computer::new();
        c.players(before);
        c.set(settings());
        c.listeners(&["discord"]);
        c.run(1_000);
        assert_eq!(c.out.map(|o| o.1), Some(before.is_empty()));
        c.since();
        c.cable = Ok(Way {
            play: "{play 2}".into(),
            ..way("{cable 2}", CABLE)
        });
        c.players(&["soundpad"]);
        c.devices();
        c.run(1_000);
        let opened = c.log.iter().find_map(|(_, d)| match d {
            Do::Open(_, Open::Cable { play, exclusive }) => Some((play.clone(), *exclusive)),
            _ => None,
        });
        assert_eq!(opened, Some(("{play 2}".into(), false)), "{before:?}");
        assert_eq!((c.alone(), c.runs()), (vec![false], (true, true)));
    }
}

#[test]
fn leaving_the_cable_to_others_takes_effect_at_once() {
    let mut c = Computer::with(settings());
    c.listeners(&["discord"]);
    c.run(1_000);
    for cable_shared in [true, false] {
        c.set(Settings {
            cable_shared,
            ..settings()
        });
        c.run(1_000);
        assert_eq!(c.out.unwrap().1, !cable_shared);
    }
}

/// Windows refused it once. Leaving the cable to others and taking that back
/// is a wish of the user's: asked again.
#[test]
fn the_cable_alone_is_asked_for_again() {
    let mut c = Computer::new();
    c.alone_fault = Some(Fault::OutputFailed {
        detail: "refused".into(),
    });
    c.set(settings());
    c.listeners(&["discord"]);
    c.run(1_000);
    assert_eq!(c.alone(), [true, false]);
    c.alone_fault = None;
    for cable_shared in [true, false] {
        c.set(Settings {
            cable_shared,
            ..settings()
        });
        c.run(1_000);
    }
    assert_eq!(c.alone().last(), Some(&true));
}

// --- settings change --------------------------------------------------------------

#[test]
fn only_what_is_different_changes() {
    let mut c = Computer::with(settings());
    c.listeners(&["discord"]);
    c.run(1_000);
    let (mic, out) = (c.mic.clone(), c.out);

    // The same again, and what is no matter of streams.
    c.since();
    c.set(settings());
    c.set(Settings {
        mode: Mode::Mute,
        attn_db: 12.0,
        gate_db: Some(-50.0),
        ..settings()
    });
    c.run(100);
    assert_eq!(c.since(), []);

    // An engine is built beside the one that runs.
    c.set(Settings {
        voice_hold: true,
        ..settings()
    });
    c.run(100);
    assert_eq!((&c.mic, c.out), (&mic, out));
    assert!(matches!(c.since()[..], [(_, Do::Open(_, Open::Engine(_)))]));

    // Another microphone: programs keep theirs, silent meanwhile.
    c.set(Settings {
        voice_hold: true,
        mic: Some("{other}".into()),
        ..settings()
    });
    c.run(100);
    assert_eq!(c.mic.as_ref().unwrap().1, "{other}");
    assert_eq!(c.out, out);
    let mic = Event::Mic {
        open: Some("{other}".into()),
    };
    assert_eq!(c.said(), [mic]);
    // Raw or not is another way to open the same one.
    let before = c.mic.clone();
    c.set(Settings {
        voice_hold: true,
        mic: Some("{other}".into()),
        raw: true,
        ..settings()
    });
    c.run(100);
    assert_ne!(c.mic, before);
    assert_eq!(c.out, out);
}

#[test]
fn the_settings_reach_what_they_are_for() {
    let mut c = Computer::with(Settings {
        light: Some("light.onnx".into()),
        meter: Some("meter".into()),
        voice_hold: true,
        raw: true,
        ..settings()
    });
    c.listeners(&["discord"]);
    c.run(1_000);
    let opened = |which: fn(&Open) -> bool| {
        let mut all = c.log.iter().filter_map(|(_, d)| match d {
            Do::Open(_, o) if which(o) => Some(o.clone()),
            _ => None,
        });
        all.next().unwrap()
    };
    let engine = Engine {
        model: "dpdfnet.onnx".into(),
        light: Some("light.onnx".into()),
        voice_hold: true,
        meter: Some("meter".into()),
    };
    assert_eq!(
        opened(|o| matches!(o, Open::Engine(_))),
        Open::Engine(engine)
    );
    let mic = opened(|o| matches!(o, Open::Mic { .. }));
    assert!(matches!(mic, Open::Mic { raw: true, .. }));
}

#[test]
fn an_answer_that_comes_too_late_is_none() {
    let mut c = Computer::with(Settings {
        listen: true,
        ..settings()
    });
    // Two changes while the first is still being opened: both answers come.
    c.since();
    for mic in ["{other}", MIC] {
        c.set(Settings {
            listen: true,
            mic: Some(mic.into()),
            ..settings()
        });
        c.run(QUICK / 2);
    }
    let first = c.log.iter().find_map(|(_, d)| match d {
        Do::Open(n, Open::Mic { .. }) => Some(*n),
        _ => None,
    });
    c.run(100);
    assert_eq!(c.mic.as_ref().unwrap().1, MIC);
    // It was open and is again: nothing to tell.
    assert_eq!(c.said(), []);
    c.hear(Heard::Ended(first.unwrap(), Fault::MicGone));
    c.run(5_000);
    assert_eq!((c.said(), c.runs()), (vec![], (true, false)));
}

// --- when something breaks --------------------------------------------------------

/// A program records HushMic, and everything was well so far.
fn in_a_call() -> Computer {
    let mut c = Computer::with(settings());
    c.listeners(&["discord"]);
    c.run(60_000);
    assert_eq!(c.runs(), (true, true));
    c.since();
    c
}

#[test]
fn a_microphone_gone_for_a_moment_is_no_fault() {
    let mut c = in_a_call();
    c.mics.clear();
    c.mic_ends(Fault::MicGone);
    assert_eq!(c.mic_tries(), [c.now], "tried again at once");
    c.run(200);
    c.mics.push(MIC);
    c.devices();
    c.run(5_000);
    assert_eq!(c.runs(), (true, true));
    assert_eq!(c.said(), []);
}

#[test]
fn microphone_gone() {
    let mut c = in_a_call();
    let out = c.out;
    c.mics.clear();
    let gone = c.now;
    c.mic_ends(Fault::MicGone);
    c.run(SURE);
    let fault = Fault::MicGone;
    let said = [
        Event::Mic { open: None },
        Event::Fault { fault: Some(fault) },
    ];
    assert_eq!(c.said(), said);
    assert_eq!(c.log.last().unwrap().0, gone + SURE);
    c.run(3_600_000);
    assert_eq!(c.out, out, "the output stays, silent");
    assert_eq!(c.faults().len(), 1, "told once");

    // Back: open as soon as Windows says so.
    c.since();
    c.mics.push(MIC);
    c.devices();
    c.run(QUICK);
    assert_eq!(c.runs(), (true, true));
    let said = [
        Event::Mic {
            open: Some(MIC.into()),
        },
        Event::Fault { fault: None },
    ];
    assert_eq!(c.said(), said);
}

#[test]
fn the_daemon_sends_another_microphone() {
    let mut c = in_a_call();
    c.mics = vec!["{other}"];
    c.mic_ends(Fault::MicGone);
    c.run(5_000);
    c.since();
    c.set(Settings {
        mic: Some("{other}".into()),
        ..settings()
    });
    c.run(QUICK);
    assert_eq!(c.runs(), (true, true));
    assert_eq!(c.faults(), [None]);
}

/// Windows did not say that it is back.
#[test]
fn a_microphone_is_found_without_a_word_from_windows() {
    let mut c = in_a_call();
    c.mics.clear();
    c.mic_ends(Fault::MicGone);
    c.run(60_000);
    c.mics.push(MIC);
    c.run(10_000 + QUICK);
    assert_eq!(c.runs(), (true, true));
}

#[test]
fn no_microphone_at_all() {
    let mut c = Computer::with(Settings {
        mic: None,
        ..settings()
    });
    c.run(5_000);
    assert_eq!(c.faults(), [], "nobody misses it");
    c.listeners(&["discord"]);
    c.run(5_000);
    assert_eq!(c.faults(), [Some(Fault::MicGone)]);
    assert_eq!(c.runs(), (false, true));
    c.set(settings());
    c.run(100);
    assert_eq!(c.faults().last(), Some(&None));
}

#[test]
fn microphone_denied_or_busy() {
    let busy = |by: Option<&str>| Fault::MicBusy {
        by: by.map(str::to_owned),
    };
    for (fault, told, soon) in [
        (Fault::MicDenied, Fault::MicDenied, QUICK),
        (busy(None), busy(Some("TEAMS")), SURE + QUICK),
    ] {
        let mut c = Computer::with(settings());
        c.direct = vec![user("teams")];
        c.tell(Who::Direct);
        c.mic_fault = Some(fault);
        c.run(100);
        c.since();
        c.listeners(&["discord"]);
        c.run(20_000);
        assert_eq!(c.faults(), [Some(told)]);
        let at = |d: fn(&Do) -> bool| c.log.iter().find(|(_, l)| d(l)).unwrap().0;
        let fault = at(|d| matches!(d, Do::Say(Event::Fault { .. })));
        assert_eq!(fault - c.mic_tries()[0], soon);
        let tries = gaps(&c.mic_tries());
        assert!(tries.iter().all(|t| *t == AGAIN + QUICK), "{tries:?}");
        // The user allows it, the other program ends.
        c.mic_fault = None;
        c.run(AGAIN + 2 * QUICK);
        assert_eq!(c.runs(), (true, true));
        assert_eq!(c.faults().last(), Some(&None));
    }
}

/// The user comes back from Windows' settings.
#[test]
fn retry_waits_for_nothing() {
    let mut c = Computer::with(settings());
    c.mic_fault = Some(Fault::MicFailed { detail: "x".into() });
    c.listeners(&["discord"]);
    c.run(60_000);
    c.mic_fault = None;
    c.since();
    c.hear(Heard::Order(Order::Retry));
    c.run(QUICK);
    assert_eq!(c.runs(), (true, true));
}

#[test]
fn a_stream_that_keeps_breaking_is_tried_with_growing_pauses() {
    let mut c = in_a_call();
    c.mic_fault = Some(Fault::MicFailed { detail: "x".into() });
    c.mic_ends(Fault::MicFailed { detail: "y".into() });
    c.run(60_000);
    let tries = gaps(&c.mic_tries());
    assert_eq!(tries[..PAUSES.len()], PAUSES.map(|p| p + QUICK));
    assert_eq!(c.faults(), [Some(Fault::MicFailed { detail: "x".into() })]);

    // It opens, and breaks again right away: the same.
    let mut c = in_a_call();
    for _ in 0..7 {
        c.mic_ends(Fault::MicFailed { detail: "z".into() });
        while c.mic.is_none() {
            c.run(10);
        }
        c.run(100);
    }
    let pauses = gaps(&c.mic_tries());
    assert!(pauses[0] >= PAUSES[0], "{pauses:?}");
    assert!(pauses.windows(2).all(|p| p[1] >= p[0]), "{pauses:?}");
    assert!(*pauses.last().unwrap() >= 8_000, "{pauses:?}");
}

/// Windows switches the format, a headset changes to its other profile: the
/// stream is dead, the next one works.
#[test]
fn a_stream_that_broke_is_opened_again_at_once() {
    let mut c = in_a_call();
    for _ in 0..3 {
        c.mic_ends(Fault::MicFailed { detail: "x".into() });
        c.out_ends(Fault::OutputFailed { detail: "x".into() });
        c.run(QUICK);
        assert_eq!(c.runs(), (true, true));
        c.run(STEADY);
    }
    assert_eq!(c.said(), []);
    assert_eq!(
        c.alone(),
        [true, true, true],
        "ran long enough to be trusted"
    );
}

/// The user looks around in Windows' sound settings.
#[test]
fn a_stream_that_ends_every_other_second_is_there_in_between() {
    let mut c = in_a_call();
    for _ in 0..10 {
        c.mic_ends(Fault::MicGone);
        c.run(QUICK);
        assert_eq!(c.runs(), (true, true));
        c.run(1_900);
    }
    assert_eq!(c.said(), []);
}

#[test]
fn the_sound_service_restarts() {
    let mut c = in_a_call();
    let engine = c.opens(|o| matches!(o, Open::Engine(_))).len();
    c.service = false;
    c.mic_ends(Fault::AudioService);
    assert_eq!(c.runs(), (false, false), "all of it is dead");
    assert_eq!(c.watches, []);
    c.run(SURE);
    assert_eq!(
        c.faults(),
        [Some(Fault::AudioService)],
        "tries do not put it off"
    );
    c.run(30_000 - SURE);
    assert_eq!(c.faults(), [Some(Fault::AudioService)]);
    let tries = c.opens(|o| *o == Open::Look).len();
    assert!((3..8).contains(&tries), "{tries} tries in 30 s");

    c.since();
    c.service = true;
    c.devices();
    c.run(200);
    let ready = Event::Ready {
        microphone: CABLE.into(),
    };
    assert_eq!(c.faults(), [None]);
    assert!(c.said().contains(&ready), "said again");
    assert_eq!(c.watches.len(), 3);
    c.run(1_000);
    assert_eq!(c.runs(), (true, true), "the program still records");
    assert_eq!(c.opens(|o| matches!(o, Open::Engine(_))).len(), engine);
}

/// Windows says it is there, but it does not answer yet.
#[test]
fn a_sound_service_that_starts_slowly() {
    let mut c = in_a_call();
    c.service = false;
    c.devices();
    c.run(5_000);
    for _ in 0..10 {
        c.hear(Heard::Devices { service: true });
        c.run(100);
    }
    assert_eq!(c.faults(), [Some(Fault::AudioService)], "no flicker");
    c.service = true;
    c.run(11_000);
    assert_eq!(c.faults(), [Some(Fault::AudioService), None]);
    assert_eq!(c.runs(), (true, true));
}

/// With the USB microphone there may be nothing that would show it.
#[test]
fn the_service_comes_back_and_nothing_needs_it() {
    let mut c = Computer::with(Settings {
        mic: None,
        output: Output::UsbMic,
        ..settings()
    });
    let plug = c.plug;
    // Nor does it matter what else a look finds.
    c.cable = Err(Fault::CableOld {
        found: "3.3.1.7".into(),
    });
    c.service = false;
    c.devices();
    c.run(60_000);
    assert_eq!(c.faults(), [Some(Fault::AudioService)], "no flicker");
    c.service = true;
    c.devices();
    c.run(1_000);
    assert_eq!(c.faults(), [Some(Fault::AudioService), None]);
    assert_eq!(c.plug, plug, "its driver does not need the service");
    assert_eq!(c.flow.wake(), None);
}

#[test]
fn cable_missing_or_old() {
    let old = Fault::CableOld {
        found: "3.3.1.7".into(),
    };
    // One that is gone may be back in a moment.
    for (fault, soon, first) in [
        (Fault::CableMissing, SURE, &PAUSES[..]),
        (old, 0, &[10_000]),
    ] {
        let mut c = Computer::new();
        c.cable = Err(fault.clone());
        c.set(settings());
        c.run(QUICK + soon);
        assert_eq!(c.said(), [Event::Fault { fault: Some(fault) }]);
        c.run(60_000);
        let looks = gaps(&c.opens(|o| *o == Open::Look));
        let (soon, late) = looks.split_at(first.len());
        let first: Vec<_> = first.iter().map(|p| p + QUICK).collect();
        assert_eq!(soon, first);
        assert!(late.len() > 2 && late.iter().all(|p| *p == 10_000 + QUICK));
        // Its setup has run.
        c.since();
        c.cable = Ok(way("{cable}", CABLE));
        c.hear(Heard::Order(Order::Retry));
        c.run(100);
        let said = [
            Event::Fault { fault: None },
            Event::Ready {
                microphone: CABLE.into(),
            },
        ];
        assert_eq!(c.said(), said);
        c.run(BREATH);
        assert_eq!(c.flow.wake(), None);
    }
}

#[test]
fn the_cable_goes_in_a_call_and_comes_back() {
    let mut c = in_a_call();
    c.cable = Err(Fault::CableMissing);
    let (n, _) = c.out.take().unwrap();
    c.hear(Heard::Ended(n, Fault::CableMissing));
    c.devices();
    c.listeners.0.clear();
    c.run(5_000);
    assert_eq!(c.faults(), [Some(Fault::CableMissing)]);
    assert_eq!(c.watches.len(), 1, "of the real microphone");
    c.since();
    c.cable = Ok(way("{cable}", CABLE));
    c.devices();
    c.listeners.0.push(user("discord"));
    c.run(1_000);
    assert_eq!(c.runs(), (true, true));
    let ready = Event::Ready {
        microphone: CABLE.into(),
    };
    assert!(c.said().contains(&ready));
}

/// The sound service restarts so quickly that Windows lists the same before
/// and after, and nobody tells. Who asked in between found nothing.
#[test]
fn a_restart_that_nobody_tells_of() {
    let mut c = in_a_call();
    let there = c.nothing_there();
    c.mic_ends(Fault::MicGone);
    c.out_ends(Fault::CableMissing);
    c.run(200);
    c.there(there);
    c.run(500);
    assert_eq!(c.runs(), (true, true));
    assert_eq!(c.said(), []);
}

/// The same while the cable is looked for.
#[test]
fn a_look_into_a_moment_without_devices() {
    let mut c = in_a_call();
    let there = c.nothing_there();
    c.mic_ends(Fault::MicGone);
    c.out_ends(Fault::CableMissing);
    c.devices();
    c.run(200);
    c.there(there);
    c.run(600);
    assert_eq!(c.runs(), (true, true));
    assert_eq!(c.faults(), []);
}

/// When the cable is back, the microphone is about to be: nothing is told
/// for the moment that takes.
#[test]
fn both_come_back() {
    let mut c = in_a_call();
    let there = c.nothing_there();
    c.mic_ends(Fault::MicGone);
    c.out_ends(Fault::CableMissing);
    c.devices();
    c.run(5_000);
    assert_eq!(c.faults().last(), Some(&Some(Fault::CableMissing)));
    c.since();
    c.there(there);
    c.devices();
    c.run(1_000);
    assert_eq!(c.runs(), (true, true));
    assert_eq!(c.faults(), [None]);
}

/// A driver that does not answer any more does not keep a fault from being
/// told.
#[test]
fn a_try_that_never_ends() {
    let mut c = in_a_call();
    let detail = "IAudioClient::Initialize: 0x80004005".into();
    let fault = Fault::MicFailed { detail };
    c.mic_fault = Some(fault.clone());
    c.mic_ends(fault.clone());
    c.run(QUICK);
    c.stuck = true;
    c.run(SURE);
    assert_eq!(c.faults(), [Some(fault)]);
}

#[test]
fn another_program_has_the_cable() {
    let mut c = Computer::with(settings());
    let busy = Fault::CableBusy { by: None };
    (c.alone_fault, c.shared_fault) = (Some(busy.clone()), Some(busy));
    c.listeners(&["discord"]);
    c.run(30_000);
    assert_eq!(c.faults(), [Some(Fault::CableBusy { by: None })]);
    let tries = gaps(&c.opens(|o| matches!(o, Open::Cable { .. })));
    assert_eq!(tries[0], QUICK, "shared, at once");
    let paused = &tries[1..];
    assert!(
        paused.iter().all(|p| (2_000..=10_020).contains(p)),
        "{paused:?}"
    );
    c.since();
    (c.alone_fault, c.shared_fault) = (None, None);
    c.run(10_020);
    assert_eq!(c.runs(), (true, true));
    assert_eq!(c.faults(), [None]);
}

/// It plays into the cable, and nothing else gets in.
#[test]
fn who_has_the_cable() {
    let mut c = Computer::new();
    c.players = vec![user("soundpad")];
    c.shared_fault = Some(Fault::CableBusy { by: None });
    c.set(settings());
    c.listeners(&["discord"]);
    c.run(5_000);
    let by = Some("SOUNDPAD".into());
    assert_eq!(c.faults(), [Some(Fault::CableBusy { by })]);
}

/// Renamed, or another driver version: the ends are others now.
#[test]
fn the_cable_becomes_another_one() {
    let mut c = in_a_call();
    c.cable = Ok(way("{cable 2}", "My microphone"));
    c.devices();
    c.run(500);
    let watched = c.watches.iter().find(|w| w.1 == Who::Listeners).unwrap();
    assert_eq!(watched.2, "{cable 2}");
    let ready = Event::Ready {
        microphone: "My microphone".into(),
    };
    assert!(c.said().contains(&ready));
    assert_eq!(c.faults(), []);
}

#[test]
fn usb_driver_missing_or_waiting_for_a_restart() {
    for fault in [Fault::UsbMissing, Fault::UsbRestart] {
        let mut c = Computer::new();
        c.usb = Err(fault.clone());
        c.set(Settings {
            output: Output::UsbMic,
            ..settings()
        });
        c.run(QUICK);
        assert_eq!(c.said(), [Event::Fault { fault: Some(fault) }]);
        c.since();
        c.run(5_000);
        assert_eq!(c.since(), []);
        // The driver was installed: Windows' list says so.
        c.usb = Ok(way("{usb}", "Microphone (HushMic)"));
        c.devices();
        c.run(QUICK);
        assert_eq!(c.faults(), [None]);
        assert!(c.plug.is_some());
    }
}

/// Switched off in Windows' sound settings. It stays plugged in: there it is
/// switched on again.
#[test]
fn the_usb_microphone_is_switched_off() {
    let usb = Settings {
        output: Output::UsbMic,
        ..settings()
    };
    let ready = Event::Ready {
        microphone: "Microphone (HushMic)".into(),
    };
    let mut c = Computer::with(usb.clone());
    let n = c.plug.unwrap();
    c.since();
    c.hear(Heard::Switched(n, false));
    let off = |fault| Event::Fault { fault };
    assert_eq!(c.said(), [off(Some(Fault::UsbOff))], "at once");
    c.run(60_000);
    c.hear(Heard::Switched(n, true));
    c.run(60_000);
    let said = [off(Some(Fault::UsbOff)), off(None), ready.clone()];
    assert_eq!((c.said(), c.plug), (said.to_vec(), Some(n)));

    // It was off when it was plugged in: nobody hears that it is ready.
    let mut c = Computer::new();
    c.usb_off = true;
    c.set(usb.clone());
    c.run(60_000);
    let n = c.plug.unwrap();
    assert_eq!(c.said(), [off(Some(Fault::UsbOff))]);
    assert_eq!(c.opens(|o| *o == Open::Usb).len(), 1);
    c.usb_off = false;
    c.hear(Heard::Switched(n, true));
    c.run(60_000);
    let said = [off(Some(Fault::UsbOff)), off(None), ready];
    assert_eq!((c.said(), c.plug), (said.to_vec(), Some(n)));

    // Another one, or none: what was said of the last is no matter.
    let n = c.plug.unwrap();
    c.hear(Heard::Switched(n, false));
    c.set(settings());
    c.run(500);
    c.set(usb);
    c.run(500);
    c.hear(Heard::Switched(n, false));
    assert_eq!(c.flow.said.fault, None);
    let n = c.plug.take().unwrap();
    c.hear(Heard::Switched(n, false));
    c.hear(Heard::Ended(n, Fault::OutputFailed { detail: "x".into() }));
    c.run(500);
    assert_eq!(c.flow.said.fault, None);
}

#[test]
fn the_usb_microphone_falls_out() {
    let mut c = Computer::with(Settings {
        output: Output::UsbMic,
        ..settings()
    });
    let n = c.plug.take().unwrap();
    c.hear(Heard::Listened(n, true));
    c.run(100);
    assert!(c.mic.is_some());
    c.since();
    c.hear(Heard::Ended(
        n,
        Fault::OutputFailed {
            detail: "unplugged".into(),
        },
    ));
    c.run(500);
    assert!(c.plug.is_some_and(|p| p != n), "plugged in again at once");
    assert_eq!(c.faults(), []);
}

#[test]
fn an_engine_that_cannot_run_opens_nothing() {
    for fault in [
        Fault::Processor,
        Fault::Engine {
            detail: "no such file".into(),
        },
    ] {
        let mut c = Computer::new();
        c.engine = Err(fault.clone());
        c.set(settings());
        c.listeners(&["discord"]);
        c.run(60_000);
        assert_eq!(c.faults(), [Some(fault.clone())]);
        assert_eq!(c.runs(), (false, false));
        assert_eq!(c.opens(|o| matches!(o, Open::Engine(_))).len(), 1);
        // A file that was missing can be back. The processor stays.
        c.engine = Ok(());
        c.hear(Heard::Order(Order::Retry));
        c.run(100);
        let again = !matches!(fault, Fault::Processor);
        assert_eq!(c.runs(), (again, again));
        // Other settings are another engine.
        c.set(Settings {
            model: "other.onnx".into(),
            ..settings()
        });
        c.run(100);
        assert_eq!(c.runs(), (true, true));
        assert_eq!(c.faults().last(), Some(&None));
    }
}

/// The one that runs goes on, and the user hears about it.
#[test]
fn a_new_engine_that_cannot_run_does_not_silence_the_old_one() {
    let mut c = in_a_call();
    let fault = Fault::Engine { detail: "x".into() };
    c.engine = Err(fault.clone());
    c.set(Settings {
        voice_hold: true,
        ..settings()
    });
    c.run(5_000);
    assert_eq!(c.runs(), (true, true));
    assert_eq!(c.faults(), [Some(fault)]);
}

/// One thing at a time is wrong, the one that matters.
#[test]
fn of_several_faults_the_first_to_mend_is_told() {
    let mut c = Computer::new();
    c.cable = Err(Fault::CableMissing);
    c.mic_fault = Some(Fault::MicDenied);
    c.set(Settings {
        listen: true,
        ..settings()
    });
    c.run(5_000);
    // The microphone's was certain first.
    let faults = [Some(Fault::MicDenied), Some(Fault::CableMissing)];
    assert_eq!(c.faults(), faults);
    c.cable = Ok(way("{cable}", CABLE));
    c.devices();
    c.run(100);
    assert_eq!(c.faults().last(), Some(&Some(Fault::MicDenied)));
}

/// Nobody listens any more: nobody knows whether it is still so.
#[test]
fn a_fault_of_the_streams_ends_with_them() {
    let mut c = Computer::with(settings());
    c.mic_fault = Some(Fault::MicDenied);
    c.listeners(&["discord"]);
    c.run(1_000);
    c.listeners(&[]);
    c.run(LINGER + QUICK);
    assert_eq!(c.faults(), [Some(Fault::MicDenied), None]);
    assert_eq!(c.flow.wake(), None);
}

/// A try can change Windows' list of devices, and that is a reason to try.
#[test]
fn a_try_that_causes_the_next_one() {
    let mut c = in_a_call();
    c.mic_fault = Some(Fault::MicFailed { detail: "x".into() });
    c.mic_ends(Fault::MicFailed { detail: "x".into() });
    for _ in 0..100 {
        c.devices();
        c.run(100);
    }
    let tries = c.mic_tries().len();
    assert!(
        tries <= 1 + 10_000 / BREATH as usize,
        "{tries} tries in 10 s"
    );
}

// --- what must never happen ---------------------------------------------------------

#[test]
fn our_own_microphone_is_never_the_input() {
    for (output, end) in [(Output::VbCable, "{cable}"), (Output::UsbMic, "{usb}")] {
        let mut c = Computer::new();
        c.mics.push(end);
        c.set(Settings {
            mic: Some(end.into()),
            output,
            listen: true,
            ..settings()
        });
        c.run(5_000);
        assert_eq!(c.mic, None);
        assert!(matches!(c.faults()[..], [Some(Fault::MicFailed { .. })]));
        assert!(!c.watches.iter().any(|w| w.1 == Who::Direct));
        // Under another id: whoever opens it knows which end is ours.
        c.set(Settings {
            output,
            listen: true,
            ..settings()
        });
        let not = c.log.iter().find_map(|(_, d)| match d {
            Do::Open(_, Open::Mic { not, .. }) => not.clone(),
            _ => None,
        });
        assert_eq!(not.as_deref(), Some(end));
    }
}

/// The way out is known a moment after the microphone was opened, and it is
/// that one.
#[test]
fn our_own_microphone_turns_out_to_be_the_input() {
    let mut c = Computer::new();
    c.mics.push("{cable}");
    c.cable = Err(Fault::CableMissing);
    c.set(Settings {
        mic: Some("{cable}".into()),
        listen: true,
        ..settings()
    });
    c.run(1_000);
    assert!(c.mic.is_some());
    c.cable = Ok(way("{cable}", CABLE));
    c.devices();
    c.run(100);
    assert_eq!(c.mic, None);
}

#[test]
fn a_question_is_answered_whatever_goes_on() {
    let pong = |n| [Event::Pong { n }];
    let mut c = Computer::new();
    c.hear(Heard::Order(Order::Ping { n: 1 }));
    assert_eq!(c.said(), pong(1), "before the first settings");
    c.set(settings());
    c.run(500);
    c.since();
    c.hear(Heard::Order(Order::Ping { n: 2 }));
    assert_eq!(c.said(), pong(2));
}

#[test]
fn quit_is_the_end() {
    let mut c = in_a_call();
    c.hear(Heard::Order(Order::Quit));
    assert_eq!(c.log, [(c.now, Do::End)]);
    c.set(settings());
    c.devices();
    c.run(60_000);
    assert_eq!(c.log.len(), 1);
    assert_eq!(c.flow.wake(), None);
}

// --- what is told -------------------------------------------------------------------

#[test]
fn who_records_the_real_microphone() {
    let mut c = Computer::with(settings());
    c.since();
    c.direct = vec![user("teams")];
    c.tell(Who::Direct);
    c.run(100);
    let teams = Event::Direct {
        by: vec![user("teams")],
    };
    assert_eq!(c.said(), [teams]);
    // Of another microphone nobody knows until its watch has said.
    c.direct.clear();
    c.set(Settings {
        mic: Some("{other}".into()),
        ..settings()
    });
    assert_eq!(c.said().last(), Some(&Event::Direct { by: vec![] }));
    assert_eq!(c.runs(), (false, false));
}

#[test]
fn numbers_at_the_start_after_changes_and_every_ten_seconds() {
    let stats = |c: &Computer| -> Vec<Time> {
        let one = |(at, d): &(Time, Do)| matches!(d, Do::Stats).then_some(*at);
        c.log.iter().filter_map(one).collect()
    };
    let mut c = Computer::with(settings());
    assert_eq!(stats(&c).len(), 1);
    c.run(60_000);
    assert_eq!(stats(&c).len(), 1);
    c.since();
    c.listeners(&["discord"]);
    c.run(35_000);
    let times = stats(&c);
    assert_eq!(times.len(), 5, "{times:?}"); // two streams, three times ten seconds
    assert_eq!(gaps(&times)[2..], [STATS, STATS]);
}

// --- anything at any time -------------------------------------------------------------

/// Whatever happens in whatever order: never two of anything (the computer
/// above checks that), nothing open without a reason, no storm of orders;
/// and once all is well again, it runs again and says so.
#[test]
fn anything_at_any_time() {
    let mut dice = 0x9e37_79b9_7f4a_7c15u64;
    let mut roll = |n: u64| {
        dice ^= dice << 13;
        dice ^= dice >> 7;
        dice ^= dice << 17;
        dice % n
    };
    let fault = |k| match k {
        0 => Fault::MicGone,
        1 => Fault::MicDenied,
        2 => Fault::AudioService,
        3 => Fault::CableMissing,
        _ => Fault::OutputFailed { detail: "x".into() },
    };
    for _ in 0..300 {
        let mut c = Computer::new();
        let mut s = settings();
        let mut alone = 0; // since when nobody listens
        for _ in 0..200 {
            match roll(19) {
                0 => s.listen = !s.listen,
                1 => {
                    s.mic =
                        [None, Some(MIC.into()), Some("{other}".into())][roll(3) as usize].clone()
                }
                2 => s.output = [Output::VbCable, Output::UsbMic][roll(2) as usize],
                3 => s.cable_shared = !s.cable_shared,
                4 => s.voice_hold = !s.voice_hold,
                5 => c.mics = [vec![], vec![MIC], vec![MIC, "{other}"]][roll(3) as usize].clone(),
                6 => c.mic_fault = [None, Some(fault(roll(5)))][roll(2) as usize].clone(),
                7 => c.alone_fault = [None, Some(fault(2 + roll(3)))][roll(2) as usize].clone(),
                8 => c.shared_fault = [None, Some(fault(2 + roll(3)))][roll(2) as usize].clone(),
                9 => {
                    c.cable = [Ok(way("{cable}", CABLE)), Err(fault(2 + roll(2)))][roll(2) as usize]
                        .clone()
                }
                10 => c.usb = [Ok(way("{usb}", "U")), Err(fault(4))][roll(2) as usize].clone(),
                11 => (c.service, c.news) = (!c.service, c.now),
                12 if c.mic.is_some() => c.mic_ends(fault(roll(5))),
                13 if c.out.is_some() => c.out_ends(fault(2 + roll(3))),
                14 => {
                    c.engine = [Ok(()), Err(Fault::Engine { detail: "x".into() })][roll(2) as usize]
                        .clone()
                }
                15 => c.hear(Heard::Order(Order::Retry)),
                16 => c.players([&[][..], &["p"]][roll(2) as usize]),
                17 if c.plug.is_some() => {
                    c.hear(Heard::Switched(c.plug.unwrap(), roll(2) == 0));
                }
                _ => {
                    c.listeners.0 = [vec![], vec![user("d")]][roll(2) as usize].clone();
                    if let Some(n) = c.plug {
                        let listened = !c.listeners.0.is_empty();
                        c.hear(Heard::Listened(n, listened));
                    }
                }
            }
            if roll(2) == 0 {
                c.set(s.clone());
            }
            if roll(2) == 0 {
                c.devices();
            }
            for who in [Who::Listeners, Who::Players] {
                c.tell(who);
            }
            c.since();
            let time = [5, 50, 700, 5_000, 30_000][roll(5) as usize];
            c.run(time);
            let orders = c
                .log
                .iter()
                .filter(|(_, d)| matches!(d, Do::Open(..)))
                .count();
            assert!(
                orders as u64 <= 40 + time / 100,
                "{orders} orders in {time} ms"
            );
            if c.listeners.0.is_empty() && !s.listen && c.flow.settings.as_ref() == Some(&s) {
                alone += time;
            } else {
                alone = 0;
            }
            if alone > LINGER + 1_000 {
                assert_eq!(c.runs(), (false, false), "nobody listens");
            }
        }
        // Everything is well again, and a program listens.
        let good = Computer::new();
        (c.service, c.news) = (true, c.now);
        (c.cable, c.usb) = (good.cable, good.usb);
        (c.engine, c.mics) = (Ok(()), good.mics);
        (c.mic_fault, c.alone_fault, c.shared_fault) = (None, None, None);
        s.mic = Some(MIC.into());
        c.set(s.clone());
        c.devices();
        c.tell(Who::Players);
        c.run(QUICK); // an engine under way may still fail
        c.hear(Heard::Order(Order::Retry));
        c.listeners(&["discord"]);
        c.run(5_000);
        if let Some(n) = c.plug {
            c.hear(Heard::Switched(n, true));
            c.hear(Heard::Listened(n, true));
        }
        c.run(25_000);
        let cable = s.output == Output::VbCable;
        assert_eq!((c.runs(), c.plug.is_some()), ((true, cable), !cable));
        assert_eq!(c.flow.said.fault, None);
        assert!(c.flow.said.ready.is_some());
        assert_eq!(c.flow.said.mic.as_deref(), Some(MIC));
    }
}

/// A look at the devices that brings no answer in time, while something
/// flows: that goes on, and it is asked again.
#[test]
fn a_slow_look_ends_no_call() {
    for (listen, apps, mic) in [
        (false, &["discord"][..], true),
        (false, &["discord"], false),
        (true, &[], true),
    ] {
        let mut c = Computer::new();
        if !mic {
            c.mics.clear();
        }
        c.set(Settings {
            listen,
            ..settings()
        });
        c.listeners(apps);
        c.run(5_000);
        let runs = (mic, !listen);
        assert_eq!(c.runs(), runs);
        c.since();
        let n = c.flow.orders + 1;
        c.hear(Heard::Devices { service: true });
        c.coming.clear(); // the look hangs
        c.run(10_000);
        c.hear(Heard::Found(n, Err(Fault::AudioService)));
        assert_eq!(c.runs(), runs);
        c.run(20_000);
        assert_eq!((c.runs(), c.faults()), (runs, vec![]));
        assert!(c.flow.orders > n, "asked again");
    }
}

/// While nothing flows, that is the only word on whether there is sound.
#[test]
fn a_service_that_does_not_answer_is_told() {
    let mut c = Computer::with(settings());
    c.run(5_000);
    c.service = false;
    c.hear(Heard::Devices { service: true });
    c.run(SURE + 2 * QUICK);
    assert_eq!(c.faults(), [Some(Fault::AudioService)]);
}
