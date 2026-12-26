// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

use super::*;

/// Chance that is the same in every run.
struct Dice(u64);

impl Dice {
    /// 0 to 1.
    fn roll(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as f64 / (1u64 << 31) as f64
    }

    /// How late a thread wakes, in ms: mostly a little, now and then much.
    fn late(&mut self, (usual, most): (f64, f64)) -> f64 {
        (-usual * (1.0 - self.roll()).ln()).min(most)
    }
}

/// Two devices, and threads that are not always on time.
#[derive(Clone, Copy, Debug)]
struct World {
    /// How far each clock is off, parts per million.
    mic_ppm: f64,
    out_ppm: f64,
    /// Hops the microphone hands over at once, and frames the output takes.
    lump: usize,
    piece: usize,
    /// How late each thread wakes: usually, at most (ms).
    mic_late: (f64, f64),
    out_late: (f64, f64),
    /// The microphone says when it heard its samples. Otherwise the thread
    /// takes the time it got them.
    stamps: bool,
    /// The engine's time for a hop, ms.
    engine: f64,
    /// (from, to) in seconds: the microphone's thread, the output's, stand
    /// still; the microphone loses what it hears.
    mic_stalls: (f64, f64),
    out_stalls: (f64, f64),
    mic_loses: (f64, f64),
}

const CALM: World = World {
    mic_ppm: 0.0,
    out_ppm: 0.0,
    lump: 1,
    piece: 240,
    mic_late: (0.1, 1.0),
    out_late: (0.05, 0.5),
    stamps: true,
    engine: 3.0,
    mic_stalls: (0.0, 0.0),
    out_stalls: (0.0, 0.0),
    mic_loses: (0.0, 0.0),
};

const BUSY: World = World {
    mic_late: (0.8, 9.0),
    out_late: (0.4, 5.0),
    ..CALM
};

/// The reading end under test: the whole [`Matcher`], or [`Pace`] alone.
trait End {
    /// Hop number `k` of the microphone's sound (some may be missing).
    fn push(&mut self, k: i64, heard: i64, now: i64);
    fn pull(&mut self, n: usize, now: i64);
}

const HOP: usize = 480;

fn hns(ms: f64) -> i64 {
    (ms * 10_000.0) as i64
}

fn live<E: End>(world: World, seconds: f64, end: &mut E, mut look: impl FnMut(f64, &mut E)) {
    let mut dice = Dice(7);
    let second = |frame: f64, ppm: f64| frame / RATE as f64 / (1.0 + ppm * 1e-6);
    let within = |t: f64, (from, to): (f64, f64)| t >= from && t < to;
    // The hops on their way: number, when they are pushed, when they were
    // heard, all in seconds.
    let mut coming = std::collections::VecDeque::<(i64, f64, f64)>::new();
    let (mut lumps, mut free) = (0i64, 0.0f64);
    let mut frames_out = 0usize;
    let mut woke = 0.0f64;
    loop {
        let due = second(frames_out as f64, world.out_ppm);
        if due >= seconds {
            break;
        }
        // An output that stands still loses its time, it does not catch up.
        if within(due, world.out_stalls) {
            frames_out += world.piece;
            continue;
        }
        woke = woke.max(due + dice.late(world.out_late) / 1e3);
        while coming.back().is_none_or(|c| c.1 <= woke) {
            let hops = world.lump as i64;
            let last = second(((lumps + 1) * hops) as f64 * HOP as f64, world.mic_ppm);
            let mut got = last + 0.001 + dice.late(world.mic_late) / 1e3;
            if within(got, world.mic_stalls) {
                got = world.mic_stalls.1;
            }
            for k in lumps * hops..(lumps + 1) * hops {
                let heard = second((k + 1) as f64 * HOP as f64, world.mic_ppm);
                free = free.max(got) + world.engine / 1e3;
                if !within(heard, world.mic_loses) {
                    let says = if world.stamps {
                        heard + (dice.roll() - 0.5) * 40e-6
                    } else {
                        got - (last - heard)
                    };
                    coming.push_back((k, free, says));
                }
            }
            lumps += 1;
        }
        while coming.front().is_some_and(|c| c.1 <= woke) {
            let (k, pushed, heard) = coming.pop_front().unwrap();
            end.push(k, hns(heard * 1e3), hns(pushed * 1e3));
        }
        end.pull(world.piece, hns(woke * 1e3));
        frames_out += world.piece;
        look(woke, end);
    }
}

