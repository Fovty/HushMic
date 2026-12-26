// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

use super::*;
use hushmic_denoiser::Denoiser;
use hushmic_engine::{AdaptiveEngine, Pinned, Tier};
use std::sync::Mutex;

/// Lets the microphone through unchanged, as late as the models do: what is
/// heard tells when it was said.
type Plain = AdaptiveEngine<Denoiser, Pinned>;

fn plain() -> Plain {
    AdaptiveEngine::new(None, None, Pinned(Tier::Raw))
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

const MS: i64 = SECOND / 1000;
/// The output asks for 5 ms at a time.
const PIECE: usize = 240;

/// Both threads and their devices in one: the microphone's packets come
/// every 10 ms, a few ms after they were said, the output asks every 5 ms.
struct Line {
    voice: Voice<Plain>,
    now: i64,
    /// What the microphone hears at a time.
    said: Box<dyn Fn(i64) -> f32>,
    /// The next packet's first sample is said then.
    mic: Option<i64>,
    /// Its driver says when, and that much too late.
    stamps: bool,
    off: i64,
    out: Option<i64>,
    /// What went out, and when it was asked for.
    heard: Vec<(i64, [f32; PIECE])>,
    /// The output played nothing so far.
    quiet: bool,
}

impl Line {
    fn new(said: impl Fn(i64) -> f32 + 'static) -> Line {
        let voice = Voice::new();
        voice.desk.pump(HopPump::new(plain(), None));
        Line {
            voice,
            now: 100 * SECOND,
            said: Box::new(said),
            mic: None,
            stamps: true,
            off: 0,
            out: None,
            heard: Vec::new(),
            quiet: true,
        }
    }

    fn set(&self, mode: Mode) {
        self.voice.controls.set(mode, 100.0, None, self.now);
    }

    fn mic_begins(&mut self) {
        self.voice.inlet.begin(self.now);
        self.mic = Some(self.now);
    }

    fn mic_ends(&mut self) {
        self.voice.inlet.end();
        self.mic = None;
    }

    fn out_begins(&mut self) {
        self.voice.outlet.begin();
        self.out = Some(self.now + 2 * MS);
        self.quiet = true;
    }

    /// It was stopped for a moment, where one plays.
    fn out_goes_on(&mut self) {
        if self.out.is_some() {
            self.voice.outlet.go_on();
            self.out = Some(self.now + 2 * MS);
            self.quiet = true;
        }
    }

    /// Lets time pass, half a millisecond at a time.
    fn run(&mut self, time: i64) {
        let end = self.now + time;
        while self.now < end {
            self.now += MS / 2;
            self.mic_turn(self.now);
            self.out_turn(self.now);
        }
    }

    /// A packet is there 3 ms after its last sample was said.
    fn mic_turn(&mut self, now: i64) {
        let inlet = &mut self.voice.inlet;
        while let Some(first) = self.mic.filter(|first| first + 13 * MS <= now) {
            let packet: [f32; HOP] =
                std::array::from_fn(|k| (self.said)(first + drift::time(k as i64)));
            let heard = self.stamps.then_some(first + self.off);
            inlet.take(HOP, Some(&packet), heard, now);
            self.mic = Some(first + 10 * MS);
        }
        inlet.woke();
        while inlet.hop(now) {}
    }

    fn out_turn(&mut self, now: i64) {
        while let Some(at) = self.out.filter(|at| *at <= now) {
            let mut piece = [f32::NAN; PIECE];
            self.voice.outlet.fill(&mut piece, now);
            self.heard.push((now, piece));
            self.out = Some(at + 5 * MS);
        }
    }

    fn sound(&self) -> Vec<f32> {
        self.heard.iter().flat_map(|(_, p)| *p).collect()
    }
}

fn tone(t: i64) -> f32 {
    (t as f64 / SECOND as f64 * 100.0 * std::f64::consts::TAU).sin() as f32 * 0.5
}

/// The largest step from one sample to the next.
fn step(sound: &[f32]) -> f32 {
    let steps = sound.windows(2).map(|w| (w[1] - w[0]).abs());
    steps.fold(0.0, f32::max)
}

#[test]
fn the_voice_comes_through_in_time() {
    let mut line = Line::new(tone);
    line.set(Mode::Suppress);
    line.mic_begins();
    line.out_begins();
    line.run(2 * SECOND);
    let sound = line.sound();
    let first = sound.iter().position(|s| s.abs() > 0.01).unwrap();
    // The engine's 50 ms, the queue's 20, a packet, a piece and what the
    // driver takes.
    let ms = first as f64 / 48.0;
    assert!((70.0..100.0).contains(&ms), "first heard after {ms:.0} ms");
    assert!(step(&sound) < 0.0066, "a click"); // a tone's own step
    let loudest = sound[24_000..].iter().fold(0f32, |m, s| m.max(s.abs()));
    assert!((loudest - 0.5).abs() < 0.002, "{loudest}");

    let n = &line.voice.numbers;
    let queued = n.queued.load(Relaxed) as f32 / 48.0;
    assert!((20.0..45.0).contains(&queued), "{queued} ms");
    assert_eq!((n.gaps.load(Relaxed), n.lost.load(Relaxed)), (0, 0));
    assert!((198..=200).contains(&n.hops.load(Relaxed)));
}

/// Whatever else happens: once muted (and faded within 5 ms) the output is
/// exactly zero, and what was said while muted is never heard, not when it
/// is open again either.
#[test]
fn never_a_sound_while_muted() {
    const SAID_MUTED: f32 = 0.9;
    const SAID_OPEN: f32 = 0.3;
    let mut heard_open = 0;
    for seed in 1..=20 {
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15u64.wrapping_mul(seed));
        // Muted from the start; who speaks says louder what is private.
        let switches = Arc::new(Mutex::new(vec![(0, true)]));
        let muted_at = {
            let switches = Arc::clone(&switches);
            move |t: i64| {
                let s = switches.lock().unwrap();
                s.iter().rev().find(|(at, _)| *at <= t).unwrap().1
            }
        };
        let muted = muted_at.clone();
        let mut line = Line::new(move |t| if muted(t) { SAID_MUTED } else { SAID_OPEN });
        let mut now_muted = true;
        for _ in 0..120 {
            match dice.roll(10) {
                0..=2 => {
                    now_muted = !now_muted;
                    line.set(match (now_muted, dice.roll(2)) {
                        (true, _) => Mode::Mute,
                        (_, 0) => Mode::Bypass,
                        _ => Mode::Suppress,
                    });
                    switches.lock().unwrap().push((line.now, now_muted));
                }
                3 => line.mic_begins(), // another device, or the same again
                4 => line.mic_ends(),
                5 => line.out_begins(),
                6 => line.out = None,
                7 => line.voice.desk.engine(plain()),
                8 => line.out_goes_on(),
                _ => line.stamps = !line.stamps,
            }
            // One of the threads may stand still meanwhile.
            let still = dice.roll(6);
            let time = [1, 7, 40, 120, 300][dice.roll(5) as usize] * MS;
            let (mic, out) = (line.mic, line.out);
            if still == 0 {
                line.mic = None;
            } else if still == 1 {
                line.out = None;
            }
            line.run(time);
            if still == 0 {
                line.mic = mic;
            } else if still == 1 {
                line.out = out;
            }
            for (at, piece) in std::mem::take(&mut line.heard) {
                let loudest = piece.iter().fold(0f32, |m, s| m.max(s.abs()));
                assert!(loudest < SAID_OPEN * 1.1, "{loudest} heard, seed {seed}");
                heard_open += (loudest > SAID_OPEN * 0.9) as usize;
                // Silent at once where nothing played, else after one piece.
                if muted_at(at) && line.quiet {
                    assert!(piece.iter().all(|s| s.to_bits() == 0), "seed {seed}");
                }
                line.quiet = muted_at(at);
            }
        }
    }
    // It does get through: five seconds of it at least.
    assert!(heard_open > 1_000, "{heard_open}");
}

