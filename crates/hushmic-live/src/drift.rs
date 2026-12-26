// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Two devices, two clocks: the microphone hands over a few samples per
//! second more or fewer than the output takes. [`Feed`] is the writing end
//! of the queue between them (the microphone's thread), [`Matcher`] the
//! reading end (the output's thread). It reads some millionths faster or
//! slower than it plays, through a resampler, so that the queue keeps its
//! length.
//!
//! The queue's length alone is a bad guide: sound comes in packets, and the
//! length jumps with each. What is steered instead is the age of the sample
//! about to be read. Both clocks are straight lines against the computer's
//! own; a thread that wakes late only ever shows a point above its line, so
//! the lowest point of half a second lies on it. How old a sample has to be
//! follows from the slowest way one took into the queue in that time.
//!
//! [`Pace`] decides and knows no sound, only counts and times. [`Matcher`]
//! carries it out. After [`queue`] nothing here allocates or waits.
//!
//! Times are in units of 100 ns on one clock for both threads, as Windows
//! gives them.

use rtrb::{Consumer, Producer, RingBuffer};
use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::*};
use std::sync::Arc;

/// Samples per second, everywhere in the sound process.
pub const RATE: usize = 48_000;
/// One second in units of 100 ns.
pub const SECOND: i64 = 10_000_000;

/// What the queue should still hold at its worst moment: 20 ms, the two
/// hops the engine's overload ladder counts on.
const CUSHION: f64 = 960.0;
/// It grows by this much after a gap, up to the largest, and shrinks again
/// by a millisecond in every calm ten seconds. A gap of 100 ms is no reason:
/// that was a driver that stood still, and no cushion helps against it.
const CUSHION_STEP: f64 = 480.0;
const CUSHION_MAX: f64 = 2880.0;
const CUSHION_LESS: f64 = 48.0;
const STANDSTILL: i64 = 4800;
/// Off by this much is still as wished: no reason to cut into the sound.
const TOLERANCE: f64 = 240.0;

/// The two clocks are read off once per window (0.5 s). Whether the queue
/// may become shorter is asked every twenty windows; when it is longer than
/// any cushion, four are enough.
const WINDOW: usize = RATE / 2;
const LONG: u32 = 20;
const SOON: u32 = 4;

/// The controller, damped so that it settles within 20 s and swings over by
/// little: speed per second of error, and per second of it standing.
const PULL: f64 = 0.5;
const LEARN: f64 = 0.05;
/// How far it bends the speed at most to correct the length (1.4 cents),
/// and for clocks that are apart.
const PULL_MAX: f64 = 800e-6;
const DRIFT_MAX: f64 = 1000e-6;
/// A queue that is longer than it has to be loses a hundredth of that per
/// second, but at least and at most so much.
const SHORTEN: (f64, f64) = (100e-6, 500e-6);
/// An error larger than this (8 ms) in two windows is no drift but a gap or
/// a stall: one jump corrects it. A jump back lets a piece be heard twice,
/// so it takes 10 ms at a time.
const ACCIDENT: f64 = 384.0;
const BACK: i64 = 480;

/// How long so many frames last.
pub(crate) fn time(frames: i64) -> i64 {
    frames * 625 / 3
}

fn frames(time: i64) -> f64 {
    time as f64 * (RATE as f64 / SECOND as f64)
}

/// The queue as the reading end finds it.
#[derive(Clone, Copy, Debug)]
struct Queue {
    /// The number of the sample that is read next, counted as pushed.
    read: i64,
    /// So many can be read.
    ready: usize,
    /// See [`Shared`].
    mic: i64,
    slowest: i64,
    rests: bool,
}

/// What to do for the next piece of output.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// Nothing to play yet: silence.
    Wait,
    /// Less is left than the piece takes: play that and fade out.
    Last,
    Play {
        /// Out of silence.
        begin: bool,
        /// Go on so many samples further along (negative: further back).
        jump: i64,
        /// Samples read per frame played, at the first frame, and its
        /// change per frame.
        speed: f64,
        slope: f64,
    },
}