/// [`Pace`] with a queue that only counts.
struct Counts {
    pace: Pace,
    pushed: i64,
    read: i64,
    part: f64,
    mic: i64,
    slowest: i64,
    jumps: Vec<i64>,
    /// The least left after a pull since somebody last looked.
    left: i64,
}

impl Counts {
    fn new() -> Counts {
        Counts {
            pace: Pace::new(),
            pushed: 0,
            read: 0,
            part: 0.0,
            mic: 0,
            slowest: i64::MIN,
            jumps: Vec::new(),
            left: i64::MAX,
        }
    }
}

impl End for Counts {
    fn push(&mut self, _: i64, heard: i64, now: i64) {
        self.slowest = self.slowest.max(now - time(self.pushed));
        self.pushed += HOP as i64;
        self.mic = heard - time(self.pushed);
    }

    fn pull(&mut self, n: usize, now: i64) {
        let queue = Queue {
            read: self.read,
            ready: (self.pushed - self.read) as usize,
            mic: self.mic,
            slowest: std::mem::replace(&mut self.slowest, i64::MIN),
            rests: false,
        };
        match self.pace.step(n, &queue, now) {
            Step::Wait => {}
            Step::Last => {
                self.read = self.pushed;
                self.part = 0.0;
            }
            Step::Play {
                jump, speed, slope, ..
            } => {
                self.left = self.left.min(queue.ready as i64 - n as i64);
                if jump != 0 {
                    self.read += jump;
                    self.pace.jumped(Some(jump));
                    self.jumps.push(jump);
                }
                let n = n as f64;
                self.part += n * speed + slope * n * (n - 1.0) / 2.0;
                self.read += self.part.floor() as i64;
                self.part -= self.part.floor();
                assert!(self.read <= self.pushed + 1, "read what was not there");
            }
        }
    }
}

/// A look at a run, twice a second.
#[derive(Clone, Copy, Debug)]
struct Look {
    at: f64,
    /// Parts per million off the speed the two clocks ask for.
    off: f64,
    /// The least left in the queue after a piece was read.
    left: i64,
}

/// A run of counts alone.
fn count(world: World, seconds: f64) -> (Counts, Vec<Look>) {
    let right = (1.0 + world.mic_ppm * 1e-6) / (1.0 + world.out_ppm * 1e-6);
    let mut looks = Vec::new();
    let mut end = Counts::new();
    let mut next = 0.0;
    live(world, seconds, &mut end, |at, end| {
        if at >= next && end.pace.playing {
            next = at + 0.5;
            looks.push(Look {
                at,
                off: (end.pace.speed - right) * 1e6,
                left: std::mem::replace(&mut end.left, i64::MAX),
            });
        }
    });
    (end, looks)
}

/// The largest a look says of `what` from `from` seconds on.
fn most(looks: &[Look], from: f64, what: impl Fn(&Look) -> f64) -> f64 {
    let late = looks.iter().filter(|l| l.at >= from);
    late.map(what).fold(f64::MIN, f64::max)
}

/// Every pair of clocks that may meet, on a calm computer and on a busy
/// one: never dry, the speed soon right and then still.
#[test]
fn two_clocks_in_step() {
    for (mic_ppm, out_ppm) in [
        (0.0, 0.0),
        (3.0, 0.0),
        (100.0, -20.0),
        (500.0, 0.0),
        (-500.0, 0.0),
        (0.0, 500.0),
    ] {
        for (lump, piece) in [(1, 240), (1, 144), (1, 480), (2, 480), (3, 240)] {
            for (busy, stamps) in [(false, true), (false, false), (true, true), (true, false)] {
                let world = World {
                    mic_ppm,
                    out_ppm,
                    lump,
                    piece,
                    stamps,
                    ..if busy { BUSY } else { CALM }
                };
                in_step(world, 300.0);
            }
        }
    }
}

/// The same for an hour, with the clocks far apart and nearly alike.
#[test]
fn an_hour_with_two_clocks() {
    for (mic_ppm, out_ppm) in [(500.0, 0.0), (0.0, 500.0), (7.0, 0.0)] {
        in_step(
            World {
                mic_ppm,
                out_ppm,
                ..BUSY
            },
            3600.0,
        );
    }
}