/// An output begins, or goes on, and has yet to ask for its first frames
/// when HushMic is muted: not even a fade gets out of what came in since.
#[test]
fn muted_before_the_first_frames_of_an_output() {
    for begins in [Line::out_begins, Line::out_goes_on] {
        let mut line = Line::new(tone);
        line.set(Mode::Suppress);
        line.mic_begins();
        line.out_begins();
        line.run(SECOND);
        assert!(line.sound().iter().any(|s| *s > 0.4));
        begins(&mut line);
        line.heard.clear();
        line.out = Some(line.now + 100 * MS);
        line.run(100 * MS - MS);
        line.set(Mode::Mute);
        line.run(100 * MS);
        assert!(line.heard.len() > 10);
        assert!(line.sound().iter().all(|s| *s == 0.0));
    }
}

/// Muted, then unmuted with nothing open; or never muted at all: a program
/// that starts to record hears the first word as early as it can be.
#[test]
fn a_start_after_an_unmute_is_as_quick_as_any() {
    let first_heard = |before: fn(&mut Line)| {
        let mut line = Line::new(|_| 0.3);
        before(&mut line);
        line.set(Mode::Suppress);
        line.run(20 * MS);
        line.heard.clear();
        // The microphone or the output, whichever is quicker.
        line.out_begins();
        line.run(30 * MS);
        line.mic_begins();
        line.run(SECOND);
        line.sound().iter().position(|s| *s > 0.1).unwrap()
    };
    let fresh = first_heard(|_| {});
    let muted_before = first_heard(|line| {
        line.set(Mode::Suppress);
        line.mic_begins();
        line.out_begins();
        line.run(SECOND);
        line.set(Mode::Mute);
        line.run(SECOND);
        line.mic_ends();
        line.out = None;
    });
    assert_eq!(fresh, muted_before);
    assert!(fresh < 5_760, "{fresh} samples"); // 120 ms, 30 of them no microphone
}

