// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The voice on its way from one stream to the other. [`Inlet`] is what the
//! microphone's thread does with its packets: cut them into hops, run the
//! engine, fill the queue. [`Outlet`] is what the output's thread does for
//! every buffer: read the queue at its own clock's pace, and mute.
//!
//! Both outlive the streams they serve. A stream's thread has its end from
//! the [`Garage`] while it runs, and at its end puts it back: so a device
//! can come and go, and what was learned, counted and muted stays.
//!
//! No Windows in here: what must never be heard is tested as plain code.
//! Between two buffers nothing allocates or waits.

use crate::drift::{self, Feed, Matcher, RATE, SECOND};
use crate::proto::Mode;
use hushmic_denoiser::{HOP, LATENCY_SAMPLES};
use hushmic_engine::gate::{MuteGate, ENGINE_REACH, RAMP};
use hushmic_engine::{HopEngine, HopPump};
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, AtomicU8, Ordering::*};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// What the user turns while sound flows. Whoever reads the order sets it;
/// the sound threads look at every hop and every buffer.
pub struct Controls {
    mode: AtomicU8,
    /// When it was opened last. Written before the mode, read after it.
    open_since: AtomicI64,
    /// Both as the bits of an `f32`; a gate that is off is NaN.
    attn_db: AtomicU32,
    gate_db: AtomicU32,
}

/// Mute until somebody says otherwise.
impl Default for Controls {
    fn default() -> Controls {
        Controls {
            mode: AtomicU8::new(MUTE),
            open_since: AtomicI64::new(i64::MIN),
            attn_db: AtomicU32::new(0),
            gate_db: AtomicU32::new(f32::NAN.to_bits()),
        }
    }
}

const SUPPRESS: u8 = 0;
const BYPASS: u8 = 1;
const MUTE: u8 = 2;

/// The controls as an engine is told them.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Set {
    mode: u8,
    attn_db: f32,
    gate_db: Option<f32>,
}

impl Controls {
    /// By one thread, `now`.
    pub fn set(&self, mode: Mode, attn_db: f32, gate_db: Option<f32>, now: i64) {
        let mode = match mode {
            Mode::Suppress => SUPPRESS,
            Mode::Bypass => BYPASS,
            Mode::Mute => MUTE,
        };
        if self.mode.load(Relaxed) == MUTE && mode != MUTE {
            self.open_since.store(now, Relaxed);
        }
        self.mode.store(mode, Release);
        self.attn_db.store(attn_db.to_bits(), Relaxed);
        let gate_db = gate_db.unwrap_or(f32::NAN);
        self.gate_db.store(gate_db.to_bits(), Relaxed);
    }

    /// Nothing gets out from here on.
    pub fn mute(&self) {
        self.mode.store(MUTE, Relaxed);
    }

    /// Since when the voice may be heard. None: it may not.
    fn open_since(&self) -> Option<i64> {
        let open = self.mode.load(Acquire) != MUTE;
        open.then(|| self.open_since.load(Relaxed))
    }

    fn get(&self) -> Set {
        let gate_db = f32::from_bits(self.gate_db.load(Relaxed));
        Set {
            mode: self.mode.load(Relaxed),
            attn_db: f32::from_bits(self.attn_db.load(Relaxed)),
            gate_db: (!gate_db.is_nan()).then_some(gate_db),
        }
    }
}

/// What the sound threads say of themselves, for `--doctor`.
#[derive(Default)]
pub struct Numbers {
    /// What waits between the engine and the output, samples.
    pub queued: AtomicU32,
    /// Parts per million, as the bits of an `f32`.
    pub drift: AtomicU32,
    /// How often sound was missing at the output: there was none where some
    /// should have been, or it stood still itself.
    pub gaps: AtomicU64,
    /// Pieces the microphone lost, or that came too late to be used; and
    /// each time its stream broke off.
    pub lost: AtomicU64,
    /// Hops that went through the engine, frames that went out: threads
    /// that stand still show here.
    pub hops: AtomicU64,
    pub frames: AtomicU64,
}

/// A new engine on its way to the microphone's thread, and the one it
/// replaced on its way back: to drop it takes time that thread does not
/// have.
pub struct Desk<E: HopEngine> {
    next: Mutex<Option<Box<Next<E>>>>,
    done: Mutex<Option<Box<Next<E>>>>,
    /// Boxes that were put here and have not come back.
    away: AtomicU32,
}