fn in_step(world: World, seconds: f64) {
    let (end, looks) = count(world, seconds);
    let off = |from| most(&looks, from, |l| l.off.abs());
    assert_eq!(end.pace.gaps, 0, "{world:?}");
    // No pitch to hear on the way there either: 1.4 cents.
    assert!(off(0.0) < 800.0, "{:.0} ppm off, {world:?}", off(0.0));
    // Right within 20 s. (A queue longer than it has to be is read 100
    // millionths faster; without the microphone's own times its clock is
    // only guessed from when a thread woke.)
    let still = if world.stamps { 160.0 } else { 300.0 };
    assert!(off(20.0) < still, "{:.0} ppm off, {world:?}", off(20.0));
    if world.stamps && world.mic_late == CALM.mic_late {
        assert!(off(30.0) < 30.0, "{:.0} ppm off, {world:?}", off(30.0));
    }
    let least = -most(&looks, 1.0, |l| -(l.left as f64));
    assert!(least >= 400.0, "{least} left, {world:?}");
    // One cut at most, and only where threads are late.
    let cuts = (world.mic_late != CALM.mic_late) as usize;
    assert!(end.jumps.len() <= cuts, "{:?} {world:?}", end.jumps);
}

/// How long a queue is after a time: what is left at its worst moment.
#[test]
fn the_queue_is_as_long_as_it_has_to_be() {
    for (world, from, to) in [
        // 20 ms and what the two threads' packets bring with them.
        (CALM, 700, 1500),
        (World { lump: 3, ..CALM }, 700, 1500),
        (World { piece: 480, ..CALM }, 700, 1500),
    ] {
        let (_, looks) = count(world, 120.0);
        for l in looks.iter().filter(|l| l.at > 1.0) {
            assert!((from..to).contains(&l.left), "{l:?} {world:?}");
        }
    }
}

/// The output's thread, or its device, stood still: what came in meanwhile
/// would stay as delay. One cut takes it away.
#[test]
fn a_stall_of_the_output_is_cut_out_once() {
    for stall in [0.03, 0.08, 0.6] {
        let world = World {
            mic_ppm: 40.0,
            out_stalls: (30.0, 30.0 + stall),
            ..CALM
        };
        let (end, looks) = count(world, 60.0);
        assert_eq!(end.pace.gaps, 0, "{stall}");
        assert_eq!(end.jumps.len(), 1, "{stall}: {:?}", end.jumps);
        let cut = end.jumps[0] as f64 / RATE as f64;
        assert!((cut - stall).abs() < 0.01, "{cut} s cut of {stall}");
        assert!(most(&looks, 32.0, |l| l.left as f64) < 1500.0);
        assert!(most(&looks, 20.0, |l| l.off.abs()) < 60.0);
    }
}

/// Five milliseconds too much are no reason to cut.
#[test]
fn a_small_stall_is_bent_away() {
    let world = World {
        out_stalls: (30.0, 30.005),
        ..CALM
    };
    let (end, looks) = count(world, 60.0);
    assert_eq!((end.pace.gaps, end.jumps.len()), (0, 0));
    assert!(most(&looks, 29.0, |l| l.off) > 300.0, "it corrects");
    assert!(most(&looks, 29.0, |l| l.off) <= 830.0, "unheard");
    assert!(most(&looks, 45.0, |l| l.off.abs()) < 60.0, "and is done");
}

/// The microphone lost a piece: the queue is that much shorter, and gets
/// its length back in pieces of 10 ms before it runs dry.
#[test]
fn lost_sound_is_made_up_for() {
    let world = World {
        mic_loses: (30.0, 30.009),
        ..CALM
    };
    let (end, looks) = count(world, 60.0);
    assert_eq!(end.pace.gaps, 0);
    assert!(!end.jumps.is_empty() && end.jumps.iter().all(|&j| j == -BACK));
    let after = looks.iter().filter(|l| l.at > 33.0);
    assert!(after.clone().all(|l| l.left >= 650), "long again");
    assert!(most(&looks, 33.0, |l| l.off.abs()) < 60.0);
}