/// What the clocks showed in the last half second. All three are the time
/// of a sample or frame, less the time its number stands for.
#[derive(Clone, Copy, Debug)]
struct Window {
    frames: usize,
    pieces: usize,
    /// What waited in the queue, summed up over the pieces.
    ready: usize,
    /// When the output asked for a frame, at the earliest.
    out: i64,
    /// When the microphone heard a sample, at the earliest.
    mic: i64,
    /// When a sample was in the queue, at the latest.
    slowest: i64,
}

const FRESH: Window = Window {
    frames: 0,
    pieces: 0,
    ready: 0,
    out: i64::MAX,
    mic: RESTS,
    slowest: i64::MIN,
};

struct Pace {
    playing: bool,
    /// Frames played so far, silence too.
    played: i64,
    cushion: f64,
    /// The queue ran dry at this frame, and nothing was played since.
    dry: Option<i64>,
    /// The age, in frames, that the sample to be read should have. None: to
    /// be measured, the sound has just begun.
    age: Option<f64>,
    /// The last window's error, frames.
    error: f64,
    /// The queue became too short and is being made longer.
    short: bool,
    /// The speed now, where it is heading, and its change per frame.
    speed: f64,
    goal: f64,
    slope: f64,
    /// How far the clocks are apart, as learned: speed − 1.
    drift: f64,
    window: Window,
    /// The least that was left in the last windows, and how many they are.
    least: f64,
    windows: u32,
    /// The queue is longer than it has to be: read it so much faster.
    shorten: f64,
    /// What waited in the queue on average in the last window.
    waited: usize,
    gaps: u64,
}

impl Pace {
    fn new() -> Pace {
        Pace {
            playing: false,
            played: 0,
            cushion: CUSHION,
            dry: None,
            age: None,
            error: 0.0,
            short: false,
            speed: 1.0,
            goal: 1.0,
            slope: 0.0,
            drift: 0.0,
            window: FRESH,
            least: f64::MAX,
            windows: 0,
            shorten: 0.0,
            waited: 0,
            gaps: 0,
        }
    }

    /// The sound begins anew. What was learned of the clocks stays.
    fn begin_anew(&mut self) {
        self.playing = false;
        self.dry = None;
        self.age = None;
        self.error = 0.0;
        self.short = false;
        self.goal = 1.0 + self.drift;
        self.speed = self.goal;
        self.slope = 0.0;
        self.window = FRESH;
        self.forget_calm();
    }

    fn forget_calm(&mut self) {
        self.least = f64::MAX;
        self.windows = 0;
        self.shorten = 0.0;
    }

    /// The next `n` frames are wanted, `now`.
    fn step(&mut self, n: usize, queue: &Queue, now: i64) -> Step {
        let need = (n as f64 * self.speed.max(self.goal)).ceil() as usize + 1;
        let played = self.played;
        self.played += n as i64;
        let w = &mut self.window;
        w.slowest = w.slowest.max(queue.slowest);
        let begin = !self.playing;
        if begin {
            let mut cushion = self.cushion;
            if self.dry.is_some_and(|at| played - at < STANDSTILL) {
                cushion = (cushion + CUSHION_STEP).min(CUSHION_MAX);
            }
            // Read now, the next samples would come in time even if they
            // took as long as the slowest so far?
            let wait = w.slowest == i64::MIN
                || frames(now - w.slowest - time(queue.read)) - (n as f64) < cushion - TOLERANCE;
            if queue.ready < need || wait {
                return Step::Wait;
            }
            self.playing = true;
            self.cushion = cushion;
            self.dry = None;
            *w = FRESH;
        }
        if queue.ready < need {
            self.begin_anew();
            if !queue.rests {
                self.gaps += 1;
                self.dry = Some(played);
            }
            return Step::Last;
        }
        w.frames += n;
        w.pieces += 1;
        w.ready += queue.ready;
        w.out = w.out.min(now - time(played));
        w.mic = w.mic.min(queue.mic);
        let mut jump = 0;
        if w.frames >= WINDOW {
            let w = std::mem::replace(w, FRESH);
            self.waited = w.ready / w.pieces;
            if w.slowest != i64::MIN && w.mic != RESTS {
                // This piece, had it been asked for in time.
                let at = w.out + time(played) - time(queue.read);
                let piece = w.frames as f64 / w.pieces as f64;
                jump = self.judge(frames(at - w.mic), frames(at - w.slowest) - piece, w.frames);
            }
        }
        let speed = self.speed;
        let to = speed + self.slope * n as f64;
        self.speed = if self.slope > 0.0 {
            to.min(self.goal)
        } else {
            to.max(self.goal)
        };
        Step::Play {
            begin,
            jump,
            speed,
            slope: (self.speed - speed) / n as f64,
        }
    }