/// Empty while the exchange is made. (Always in a box, so that the large one
/// does no harm.)
#[allow(clippy::large_enum_variant)]
enum Next<E: HopEngine> {
    /// The first one, or one with another view.
    Pump(Option<HopPump<E>>),
    /// Another model in the same place.
    Engine(Option<E>),
}

impl<E: HopEngine> Default for Desk<E> {
    fn default() -> Desk<E> {
        Desk {
            next: Mutex::new(None),
            done: Mutex::new(None),
            away: AtomicU32::new(0),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<E: HopEngine> Desk<E> {
    /// The newest counts; one nobody has taken yet is dropped here.
    pub fn pump(&self, pump: HopPump<E>) {
        self.put(Next::Pump(Some(pump)));
    }

    /// Only after a [`Desk::pump`].
    pub fn engine(&self, engine: E) {
        let mut next = lock(&self.next);
        if let Some(Next::Pump(Some(pump))) = next.as_deref_mut() {
            // Still here: the engine goes in there.
            let old = pump.swap_engine(engine);
            drop(next); // before the old engine: that takes its time
            return drop(old);
        }
        drop(next);
        self.put(Next::Engine(Some(engine)));
    }

    fn put(&self, next: Next<E>) {
        self.away.fetch_add(1, Relaxed);
        let old = lock(&self.next).replace(Box::new(next));
        if old.is_some() {
            self.away.fetch_sub(1, Relaxed);
        }
    }

    /// Drops what came back. True: that was all, the newest engine runs.
    pub fn clear(&self) -> bool {
        let old = lock(&self.done).take();
        if old.is_some() {
            self.away.fetch_sub(1, Relaxed);
        }
        self.away.load(Relaxed) == 0
    }
}

/// Where an end of the voice waits for the stream that uses it next.
pub struct Garage<T> {
    place: Mutex<Option<T>>,
    back: Condvar,
}

impl<T> Garage<T> {
    pub fn new(what: T) -> Garage<T> {
        Garage {
            place: Mutex::new(Some(what)),
            back: Condvar::new(),
        }
    }

    /// Takes it out, as soon as the stream before has put it back.
    pub fn take(self: &Arc<Self>, within: Duration) -> Option<Taken<T>> {
        let place = lock(&self.place);
        let (mut place, _) = self
            .back
            .wait_timeout_while(place, within, |p| p.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        self.out(place.take())
    }

    /// The same for a sound thread: now or not at all.
    pub fn try_take(self: &Arc<Self>) -> Option<Taken<T>> {
        self.out(self.place.try_lock().ok()?.take())
    }

    fn out(self: &Arc<Self>, what: Option<T>) -> Option<Taken<T>> {
        what.is_some().then(|| Taken {
            what,
            from: Arc::clone(self),
        })
    }

    /// Does something to it while it waits. False: a stream has it.
    pub fn visit(&self, to_do: impl FnOnce(&mut T)) -> bool {
        lock(&self.place).as_mut().map(to_do).is_some()
    }
}

/// Out of its garage, and back in there at the end.
pub struct Taken<T> {
    /// None only while it is put back.
    what: Option<T>,
    from: Arc<Garage<T>>,
}

impl<T> Deref for Taken<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.what.as_ref().expect("taken")
    }
}

impl<T> DerefMut for Taken<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.what.as_mut().expect("taken")
    }
}

impl<T> Drop for Taken<T> {
    fn drop(&mut self) {
        *lock(&self.from.place) = self.what.take();
        self.from.back.notify_one();
    }
}

/// The two ends of the way, and what is around them.
pub struct Voice<E: HopEngine> {
    pub controls: Arc<Controls>,
    pub numbers: Arc<Numbers>,
    pub desk: Arc<Desk<E>>,
    pub inlet: Inlet<E>,
    pub outlet: Outlet,
}

impl<E: HopEngine> Voice<E> {
    #[allow(clippy::new_without_default)] // there is nothing default about it
    pub fn new() -> Voice<E> {
        let (feed, matcher) = drift::queue();
        let controls = Arc::new(Controls::default());
        let numbers = Arc::new(Numbers::default());
        let desk = Arc::new(Desk::default());
        let mut outlet = Outlet {
            matcher,
            gate: MuteGate::new(),
            open: None,
            controls: Arc::clone(&controls),
            numbers: Arc::clone(&numbers),
        };
        outlet.shut();
        let inlet = Inlet {
            pump: None,
            told: None,
            desk: Arc::clone(&desk),
            coming: None,
            gone: None,
            feed,
            fifo: vec![0.0; FIFO],
            from: 0,
            to: 0,
            newest: 0,
            at_once: 1,
            controls: Arc::clone(&controls),
            numbers: Arc::clone(&numbers),
        };
        Voice {
            controls,
            numbers,
            desk,
            inlet,
            outlet,
        }
    }
}