/// The microphone's thread stood still for longer than the queue holds: one
/// gap. After it the queue is longer, and in the calm that follows short
/// again.
#[test]
fn a_gap_makes_the_queue_longer_for_a_while() {
    let world = World {
        mic_stalls: (30.0, 30.04),
        ..CALM
    };
    let (end, _) = count(world, 40.0);
    assert_eq!(end.pace.cushion, CUSHION + CUSHION_STEP);
    let (end, looks) = count(world, 1800.0);
    assert_eq!((end.pace.gaps, end.pace.cushion), (1, CUSHION));
    let left = |at: f64| looks.iter().find(|l| l.at > at).unwrap().left;
    assert!(
        left(40.0) >= left(20.0) + 300,
        "{} {}",
        left(20.0),
        left(40.0)
    );
    assert!(left(1700.0) < left(20.0) + 300, "{}", left(1700.0));
    assert!(end.jumps.iter().all(|&j| j > 0) && end.jumps.len() <= 1);
    assert!(most(&looks, 60.0, |l| l.off.abs()) < 160.0, "slowly");
}

/// Whatever stands still, and for how long: what was late comes at once or
/// never. The queue is far too long for some seconds at most, and no gap of
/// this kind makes it longer for good.
#[test]
fn no_standstill_leaves_a_delay_behind() {
    for ms in [
        15.0, 25.0, 40.0, 60.0, 80.0, 100.0, 120.0, 200.0, 300.0, 900.0,
    ] {
        let time = (30.0, 30.0 + ms / 1e3);
        let (mic_late, mic_lost, out) = (
            World {
                mic_stalls: time,
                ..CALM
            },
            World {
                mic_loses: time,
                ..CALM
            },
            World {
                out_stalls: time,
                ..CALM
            },
        );
        for world in [mic_late, mic_lost, out] {
            let (end, looks) = count(world, 330.0);
            let left = |from| most(&looks, from, |l| l.left as f64) / 48.0;
            let (before, soon, later) = (looks[50].left as f64 / 48.0, left(34.0), left(300.0));
            assert!(end.pace.gaps <= 1, "{world:?}");
            assert!(
                soon < 70.0 && later < before + 6.0,
                "{soon} {later} {world:?}"
            );
            assert!(ms < 130.0 || end.pace.cushion == CUSHION, "{world:?}");
            assert!(end.jumps.len() <= 2, "{:?} {world:?}", end.jumps);
        }
    }
}

/// The microphone's thread is late by 12 ms every few seconds: seen once,
/// the queue has room for it, and no gap ever comes of it.
#[test]
fn what_nearly_happened_counts() {
    let mut pace = Counts::new();
    let mut dice = Dice(3);
    let (mut gaps, mut t) = (0, 0i64);
    for k in 0..360_000i64 {
        // 5 ms pieces against 10 ms hops
        if k % 2 == 0 {
            let heard = t;
            let late = if k % 700 == 0 { 0.016 } else { 0.003 };
            pace.push(0, heard, heard + (late * SECOND as f64) as i64);
        }
        pace.pull(240, t + (dice.roll() * 1000.0) as i64 + 40_000);
        gaps = gaps.max(pace.pace.gaps);
        t += 50_000;
    }
    assert_eq!(gaps, 0);
    assert!(pace.jumps.len() <= 2, "{:?}", pace.jumps);
}

/// The whole [`Matcher`], and the sound that comes out of it.
struct Sound {
    feed: Feed,
    matcher: Matcher,
    source: fn(i64) -> f32,
    /// What was played, and for each frame the oldest sample it may hold.
    out: Vec<f32>,
    oldest: Vec<i64>,
    /// The speed of each piece, and where a piece was a jump's.
    jumps: Vec<usize>,
}

impl Sound {
    fn new(source: fn(i64) -> f32) -> Sound {
        let (feed, matcher) = queue();
        Sound {
            feed,
            matcher,
            source,
            out: Vec::new(),
            oldest: Vec::new(),
            jumps: Vec::new(),
        }
    }
}

impl End for Sound {
    fn push(&mut self, k: i64, heard: i64, now: i64) {
        let hop: [f32; HOP] = std::array::from_fn(|i| (self.source)(k * HOP as i64 + i as i64));
        self.feed.push(&hop, heard, now);
    }