/// Not the raw microphone, and nothing that piles up meanwhile.
#[test]
fn without_an_engine_there_is_silence() {
    let mut line = Line::new(|_| 0.3);
    line.voice.desk = Arc::new(Desk::default());
    line.voice.inlet.desk = Arc::clone(&line.voice.desk);
    line.set(Mode::Bypass);
    line.mic_begins();
    line.out_begins();
    line.run(SECOND);
    assert!(line.sound().iter().all(|s| s.to_bits() == 0));
    assert_eq!(line.voice.inlet.waiting(), 0);
    // It comes: heard from here on, and nothing of before.
    line.voice.desk.pump(HopPump::new(plain(), None));
    line.heard.clear();
    line.run(SECOND);
    let first = line.sound().iter().position(|s| *s > 0.1).unwrap();
    assert!((3_000..5_000).contains(&first), "{first}");
}

#[test]
fn another_engine_takes_over_without_a_click() {
    let mut line = Line::new(tone);
    line.set(Mode::Suppress);
    line.mic_begins();
    line.out_begins();
    line.run(SECOND);
    line.heard.clear();
    assert!(line.voice.desk.clear());
    line.voice.desk.engine(plain());
    assert!(!line.voice.desk.clear());
    line.run(SECOND);
    let sound = line.sound();
    // The old one fades within a hop, the new one starts from nothing, its
    // 50 ms later. (Here it lets the tone in at once; the models do not.)
    let silent = sound.windows(2).filter(|w| w[0].abs() + w[1].abs() < 1e-4);
    let silent = silent.count() as f32 / 48.0;
    assert!((49.0..52.0).contains(&silent), "{silent} ms");
    let end = sound.iter().position(|s| s.abs() < 1e-6).unwrap();
    assert!(step(&sound[..end + 480]) < 0.0066 + 1.0 / 480.0);
    assert_eq!(line.voice.numbers.gaps.load(Relaxed), 0);
    assert!(line.voice.desk.clear());
}

// --- what the engine is told ------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
enum Told {
    Mode(hushmic_denoiser::Mode),
    Attn(f32),
    Lag(u32),
    Reset,
    Hop,
}

/// Writes down what it is told, and its own end.
struct Notes(u32, Arc<Mutex<Vec<(u32, Told)>>>, Arc<Mutex<Vec<u32>>>);