    /// Once per window of `n` frames: the sample about to be read is `age`
    /// frames old, and `left` would have been left in the queue at the worst
    /// moment. Sets the speed to head for. Returns how far to jump;
    /// [`Pace::jumped`] hears how far it went.
    fn judge(&mut self, age: f64, left: f64, n: usize) -> i64 {
        let error = self.age.map_or(0.0, |wanted| age - wanted);
        let before = std::mem::replace(&mut self.error, error);
        let accident = error.abs() > ACCIDENT && before.abs() > ACCIDENT && error * before > 0.0;
        self.short = left < self.cushion / 2.0 || self.short && left < self.cushion - TOLERANCE;
        if self.short {
            return self.look_anew(age, -BACK);
        }
        if self.age.is_none() || accident {
            let more = left - self.cushion;
            let ahead = if more > TOLERANCE { more as i64 } else { 0 };
            return self.look_anew(age, ahead);
        }
        self.least = self.least.min(left);
        self.windows += 1;
        if self.windows >= SOON && self.least > CUSHION_MAX + ACCIDENT {
            // As after a standstill, when all of what was late came at once.
            return self.look_anew(age, (self.least - self.cushion) as i64);
        }
        if self.windows >= LONG {
            let least = self.least;
            self.forget_calm();
            if least > self.cushion - TOLERANCE {
                self.cushion = (self.cushion - CUSHION_LESS).max(CUSHION);
            }
            let more = least - self.cushion;
            if more > CUSHION_LESS {
                self.shorten = (0.01 * more / RATE as f64).clamp(SHORTEN.0, SHORTEN.1);
            }
        }
        let shorten = self.shorten;
        self.age = self.age.map(|a| a - shorten * n as f64);
        if error.abs() > ACCIDENT {
            return 0; // the next window tells what it is
        }
        let pull = PULL * error / RATE as f64;
        if pull.abs() <= PULL_MAX {
            // An error that the bending cannot keep up with says nothing
            // about the clocks.
            self.drift += LEARN * error / RATE as f64 * (n as f64 / RATE as f64);
            self.drift = self.drift.clamp(-DRIFT_MAX, DRIFT_MAX);
        }
        self.goal = 1.0 + self.drift + shorten + pull.clamp(-PULL_MAX, PULL_MAX);
        self.slope = (self.goal - self.speed) / WINDOW as f64;
        0
    }

    /// The age is right as it is now, but for the jump.
    fn look_anew(&mut self, age: f64, jump: i64) -> i64 {
        self.age = Some(age);
        self.error = 0.0;
        self.forget_calm();
        jump
    }

    /// The jump went `by` samples; none: it could not be done now, the next
    /// window looks again.
    fn jumped(&mut self, by: Option<i64>) {
        self.age = self.age.zip(by).map(|(age, by)| age - by as f64);
    }
}