    fn pull(&mut self, n: usize, now: i64) {
        let from = self.out.len();
        self.out.resize(from + n, f32::NAN);
        let before = self.matcher.number();
        let oldest = self.matcher.pull(&mut self.out[from..], now);
        if (self.matcher.number() - before - n as i64).abs() > 8 && self.matcher.pace.playing {
            self.jumps.push(from);
        }
        self.oldest
            .extend((0..n as i64).map(|i| oldest as i64 - FIRST + i));
    }
}

fn sound(world: World, seconds: f64, source: fn(i64) -> f32) -> Sound {
    let mut end = Sound::new(source);
    live(world, seconds, &mut end, |_, _| {});
    assert!(end.out.iter().all(|s| s.is_finite()));
    end
}

/// The voice of a machine: 120 Hz and its overtones.
fn hum(k: i64) -> f32 {
    (1..=12)
        .map(|h| (k as f64 * 120.0 * h as f64 * 2.0 * PI / RATE as f64).sin() / h as f64)
        .sum::<f64>() as f32
        * 0.3
}

fn loudness(s: &[f32]) -> f32 {
    (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt()
}

/// The largest step from one sample to the next.
fn step(s: &[f32]) -> f32 {
    s.windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max)
}

/// Flat to 20 kHz, and what the resampler adds lies 90 dB below: against
/// the sine as it would have been at just these moments.
#[test]
fn the_resampler_is_not_heard() {
    for hz in [50.0, 997.0, 6_000.0, 15_000.0, 20_000.0f64] {
        for speed in [1.0, 1.0 + 47e-6, 1.0 - 500e-6, 1.0 + 1800e-6f64] {
            let (_feed, mut m) = queue();
            let w = 2.0 * PI * hz / RATE as f64;
            for (k, s) in m.buf.iter_mut().enumerate() {
                *s = (w * k as f64).sin() as f32;
            }
            m.end = m.buf.len();
            m.part = 0.31;
            let from = m.pos as f64 + m.part;
            let mut out = vec![0f32; 9600];
            m.play(&mut out, speed, 0.0);
            // What of it is that sine, and what is not.
            let sine: Vec<f64> = (0..out.len())
                .map(|i| (w * (from + i as f64 * speed)).sin())
                .collect();
            let both = || sine.iter().zip(&out).map(|(&s, &y)| (s, y as f64));
            let same =
                both().map(|(s, y)| s * y).sum::<f64>() / both().map(|(s, _)| s * s).sum::<f64>();
            let wrong = both().map(|(s, y)| (y - same * s).powi(2)).sum::<f64>() / out.len() as f64;
            let db = |x: f64| 20.0 * x.log10();
            assert!(db(same).abs() < 0.1, "{:.3} dB at {hz} Hz", db(same));
            let wrong = db(wrong.sqrt());
            assert!(wrong < -90.0, "{wrong:.0} dBFS beside {hz} Hz at {speed}");
        }
    }
}

/// The speed changes and the clocks drift: a tone stays one unbroken tone.
#[test]
fn a_tone_stays_whole() {
    let world = World {
        mic_ppm: 400.0,
        ..CALM
    };
    let end = sound(world, 8.0, |k| (k as f64 * 0.13).sin() as f32 * 0.8);
    assert_eq!(end.matcher.gaps(), 0);
    assert!(end.jumps.is_empty());
    let start = end.out.iter().position(|&s| s != 0.0).unwrap();
    // Out of the silence without a step, and never a step after.
    assert!(step(&end.out) < 0.8 * 0.13 * 1.01);
    let tone = &end.out[start + 2 * RAMP..];
    for piece in tone.as_chunks::<4800>().0 {
        let loud = loudness(piece) / (0.8 / 2f32.sqrt());
        assert!((loud - 1.0).abs() < 0.01, "{loud}");
    }
    assert!((end.matcher.pace.speed - 1.0 - 400e-6).abs() < 80e-6);
}

/// A jump, forth and back: no step, no hole, no bulge.
#[test]
fn a_jump_is_hardly_heard() {
    for world in [
        World {
            out_stalls: (3.0, 3.05),
            ..CALM
        },
        World {
            mic_loses: (3.2, 3.209),
            ..CALM
        },
    ] {
        let end = sound(world, 6.0, hum);
        assert_eq!(end.matcher.gaps(), 0);
        assert!(!end.jumps.is_empty());
        let usual = loudness(&end.out[96_000..120_000]);
        for &at in &end.jumps {
            let around = &end.out[at - 480..at + 1440];
            assert!(step(around) < step(&end.out[96_000..120_000]) * 1.1);
            for piece in around.windows(400).step_by(40) {
                let loud = loudness(piece) / usual;
                assert!((0.9..1.1).contains(&loud), "{loud} at a jump");
            }
        }
    }
}