/// What can wait for the engine: far more than the ladder lets pile up, so
/// more comes together only when the whole computer stood still.
const FIFO: usize = RATE;
/// How old the sound of a packet without a time stamp is assumed to be. More
/// than it is does no harm: after an unmute the gate opens so much later.
const AGE: i64 = 3 * SECOND / 100;

/// The microphone's end.
pub struct Inlet<E: HopEngine> {
    pump: Option<HopPump<E>>,
    /// What the pump was told last.
    told: Option<Set>,
    desk: Arc<Desk<E>>,
    /// Taken from the desk; and what goes back to it.
    coming: Option<Box<Next<E>>>,
    gone: Option<Box<Next<E>>>,
    feed: Feed,
    /// What came in, from `from` up to `to`.
    fifo: Vec<f32>,
    from: usize,
    to: usize,
    /// When the microphone heard the newest of it.
    newest: i64,
    /// So many hops the microphone hands over at once.
    at_once: usize,
    controls: Arc<Controls>,
    numbers: Arc<Numbers>,
}

impl<E: HopEngine> Inlet<E> {
    /// A stream begins, `now`: nothing of the one before is left in what
    /// comes next.
    pub fn begin(&mut self, now: i64) {
        (self.from, self.to) = (0, 0);
        self.at_once = 1;
        self.tell();
        if let Some(pump) = &mut self.pump {
            pump.reset();
        }
        self.renew();
        self.feed.begin(now);
    }

    /// The stream ends. That the queue runs dry now is no fault of its.
    pub fn end(&mut self) {
        self.feed.rest();
    }

    /// A packet: its `frames` samples, or none where the driver says it is
    /// silent. `heard`: when the microphone heard the first of them, where
    /// it says so.
    pub fn take(&mut self, frames: usize, sound: Option<&[f32]>, heard: Option<i64>, now: i64) {
        let frames = frames.min(FIFO);
        if self.to + frames > FIFO {
            self.fifo.copy_within(self.from..self.to, 0);
            (self.from, self.to) = (0, self.to - self.from);
        }
        if self.to + frames > FIFO {
            // Too old to be of use by the time the engine gets to it.
            (self.from, self.to) = (0, 0);
            self.numbers.lost.fetch_add(1, Relaxed);
        }
        let place = &mut self.fifo[self.to..self.to + frames];
        match sound {
            Some(sound) => place.copy_from_slice(&sound[..frames]),
            None => place.fill(0.0),
        }
        self.to += frames;
        let length = drift::time(frames as i64);
        // A stamp from the future or from long ago is none.
        self.newest = heard
            .map(|h| h + length)
            .filter(|h| (now - SECOND / 2..now + SECOND / 50).contains(h))
            .unwrap_or(now - AGE);
    }

    /// A piece the driver says is missing.
    pub fn lost(&self) {
        self.numbers.lost.fetch_add(1, Relaxed);
    }

    fn waiting(&self) -> usize {
        (self.to - self.from) / HOP
    }

    /// The thread slept until these packets came: they are what the
    /// microphone hands over at once, and no backlog.
    pub fn woke(&mut self) {
        self.at_once = self.waiting().max(1);
    }

    /// Runs one hop. False: there is none, or no engine yet, and then
    /// nothing gets through.
    pub fn hop(&mut self, now: i64) -> bool {
        let waiting = self.waiting();
        if waiting == 0 {
            return false;
        }
        self.look_at_desk();
        let last = self.pump.is_some() && self.coming.is_some();
        if !last {
            self.change();
        }
        self.tell();
        let Some(pump) = &mut self.pump else {
            (self.from, self.to) = (0, 0);
            return false;
        };
        let input = &self.fifo[self.from..self.to];
        let (input, rest) = input.split_first_chunk::<HOP>().expect("a hop waits");
        let heard = self.newest - drift::time(rest.len() as i64);
        let mut out = [0.0; HOP];
        // An engine that panics ends the process (see `win::process`).
        let _ = pump.pump(input, &mut out, waiting, self.at_once);
        self.from += HOP;
        if last {
            // The one that comes starts out of silence by itself.
            for (k, o) in out.iter_mut().enumerate() {
                *o *= 1.0 - (k + 1) as f32 / HOP as f32;
            }
            self.change();
        }
        // No room means that nobody reads: only the window listens. (An
        // output that stands still counts that itself.)
        let _ = self.feed.push(&out, heard, now);
        self.numbers.hops.fetch_add(1, Relaxed);
        true
    }