/// What the two ends tell each other besides the sound. Both times are less
/// the time the sample's number stands for: all samples of a clock that is
/// right have the same.
struct Shared {
    /// When the microphone heard the newest sample. [`RESTS`] while it hears
    /// nothing.
    mic: AtomicI64,
    /// When a sample was in the queue: the latest since the reading end last
    /// asked.
    slowest: AtomicI64,
    /// The newest samples are the last for now, on purpose: running dry is
    /// no gap.
    rests: AtomicBool,
    /// When the microphone last began, and the number of its first sample;
    /// or of the first one after a while in which the queue was full. The
    /// number is written before both times and read after them.
    began: AtomicI64,
    first: AtomicI64,
}

const RESTS: i64 = i64::MAX;

/// A second fits: a stall that long is lost for the listener anyway.
const CAPACITY: usize = RATE;
/// The number of the first sample ever: far above 0, so that what is older
/// has a number too.
const FIRST: i64 = 1 << 20;

/// The queue: its writing and its reading end.
pub fn queue() -> (Feed, Matcher) {
    let (tx, rx) = RingBuffer::new(CAPACITY);
    let shared = Arc::new(Shared {
        mic: AtomicI64::new(RESTS),
        slowest: AtomicI64::new(i64::MIN),
        rests: AtomicBool::new(false),
        began: AtomicI64::new(i64::MIN),
        first: AtomicI64::new(FIRST),
    });
    let feed = Feed {
        tx,
        shared: Arc::clone(&shared),
        next: FIRST as u64,
        full: false,
    };
    (feed, Matcher::new(rx, shared))
}

/// The writing end.
pub struct Feed {
    tx: Producer<f32>,
    shared: Arc<Shared>,
    next: u64,
    /// The last ones found no room.
    full: bool,
}

impl Feed {
    /// The next samples. `heard`: when the microphone heard the last of
    /// them. False: there was no room (nobody reads), and they are lost.
    pub fn push(&mut self, samples: &[f32], heard: i64, now: i64) -> bool {
        if self.tx.slots() < samples.len() {
            self.full = true;
            return false;
        }
        let s = &self.shared;
        let first = self.next as i64;
        self.next += samples.len() as u64;
        if std::mem::take(&mut self.full) {
            // What still waits is older than its numbers say from here on.
            s.first.store(first, Relaxed);
        }
        s.mic.store(heard - time(self.next as i64), Release);
        s.slowest.fetch_max(now - time(first), Relaxed);
        s.rests.store(false, Relaxed);
        self.tx.push_entire_slice(samples).is_ok()
    }

    /// The microphone starts: what is pushed next was heard after `now`.
    pub fn begin(&self, now: i64) {
        let s = &self.shared;
        s.first.store(self.next as i64, Relaxed);
        s.began.store(now, Release);
        s.mic.store(now - time(self.next as i64), Release);
    }

    /// The microphone stops here on purpose (nobody listens, another one
    /// comes): the queue may run dry without that being a gap. Nothing is on
    /// the way until it begins again.
    pub fn rest(&self) {
        self.shared.rests.store(true, Relaxed);
        self.shared.mic.store(RESTS, Release);
    }

    /// The number the next sample pushed will have.
    pub fn next(&self) -> u64 {
        self.next
    }
}

/// The resampler's filter: a sinc over 64 samples under a Kaiser window, in
/// 512 steps between two samples, straight lines in between. Flat to
/// 21 kHz; what it adds lies 100 dB below the sound.
const TAPS: usize = 64;
/// So many samples behind the one being played the filter looks at.
const AHEAD: usize = TAPS / 2;
const STEPS: usize = 512;
const KAISER: f64 = 10.0;

type Filter = [f32; TAPS];

fn filters() -> Vec<Filter> {
    // The window's Bessel function.
    let i0 = |x: f64| {
        let (mut sum, mut term) = (1.0, 1.0);
        for k in 1..40 {
            term *= (x / (2.0 * k as f64)).powi(2);
            sum += term;
        }
        sum
    };
    (0..=STEPS)
        .map(|s| {
            let at = |k: usize| {
                let x = k as f64 - (AHEAD - 1) as f64 - s as f64 / STEPS as f64;
                let edge = 1.0 - (x / AHEAD as f64).powi(2);
                let sinc = if x == 0.0 {
                    1.0
                } else {
                    (PI * x).sin() / (PI * x)
                };
                sinc * i0(KAISER * edge.max(0.0).sqrt())
            };
            let sum: f64 = (0..TAPS).map(at).sum();
            std::array::from_fn(|k| (at(k) / sum) as f32)
        })
        .collect()
}