impl HopEngine for Notes {
    fn process_hop(&mut self, i: &[f32; HOP], o: &mut [f32; HOP]) -> Result<(), String> {
        *o = *i;
        self.note(Told::Hop);
        Ok(())
    }
    fn reset(&mut self) {
        self.note(Told::Reset);
    }
    fn set_mode(&mut self, mode: hushmic_denoiser::Mode) {
        self.note(Told::Mode(mode));
    }
    fn set_attenuation_limit_db(&mut self, db: f32) {
        self.note(Told::Attn(db));
    }
    fn set_lag_hops(&mut self, hops: u32) {
        self.note(Told::Lag(hops));
    }
}

impl Notes {
    fn note(&self, t: Told) {
        self.1.lock().unwrap().push((self.0, t));
    }
}

impl Drop for Notes {
    fn drop(&mut self) {
        self.2.lock().unwrap().push(self.0);
    }
}

struct Book {
    voice: Voice<Notes>,
    told: Arc<Mutex<Vec<(u32, Told)>>>,
    dropped: Arc<Mutex<Vec<u32>>>,
}

impl Book {
    fn new() -> Book {
        let voice = Voice::new();
        let book = Book {
            voice,
            told: Default::default(),
            dropped: Default::default(),
        };
        book.voice.desk.pump(HopPump::new(book.engine(1), None));
        book
    }

    fn engine(&self, name: u32) -> Notes {
        Notes(name, Arc::clone(&self.told), Arc::clone(&self.dropped))
    }

    fn told(&self) -> Vec<(u32, Told)> {
        std::mem::take(&mut self.told.lock().unwrap())
    }

    fn dropped(&self) -> Vec<u32> {
        self.dropped.lock().unwrap().clone()
    }

    fn take(&mut self, hops: usize) {
        for _ in 0..hops {
            self.voice.inlet.take(HOP, Some(&[0.1; HOP]), None, 0);
        }
    }

    fn lags(&self) -> Vec<u32> {
        let lag = |(_, t)| match t {
            Told::Lag(n) => Some(n),
            _ => None,
        };
        self.told().into_iter().filter_map(lag).collect()
    }
}

#[test]
fn controls_reach_the_engine_before_the_next_hop() {
    use hushmic_denoiser::Mode as M;
    let mut b = Book::new();
    b.voice.inlet.begin(0);
    let told = b.told();
    assert_eq!(told[0], (1, Told::Mode(M::Mute)), "until it is told");
    assert!(told.contains(&(1, Told::Reset)));

    b.voice.controls.set(Mode::Suppress, 24.0, Some(-50.0), 0);
    b.take(1);
    assert!(b.voice.inlet.hop(0));
    let all = [
        Told::Mode(M::Process),
        Told::Attn(24.0),
        Told::Lag(0),
        Told::Hop,
    ];
    assert_eq!(b.told(), all.map(|t| (1, t)));
    // The same again is nothing new.
    b.voice.controls.set(Mode::Suppress, 24.0, Some(-50.0), 0);
    b.take(1);
    b.voice.inlet.hop(0);
    assert_eq!(b.told(), [(1, Told::Lag(0)), (1, Told::Hop)]);
    b.voice.controls.set(Mode::Bypass, 24.0, Some(-50.0), 0);
    b.take(1);
    b.voice.inlet.hop(0);
    assert_eq!(b.told()[0], (1, Told::Mode(M::Bypass)));

    // An engine that takes over knows them before its first hop.
    b.voice.controls.mute();
    b.voice.desk.engine(b.engine(2));
    b.take(2);
    b.voice.inlet.woke();
    while b.voice.inlet.hop(0) {}
    let told = b.told();
    let second: Vec<_> = told.iter().filter(|t| t.0 == 2).map(|t| t.1).collect();
    assert_eq!(told[0], (1, Told::Mode(M::Mute)));
    assert_eq!(second[..2], [Told::Attn(24.0), Told::Mode(M::Mute)]);
    assert_eq!(second.last(), Some(&Told::Hop));
}