/// Three tones that never fit onto themselves: there is no place for a jump
/// where the two ends would meet, and it is still no click.
#[test]
fn a_jump_fades() {
    let tones = |k: i64| {
        let tone = |hz: f64| (k as f64 * hz * 2.0 * PI / RATE as f64).sin();
        ((tone(157.0) + tone(254.03) + tone(411.03)) * 0.25) as f32
    };
    let world = World {
        out_stalls: (3.0, 3.05),
        ..CALM
    };
    let end = sound(world, 6.0, tones);
    assert!(!end.jumps.is_empty());
    let usual = step(&end.out[96_000..120_000]);
    // Its own steps, and one tone going over into another within the fade.
    let most = usual + 1.5 / FADE as f32;
    assert!(
        step(&end.out[96_000..]) < most,
        "{} {usual}",
        step(&end.out[96_000..])
    );
}

/// The microphone falls silent and comes back: the sound fades out, there
/// is silence, exactly, and it fades in again.
#[test]
fn a_gap_has_no_click() {
    let world = World {
        mic_loses: (2.0, 2.5),
        ..CALM
    };
    let end = sound(world, 4.0, |k| (k as f64 * 0.05).cos() as f32 * 0.9);
    assert_eq!(end.matcher.gaps(), 1);
    assert!(step(&end.out) < 0.9 * 0.05 * 1.3, "{}", step(&end.out));
    let quiet = end.out[..]
        .windows(4800)
        .any(|w| w.iter().all(|&s| s == 0.0));
    assert!(quiet, "silence between");
    assert!(loudness(&end.out[4 * 48_000 - 9600..]) > 0.6, "back again");
}

/// It is told what it plays: no frame holds an older sample than said. The
/// mute gate goes by that.
#[test]
fn nothing_older_than_said() {
    for world in [
        World {
            mic_ppm: 300.0,
            ..BUSY
        },
        World {
            out_stalls: (2.0, 2.1),
            ..CALM
        },
        World {
            mic_stalls: (3.0, 3.2),
            piece: 2500,
            ..CALM
        },
    ] {
        // Sample k is as loud as its number; what fades is only smaller.
        let end = sound(world, 6.0, |k| k as f32 / 1e6);
        let silent = |i: usize| {
            let near = i.saturating_sub(RAMP + AHEAD)..(i + RAMP + AHEAD).min(end.out.len());
            end.out[near].contains(&0.0)
        };
        for (i, (&s, &said)) in end.out.iter().zip(&end.oldest).enumerate() {
            let number = (s as f64 * 1e6) as i64;
            if s != 0.0 && !silent(i) {
                assert!(
                    number >= said - 2,
                    "{number} at {i}, said {said}, {world:?}"
                );
                // And it does not say less than it could.
                let close = number <= said + 40 || world.piece > PIECE || !end.jumps.is_empty();
                assert!(close, "{number} at {i}, said {said}, {world:?}");
            }
        }
    }
}

#[test]
fn another_output_starts_with_what_is_new() {
    let (mut feed, mut m) = queue();
    let mut out = [0f32; 240];
    // Nobody reads for two seconds: the queue is full, more finds no room.
    let mut lost = 0;
    for k in 0..200i64 {
        let t = (k + 1) * 100_000;
        lost += !feed.push(&[-1.0; HOP], t, t) as usize;
    }
    assert_eq!(lost, 100);
    assert_eq!(m.rx.slots(), CAPACITY);
    m.pace.drift = 100e-6;
    m.restart();
    assert_eq!((m.rx.slots(), m.ready()), (0, 0));
    assert_eq!(m.pace.drift, 0.0, "it has a clock of its own");
    let mut t = 200 * 100_000;
    for _ in 0..100i64 {
        t += 100_000;
        assert!(feed.push(&[1.0; HOP], t, t));
        for half in 0..2 {
            let oldest = m.pull(&mut out, t + half * 50_000 + 10_000);
            assert!(out.iter().all(|&s| s > -0.01), "old sound");
            assert!(oldest <= feed.next());
        }
    }
    assert!((out[0] - 1.0).abs() < 1e-3);
    assert_eq!(m.gaps(), 0);
    // 20 ms, the packet and the piece, and the resampler's own.
    assert!((1000..1700).contains(&m.delay()), "{}", m.delay());
}