/// The sum of products, eight lanes wide so that the compiler can use the
/// processor's.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let ((a, a_rest), (b, b_rest)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    let mut lanes = [0f32; 8];
    for (a, b) in a.iter().zip(b) {
        for k in 0..8 {
            lanes[k] += a[k] * b[k];
        }
    }
    let rest: f32 = a_rest.iter().zip(b_rest).map(|(a, b)| a * b).sum();
    lanes.iter().sum::<f32>() + rest
}

/// Fades take 5 ms where sound begins or ends, 10 ms from one piece into
/// another; the second piece may lie 5 ms off to fit the first.
const RAMP: usize = 240;
const FADE: usize = 480;
const SLACK: i64 = 240;
/// Samples kept behind the one being played: for the filter, for a jump
/// back, for the end of a sound that breaks off.
const HISTORY: usize = 2048;
/// The largest piece read at once; a longer one is read in several. At the
/// highest speed it takes less than so many samples more than it has frames.
const PIECE: usize = 1920;
const MORE: usize = 8;
const ROOM: usize = HISTORY + 2 * CAPACITY + 2 * PIECE;

/// The reading end.
pub struct Matcher {
    rx: Consumer<f32>,
    shared: Arc<Shared>,
    pace: Pace,
    filters: Vec<Filter>,
    /// What came in, in one piece: [`HISTORY`] samples before `pos`, then
    /// what is still to be read, up to `end`.
    buf: Vec<f32>,
    /// The next frame lies at `pos` plus `part` of the way to the next
    /// sample.
    pos: usize,
    part: f64,
    end: usize,
    /// The number of the sample at `buf[0]`.
    first: i64,
    /// Up to this number, sound that is older by so much is mixed in: a jump
    /// fades from one into the other.
    faded: (i64, i64),
}

impl Matcher {
    fn new(rx: Consumer<f32>, shared: Arc<Shared>) -> Matcher {
        let mut m = Matcher {
            rx,
            shared,
            pace: Pace::new(),
            filters: filters(),
            buf: vec![0.0; ROOM],
            pos: 0,
            part: 0.0,
            end: 0,
            first: FIRST,
            faded: (0, 0),
        };
        m.clear();
        m
    }

    /// Another output starts to read: what waits is old, and its clock is a
    /// new one.
    pub fn restart(&mut self) {
        self.pace.drift = 0.0;
        self.drop_all();
    }

    /// The same output was stopped for a moment, and reads on: only what
    /// comes from now on. The sound had a gap.
    pub fn go_on(&mut self) {
        self.pace.gaps += 1;
        self.drop_all();
    }

    fn drop_all(&mut self) {
        let n = self.rx.slots();
        if let Ok(old) = self.rx.read_chunk(n) {
            old.commit_all();
            self.first += n as i64;
        }
        self.clear();
        self.pace.begin_anew();
    }

    /// The next `out.len()` frames, asked for `now`. Always fills them all.
    /// Returns the number of the oldest sample that can be heard in them:
    /// frame `i` holds nothing older than that plus `i`.
    pub fn pull(&mut self, out: &mut [f32], now: i64) -> u64 {
        let mut oldest = None;
        for (k, piece) in out.chunks_mut(PIECE).enumerate() {
            let from = self.pull_piece(piece, now) - (k * PIECE) as i64;
            oldest = Some(oldest.map_or(from, |o: i64| o.min(from)));
        }
        oldest.unwrap_or(self.number()) as u64
    }