/// Engines come faster than hops, or while nothing flows.
#[test]
fn of_several_engines_the_newest_runs_and_the_others_are_dropped_elsewhere() {
    let mut b = Book::new();
    // Nobody took the first yet.
    b.voice.desk.engine(b.engine(2));
    assert_eq!(b.dropped(), [1]);
    b.voice.inlet.renew();
    assert!(b.voice.desk.clear());
    b.told();
    b.take(3);
    b.voice.inlet.hop(0);
    assert_eq!(b.told().last(), Some(&(2, Told::Hop)));
    for name in 3..6 {
        b.voice.desk.engine(b.engine(name));
    }
    assert_eq!(b.dropped(), [1, 3, 4]);
    b.voice.inlet.hop(0); // the last of the second
    b.voice.inlet.hop(0);
    assert_eq!(b.told().last(), Some(&(5, Told::Hop)));
    assert_eq!(b.dropped(), [1, 3, 4], "not on this thread");
    assert!(b.voice.desk.clear());
    assert_eq!(b.dropped(), [1, 3, 4, 2]);
}

/// Three hops at once every 30 ms are how the microphone works. Hops that
/// come while the engine still works on others are a backlog.
#[test]
fn lumps_are_no_lag() {
    let mut b = Book::new();
    b.voice.inlet.begin(0);
    b.told();
    for _ in 0..5 {
        b.take(3);
        b.voice.inlet.woke();
        while b.voice.inlet.hop(0) {}
    }
    assert_eq!(b.lags(), [0; 15]);

    b.take(1);
    b.voice.inlet.woke();
    for _ in 0..6 {
        assert!(b.voice.inlet.hop(0));
        b.take(2); // the engine took 20 ms
    }
    let lags = b.lags();
    assert_eq!(lags[0], 0);
    assert!(lags.windows(2).all(|w| w[1] > w[0]), "{lags:?}");
}

#[test]
fn a_backlog_nobody_could_use_is_dropped_and_counted() {
    let mut b = Book::new();
    b.voice.inlet.begin(0);
    b.take(100);
    assert_eq!(b.voice.numbers.lost.load(Relaxed), 0);
    b.take(3);
    assert_eq!(b.voice.numbers.lost.load(Relaxed), 1);
    assert_eq!(b.voice.inlet.waiting(), 3, "the newest are kept");
}

/// Packets of any size, silent ones too.
#[test]
fn odd_packets_make_whole_hops() {
    let mut b = Book::new();
    b.voice.inlet.begin(0);
    b.told();
    let mut hops = 0;
    for frames in [448usize, 448, 441, 1056, 7, 0, 480, 100] {
        let silent = frames == 441;
        let sound = vec![0.1; frames];
        b.voice
            .inlet
            .take(frames, (!silent).then_some(&sound[..]), None, 0);
        b.voice.inlet.woke();
        while b.voice.inlet.hop(0) {
            hops += 1;
        }
    }
    assert_eq!(hops, (448 + 448 + 441 + 1056 + 7 + 480 + 100) / HOP);
}

#[test]
fn an_end_is_in_one_place_at_a_time() {
    let garage = Arc::new(Garage::new(1));
    let first = garage.take(Duration::ZERO).unwrap();
    assert_eq!(*first, 1);
    assert!(garage.take(Duration::from_millis(1)).is_none());
    assert!(garage.try_take().is_none());
    assert!(!garage.visit(|_| panic!("it is not here")));
    let other = Arc::clone(&garage);
    let next = std::thread::spawn(move || {
        let mut taken = other.take(Duration::from_secs(60)).unwrap();
        *taken += 1;
    });
    drop(first);
    next.join().unwrap();
    assert!(garage.visit(|n| *n += 1));
    assert_eq!(*garage.try_take().unwrap(), 3);
    assert_eq!(*garage.try_take().unwrap(), 3, "it is back");
}