    /// Changes to the engine that waits on the desk, if there is one. For
    /// when no sound flows; in between, [`Inlet::hop`] does it.
    pub fn renew(&mut self) {
        self.look_at_desk();
        self.change();
        self.look_at_desk();
    }

    /// Never waits for the desk: somebody else is there for a moment only.
    fn look_at_desk(&mut self) {
        if self.gone.is_some() {
            if let Ok(mut done) = self.desk.done.try_lock() {
                if done.is_none() {
                    *done = self.gone.take();
                }
            }
        }
        if self.coming.is_none() && self.gone.is_none() {
            self.coming = self.desk.next.try_lock().ok().and_then(|mut n| n.take());
        }
    }

    /// What came goes back with the old one in it, so that nothing is
    /// dropped here.
    fn change(&mut self) {
        let Some(mut next) = self.coming.take() else {
            return;
        };
        match &mut *next {
            Next::Pump(place) => {
                std::mem::swap(&mut self.pump, place);
                self.told = None;
                self.tell();
                if let Some(pump) = &mut self.pump {
                    pump.reset();
                }
            }
            Next::Engine(place) => {
                if let Some(pump) = &mut self.pump {
                    *place = place.take().map(|new| pump.swap_engine(new));
                }
            }
        }
        self.gone = Some(next);
    }

    /// Hands the controls on, where they changed.
    fn tell(&mut self) {
        let set = self.controls.get();
        let Some(pump) = self.pump.as_mut().filter(|_| self.told != Some(set)) else {
            return;
        };
        pump.set_mode(match set.mode {
            SUPPRESS => hushmic_denoiser::Mode::Process,
            BYPASS => hushmic_denoiser::Mode::Bypass,
            _ => hushmic_denoiser::Mode::Mute,
        });
        if self.told.map(|t| t.attn_db) != Some(set.attn_db) {
            pump.set_attn_db(set.attn_db);
        }
        pump.set_gate_db(set.gate_db);
        self.told = Some(set);
    }
}

/// So many samples after one went into the engine, no trace of it is left in
/// what comes out.
const HOLD: u64 = (LATENCY_SAMPLES + ENGINE_REACH) as u64;

/// The output's end.
pub struct Outlet {
    matcher: Matcher,
    /// Behind everything: what it holds back nobody hears.
    gate: MuteGate,
    /// As the gate was told last (see [`Controls::open_since`]).
    open: Option<i64>,
    controls: Arc<Controls>,
    numbers: Arc<Numbers>,
}

impl Outlet {
    /// Another output begins. What waits is old, and gone.
    pub fn begin(&mut self) {
        self.matcher.restart();
        self.shut();
    }

    /// The same one was stopped for a moment and goes on, with what comes
    /// from now on.
    pub fn go_on(&mut self) {
        self.matcher.go_on();
        self.shut();
    }

    /// Nothing plays, so there is nothing to fade. Unless HushMic is muted,
    /// the next piece opens it again.
    fn shut(&mut self) {
        self.open = None;
        self.gate.set_muted(true, 0);
        self.gate.apply(&mut [0.0; RAMP], 0);
    }

    /// The next frames for the output, which asked for them `now`.
    pub fn fill(&mut self, out: &mut [f32], now: i64) {
        // First of all: an order that comes later counts for the next ones.
        let open = self.controls.open_since();
        if open != self.open {
            self.gate.set_muted(true, 0);
            // Only what was said after it: and as long as the engine still
            // has a trace of what came before, not that either. Where that
            // begins may not be known yet: the next piece asks again.
            self.open = open.filter(|since| {
                let at = self.matcher.number_after(*since, HOLD);
                at.map(|at| self.gate.set_muted(false, at)).is_some()
            });
        }
        let at = self.matcher.pull(out, now);
        self.gate.apply(out, at);
        let n = &self.numbers;
        n.queued.store(self.matcher.delay() as u32, Relaxed);
        n.drift.store(self.matcher.drift_ppm().to_bits(), Relaxed);
        n.gaps.store(self.matcher.gaps(), Relaxed);
        n.frames.fetch_add(out.len() as u64, Relaxed);
    }
}

#[cfg(test)]
mod tests;