/// The whole computer stood still, and the output was stopped for a moment:
/// nothing of that time is heard, and nothing of it stays as a delay.
#[test]
fn the_same_output_goes_on_with_what_is_new() {
    let (mut feed, mut m) = queue();
    let mut out = [0f32; 240];
    let mut play = |feed: &mut Feed, m: &mut Matcher, from: i64| {
        for k in 1..=200 {
            let t = from + k * 100_000;
            assert!(feed.push(&[0.5; HOP], t, t));
            for half in 0..2 {
                m.pull(&mut out, t + half * 50_000 + 10_000);
                assert!(out.iter().all(|&s| s > -0.01), "old sound");
            }
        }
        assert!((out[0] - 0.5).abs() < 1e-3);
        m.delay()
    };
    let before = play(&mut feed, &mut m, 0);
    let drift = m.pace.drift;
    for k in 201..=280 {
        feed.push(&[-1.0; HOP], k * 100_000, k * 100_000);
    }
    m.go_on();
    assert_eq!((m.ready(), m.gaps(), m.pace.drift), (0, 1, drift));
    let after = play(&mut feed, &mut m, 280 * 100_000);
    assert_eq!((m.gaps(), m.pace.cushion), (1, CUSHION));
    assert!(after.abs_diff(before) < 480, "{before} {after}");
}

/// The output stands still for longer than the queue holds, and sound is
/// lost: that shows.
#[test]
fn a_long_standstill_of_the_output_counts() {
    for (still, gaps) in [(0.9, 0), (1.1, 1), (2.9, 1)] {
        let world = World {
            out_stalls: (3.0, 3.0 + still),
            ..CALM
        };
        assert_eq!(sound(world, 9.0, hum).matcher.gaps(), gaps, "{still} s");
    }
}

/// Nobody listens any more, or another microphone comes: no gap.
#[test]
fn a_rest_is_no_gap() {
    let (mut feed, mut m) = queue();
    let mut out = [0f32; 480];
    for round in 1..=3i64 {
        let from = round * SECOND * 60;
        for k in 0..50 {
            let t = from + k * 100_000;
            feed.push(&[0.5; HOP], t, t);
            m.pull(&mut out, t + 1000);
        }
        assert!(out.iter().all(|&s| (s - 0.5).abs() < 1e-3));
        feed.rest();
        for k in 50..100 {
            m.pull(&mut out, from + k * 100_000);
        }
        assert!(out.iter().all(|&s| s == 0.0));
        assert_eq!(m.gaps(), 0);
        assert_eq!(m.pace.cushion, CUSHION);
    }
    // Now it breaks off by itself.
    let t = SECOND * 1000;
    for k in 0..50 {
        feed.push(&[0.5; HOP], t + k * 100_000, t + k * 100_000);
        m.pull(&mut out, t + k * 100_000 + 1000);
    }
    for k in 50..60 {
        m.pull(&mut out, t + k * 100_000);
    }
    assert_eq!(m.gaps(), 1);
}

/// A new microphone's sound does not begin with the last bit of the old.
#[test]
fn what_was_left_over_is_not_heard_later() {
    let (mut feed, mut m) = queue();
    let mut out = [0f32; 240];
    // One hop, too little to begin with, and the microphone is closed.
    feed.push(&[-1.0; HOP], 100_000, 100_000);
    m.pull(&mut out, 110_000);
    feed.rest();
    m.pull(&mut out, 160_000);
    for k in 1..20i64 {
        let t = 10 * SECOND + k * 100_000;
        feed.push(&[1.0; HOP], t, t);
        for half in 0..2 {
            m.pull(&mut out, t + half * 50_000 + 10_000);
            assert!(out.iter().all(|&s| s > -0.01), "the old microphone");
        }
    }
    assert!((out[0] - 1.0).abs() < 1e-3);
}