/// Nobody records, only the window listens. The user mutes and unmutes
/// meanwhile: a program that begins to record later hears the voice at once.
#[test]
fn unmuted_while_only_the_window_listens() {
    let first_heard = |toggle: bool, phase: i64| {
        let mut line = Line::new(|_| 0.3);
        line.set(Mode::Suppress);
        line.mic_begins();
        line.run(3 * SECOND / 2); // the queue is full after one
        if toggle {
            line.set(Mode::Mute);
            line.run(SECOND / 10);
            line.set(Mode::Suppress);
        }
        line.run(SECOND + phase * MS / 2);
        assert_eq!(line.voice.numbers.lost.load(Relaxed), 0, "nobody missed it");
        line.out_begins();
        line.run(SECOND / 2);
        line.sound().iter().position(|s| *s > 0.1).unwrap()
    };
    // Wherever the output begins between two packets.
    for phase in [0, 5, 9, 14, 19] {
        let (toggled, not) = (first_heard(true, phase), first_heard(false, phase));
        assert!(toggled < 2_400, "{toggled} samples, phase {phase}");
        assert!(toggled <= not + 480, "{toggled}, {not}, phase {phase}");
    }
}

/// The microphone brings nothing for a while, and what was said meanwhile is
/// lost: a headset out of reach. Unmuted in that time, the voice is heard as
/// soon as it brings something again.
#[test]
fn unmuted_while_the_microphone_brings_nothing() {
    let mut line = Line::new(|_| 0.3);
    line.set(Mode::Mute);
    line.mic_begins();
    line.out_begins();
    line.run(SECOND);
    line.mic = None;
    line.run(SECOND);
    line.set(Mode::Suppress);
    line.run(SECOND);
    assert!(line.sound().iter().all(|s| s.to_bits() == 0));
    line.heard.clear();
    line.mic = Some(line.now);
    line.run(SECOND);
    let first = line.sound().iter().position(|s| *s > 0.1).unwrap();
    assert!(first < 5_760, "{first} samples"); // 120 ms, as at any start
}

/// Whatever was before: where nobody is muted and both ends run, the voice
/// is heard again, and nothing of what was said while muted.
#[test]
fn it_is_heard_again_whatever_was_before() {
    const SAID_MUTED: f32 = 0.9;
    const SAID_OPEN: f32 = 0.3;
    for seed in 1..=3 {
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15u64.wrapping_mul(seed));
        let switches = Arc::new(Mutex::new(vec![(0, true)]));
        let muted_at = {
            let switches = Arc::clone(&switches);
            move |t: i64| {
                let s = switches.lock().unwrap();
                s.iter().rev().find(|(at, _)| *at <= t).unwrap().1
            }
        };
        let mut line = Line::new(move |t| if muted_at(t) { SAID_MUTED } else { SAID_OPEN });
        let set = |line: &mut Line, mute: bool| {
            line.set(if mute { Mode::Mute } else { Mode::Suppress });
            switches.lock().unwrap().push((line.now, mute));
        };
        for round in 0..15 {
            for _ in 0..dice.roll(6) {
                match dice.roll(7) {
                    0 => set(&mut line, true),
                    1 => set(&mut line, false),
                    2 => line.mic_begins(),
                    3 => line.mic_ends(),
                    4 => line.out_begins(),
                    5 => line.out = None, // nobody reads, or its thread stands still
                    _ => line.out_goes_on(),
                }
                line.run([1, 40, 300, 1_100, 2_500][dice.roll(5) as usize] * MS);
            }
            set(&mut line, false);
            if line.mic.is_none() {
                line.mic_begins();
            }
            let stood_still = line.out.is_none() && dice.roll(2) == 0;
            if stood_still {
                line.out = Some(line.now);
            } else if line.out.is_none() {
                line.out_begins();
            }
            // What the queue holds is old, and is skipped after a second.
            line.run(if stood_still { 2_000 } else { 200 } * MS);
            for (_, piece) in std::mem::take(&mut line.heard) {
                let loudest = piece.iter().fold(0f32, |m, s| m.max(s.abs()));
                assert!(
                    loudest < SAID_OPEN * 1.15,
                    "{loudest}, seed {seed}, round {round}"
                );
            }
            line.run(20 * MS);
            let heard = line.sound().iter().all(|s| *s > SAID_OPEN * 0.9);
            assert!(heard, "silent, seed {seed}, round {round}, {stood_still}");
        }
    }
}