    fn pull_piece(&mut self, out: &mut [f32], now: i64) -> i64 {
        if self.rx.slots() == CAPACITY {
            // The output stood still for longer than the queue holds. (A new
            // one emptied it first.)
            self.pace.gaps += 1;
        }
        self.take();
        let queue = Queue {
            read: self.number(),
            ready: self.ready(),
            mic: self.shared.mic.load(Relaxed),
            slowest: self.shared.slowest.swap(i64::MIN, Relaxed),
            rests: self.shared.rests.load(Relaxed),
        };
        let n = out.len();
        let mut oldest = self.number() - AHEAD as i64;
        if oldest < self.faded.0 {
            oldest -= self.faded.1;
        }
        match self.pace.step(n, &queue, now) {
            Step::Wait => {
                out.fill(0.0);
                if queue.rests {
                    // The tail of what was. The next sound begins without.
                    self.clear();
                }
                oldest - n as i64
            }
            Step::Last => {
                self.last(out, queue.ready);
                oldest - (n + RAMP) as i64
            }
            Step::Play {
                begin,
                jump,
                speed,
                slope,
            } => {
                if begin {
                    self.begin();
                }
                let mut back = 0;
                if jump != 0 {
                    let went = self.jump(jump, n);
                    self.pace.jumped(went);
                    back = went.unwrap_or(0).min(0);
                }
                self.play(out, speed, slope);
                oldest + back
            }
        }
    }

    /// The delay from the one thread to the other, in samples: the average
    /// of the last half second in which sound was played.
    pub fn delay(&self) -> usize {
        self.pace.waited + AHEAD
    }

    /// How far the clocks are apart, parts per million: more than 0 when the
    /// microphone's is the faster one.
    pub fn drift_ppm(&self) -> f32 {
        (self.pace.drift * 1e6) as f32
    }

    /// How often sound was missing: the queue ran dry while some should have
    /// come, or it was full because the output stood still.
    pub fn gaps(&self) -> u64 {
        self.pace.gaps
    }

    /// The number of the first sample that has no trace of what the
    /// microphone heard before `t`, where one lasts for `hold` samples.
    /// None: nothing is here yet that was heard after that. What comes next
    /// may be long after it, and its numbers tell nothing of the time that
    /// was lost: ask again then.
    pub fn number_after(&self, t: i64, hold: u64) -> Option<u64> {
        let s = &self.shared;
        let began = s.began.load(Acquire);
        let mic = s.mic.load(Acquire);
        let first = s.first.load(Relaxed);
        let known = self.first + self.end as i64 + self.rx.slots() as i64;
        if mic == RESTS {
            return Some(known as u64); // the next one has yet to begin
        }
        if began >= t {
            return Some(first as u64); // nor did the engine hear any of it
        }
        if mic + time(known) < t {
            return None;
        }
        let heard = frames(t.saturating_sub(mic)).round() as i64;
        Some((heard + hold as i64).max(first) as u64)
    }

    /// The number of the sample at `pos`.
    fn number(&self) -> i64 {
        self.first + self.pos as i64
    }

    fn ready(&self) -> usize {
        self.end - AHEAD - self.pos
    }

    /// Nothing played, nothing to play: silence before the next sample.
    fn clear(&mut self) {
        let next = self.first + self.end as i64;
        self.pos = HISTORY;
        self.end = HISTORY + AHEAD;
        self.part = 0.0;
        self.buf[..self.end].fill(0.0);
        self.first = next - self.end as i64;
    }

    /// Everything that was pushed, into `buf`.
    fn take(&mut self) {
        let n = self.rx.slots();
        if self.end + n + PIECE > ROOM {
            // (After a jump back there may be less behind it than that.)
            let from = self.pos.saturating_sub(HISTORY);
            self.buf.copy_within(from..self.end, 0);
            self.first += from as i64;
            self.pos -= from;
            self.end -= from;
        }
        let n = n.min(ROOM - PIECE - self.end);
        if self
            .rx
            .pop_entire_slice(&mut self.buf[self.end..self.end + n])
            .is_ok()
        {
            self.end += n;
        }
    }