/// However far a jump should go: what it leaves is enough for the piece
/// that follows.
#[test]
fn a_jump_never_leaves_too_little() {
    for ready in [0, 100, 250, 500, 1000, 3000, 9000] {
        for by in [-480, 250, 1000, 5000, 40_000] {
            for n in [48, 240, 1920] {
                let (_feed, mut m) = queue();
                m.end += ready;
                let went = m.jump(by, n);
                assert!(m.end - m.pos >= AHEAD, "{ready} {by} {n}");
                assert_eq!(m.ready() as i64, ready as i64 - went.unwrap_or(0));
                if went.is_some_and(|w| w > 0) {
                    assert!(m.ready() >= n + MORE, "{ready} {by} {n}");
                }
            }
        }
    }
}

#[test]
fn which_sample_the_microphone_heard_when() {
    let (mut feed, m) = queue();
    let first = feed.next();
    let start = 3 * SECOND;
    assert_eq!(m.number_after(start, 0), Some(first), "no microphone yet");
    feed.begin(start);
    assert_eq!(m.number_after(start - 1, 0), Some(first));
    assert_eq!(m.number_after(start + 1, 0), None, "it brought nothing yet");
    for k in 1..=10 {
        let t = start + k * 100_000;
        feed.push(&[0.0; HOP], t, t + 30_000);
    }
    let now = start + 10 * 100_000;
    assert_eq!(m.number_after(now, 0), Some(feed.next()));
    assert_eq!(m.number_after(now, 9), Some(feed.next() + 9));
    assert_eq!(m.number_after(now - 50_000, 0), Some(feed.next() - 240));
    assert_eq!(m.number_after(now + 50_000, 0), None, "yet to come");
    assert_eq!(m.number_after(start - 1, 9), Some(first));
    // It loses two seconds, and goes on.
    let then = now + 2 * SECOND;
    feed.push(&[0.0; HOP], then, then);
    assert_eq!(m.number_after(then - 50_000, 0), Some(feed.next() - 240));
    // It stops, and another one begins.
    feed.rest();
    let second = feed.next();
    assert_eq!(m.number_after(then, 0), Some(second));
    feed.begin(then + SECOND);
    assert_eq!(m.number_after(then, 9), Some(second));
}

/// Nobody reads, and what does not fit is lost. When somebody reads again,
/// what comes from then on is what was heard then, and all that waited is
/// older.
#[test]
fn numbers_after_the_queue_was_full() {
    let (mut feed, mut m) = queue();
    let start = 3 * SECOND;
    let tenth = SECOND / 100;
    feed.begin(start);
    let mut t = start;
    let mut push = |feed: &mut Feed| {
        t += tenth;
        (feed.push(&[0.0; HOP], t, t), t)
    };
    while push(&mut feed).0 {}
    for _ in 0..500 {
        assert!(!push(&mut feed).0);
    }
    let next = feed.next();
    let later = start + 4 * SECOND;
    assert_eq!(m.number_after(later, 9), None);
    m.take();
    assert_eq!(m.number_after(later, 9), None);
    let (went_in, now) = push(&mut feed);
    assert!(went_in && feed.next() == next + HOP as u64);
    // Long ago; a moment ago; and in between, when nothing went in.
    assert_eq!(m.number_after(later, 9), Some(next));
    assert_eq!(m.number_after(now - tenth / 2, 9), Some(next + 249));
    assert_eq!(m.number_after(now - 2 * tenth, 9), Some(next));
    assert_eq!(m.number_after(start - 1, 9), Some(next));
}

/// The two ends on two threads: every sample once, in order.
#[test]
fn on_two_threads() {
    let (mut feed, mut m) = queue();
    let hops = 400;
    let writer = std::thread::spawn(move || {
        for k in 0..hops {
            let hop: [f32; HOP] = std::array::from_fn(|i| ((k * HOP + i) as f32) / 1e6);
            let t = (k as i64 + 1) * 100_000;
            while !feed.push(&hop, t, t) {
                std::thread::yield_now();
            }
        }
    });
    let (mut seen, mut got) = (0usize, 0usize);
    let mut buf = [0f32; 700];
    while got < hops * HOP {
        let n = m.rx.slots().min(buf.len());
        m.rx.pop_entire_slice(&mut buf[..n]).unwrap();
        for &s in &buf[..n] {
            assert_eq!(s, seen as f32 / 1e6);
            seen += 1;
        }
        got += n;
        std::thread::yield_now();
    }
    writer.join().unwrap();
}