/// The output's thread stands still for longer than the queue holds, again
/// and again: nothing breaks, and the voice is in time again soon.
#[test]
fn an_output_that_stands_still_again_and_again() {
    for (still, runs) in [
        (1_100, 20),
        (3_000, 5),
        (3_000, 20),
        (3_000, 300),
        (3_000, 900),
    ] {
        let mut line = Line::new(|_| 0.3);
        line.set(Mode::Suppress);
        line.mic_begins();
        line.out_begins();
        line.run(SECOND);
        for _ in 0..4 {
            line.out = None;
            line.run(still * MS);
            line.out = Some(line.now);
            line.run(runs * MS);
        }
        line.run(5 * SECOND);
        let waits = line.voice.numbers.queued.load(Relaxed) as f32 / 48.0;
        assert!(waits < 60.0, "{waits} ms after {still} and {runs} ms");
    }
}

/// What is quieter than the noise gate's threshold is silence.
#[test]
fn the_noise_gate_is_set() {
    for (gate_db, heard) in [(None, true), (Some(-60.0), true), (Some(-10.0), false)] {
        let mut b = Book::new();
        b.voice.controls.set(Mode::Suppress, 100.0, gate_db, 0);
        b.voice.inlet.begin(0);
        b.voice.outlet.begin();
        let mut piece = [f32::NAN; HOP];
        for k in 1..100 {
            let now = k * 10 * MS;
            b.voice.inlet.take(HOP, Some(&[0.1; HOP]), None, now);
            b.voice.inlet.woke();
            while b.voice.inlet.hop(now) {}
            b.voice.outlet.fill(&mut piece, now + MS);
        }
        assert_eq!(piece[0] > 0.09, heard, "{gate_db:?}: {}", piece[0]);
    }
}

/// Another microphone: not a sample of the last one is left in front of it.
#[test]
fn a_new_stream_begins_with_its_own_sound() {
    let mut b = Book::new();
    b.voice.inlet.begin(0);
    b.voice.inlet.take(HOP - 1, Some(&[0.9; HOP - 1]), None, 0);
    b.voice.inlet.end();
    b.voice.inlet.begin(0);
    b.voice.inlet.take(HOP - 1, Some(&[0.1; HOP - 1]), None, 0);
    assert_eq!(b.voice.inlet.waiting(), 0);
}

/// A packet that Windows flags as silent has no samples of its own: what the
/// buffer held before is not heard once more.
#[test]
fn a_silent_packet_is_silence() {
    let mut line = Line::new(|_| 0.5);
    line.set(Mode::Bypass);
    line.mic_begins();
    line.out_begins();
    line.run(3 * SECOND);
    let mut next = line.mic.take().unwrap();
    line.heard.clear();
    for _ in 0..100 {
        next += 10 * MS;
        line.run(10 * MS);
        line.voice.inlet.take(HOP, None, Some(next), line.now);
    }
    let last = &line.sound()[24_000..];
    assert!(last.iter().all(|s| s.abs() < 1e-6), "the old sound again");
    assert_eq!(line.voice.numbers.gaps.load(Relaxed), 0);
}

/// Some drivers' time stamps lie years off. Neither is anything heard then
/// that was said while muted, nor does an unmute wait for that time.
#[test]
fn wrong_time_stamps_do_not_matter() {
    for off in [-3_600, -10, 10, 3_600] {
        let mut line = Line::new(tone);
        line.set(Mode::Suppress);
        line.mic_begins();
        line.out_begins();
        line.off = off * SECOND;
        line.run(SECOND);
        line.set(Mode::Mute);
        line.said = Box::new(|_| 0.9);
        line.run(SECOND);
        line.set(Mode::Suppress);
        line.said = Box::new(|_| 0.3);
        line.heard.clear();
        line.run(SECOND);
        let sound = line.sound();
        let first = sound.iter().position(|s| *s > 0.29).unwrap_or(usize::MAX);
        assert!(first < 9_600, "{off} s off: heard after {first} samples");
        let loudest = sound.iter().fold(0f32, |m, s| m.max(*s));
        assert!(loudest < 0.33, "{off} s off: {loudest}, said while muted");
    }
}