    /// The sound comes out of silence.
    fn begin(&mut self) {
        let start = self.pos + AHEAD;
        for (k, s) in self.buf[start..start + RAMP].iter_mut().enumerate() {
            *s *= (k + 1) as f32 / RAMP as f32;
        }
    }

    fn play(&mut self, out: &mut [f32], mut speed: f64, slope: f64) {
        for o in out {
            let x = &self.buf[self.pos + 1 - AHEAD..self.pos + 1 + AHEAD];
            let step = self.part * STEPS as f64;
            let i = step as usize;
            let (a, b) = (dot(x, &self.filters[i]), dot(x, &self.filters[i + 1]));
            *o = a + (step - i as f64) as f32 * (b - a);
            self.part += speed;
            speed += slope;
            let whole = self.part as usize;
            self.pos += whole;
            self.part -= whole as f64;
        }
    }

    /// The queue ran dry with `ready` samples left. They are played, go on
    /// as their own mirror image (which has no edge) and fade away.
    fn last(&mut self, out: &mut [f32], ready: usize) {
        let ramp = RAMP.min(out.len());
        let start = ready.min(out.len() - ramp);
        for k in 0..PIECE.min(ROOM - self.end) {
            self.buf[self.end + k] = if k < 2 * RAMP {
                self.buf[self.end - 1 - k]
            } else {
                0.0
            };
        }
        let (sound, silence) = out.split_at_mut(start + ramp);
        self.play(sound, self.pace.speed, 0.0);
        for (k, o) in sound[start..].iter_mut().enumerate() {
            *o *= 1.0 - (k + 1) as f32 / ramp as f32;
        }
        silence.fill(0.0);
        self.clear();
    }

    /// Goes on `by` samples further along (back when negative), give or take
    /// what makes the new piece fit the old one, and fades over. Returns how
    /// far it went; none: there is too little to fade over, or to play the
    /// `n` frames that come next.
    fn jump(&mut self, by: i64, n: usize) -> Option<i64> {
        let fade = FADE.min(self.ready());
        let most = self.ready() as i64 - (n + MORE).max(fade) as i64;
        let least = (AHEAD as i64) - self.pos as i64;
        let (lo, hi) = if by > 0 {
            // No further than what is here. Where more waits in the queue,
            // the next windows go on.
            let by = by.min(most - SLACK);
            ((by - SLACK).max(1), (by + SLACK).min(most))
        } else {
            ((by - SLACK).max(least), (by + SLACK).min(-1))
        };
        if fade < RAMP || lo > hi {
            return None;
        }
        let mut old = [0f32; AHEAD + FADE];
        old[..AHEAD + fade].copy_from_slice(&self.buf[self.pos - AHEAD..self.pos + fade]);
        let (past, old) = old[..AHEAD + fade].split_at(AHEAD);
        let size = dot(old, old).sqrt();
        let (mut best, mut to) = (0.0, by.clamp(lo, hi));
        if size > 1e-6 {
            for d in lo..=hi {
                let at = (self.pos as i64 + d) as usize;
                let new = &self.buf[at..at + fade];
                let alike = dot(old, new) / (size * dot(new, new).sqrt() + 1e-9);
                if alike > best {
                    (best, to) = (alike, d);
                }
            }
        }
        let at = (self.pos as i64 + to) as usize;
        for (k, (s, o)) in self.buf[at..at + fade].iter_mut().zip(old).enumerate() {
            let new = (k + 1) as f32 / (fade + 1) as f32;
            let was = 1.0 - new;
            // As loud in the middle as at both ends, however much alike.
            let loud = (new * new + was * was + 2.0 * best * new * was).sqrt();
            *s = (new * *s + was * o) / loud;
        }
        self.buf[at - AHEAD..at].copy_from_slice(past);
        self.pos = at;
        self.faded = (self.number() + fade as i64, to.max(0));
        Some(to)
    }
}

#[cfg(test)]
mod tests;
