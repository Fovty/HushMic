// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Threads that ask sound drivers. A driver may take its time, and a bad one
//! never answers; a call that waits for it cannot be taken back. So whatever
//! asks one does it on a thread of its own, and somebody else looks at the
//! clock. A thread that stays away too long is given up: it does nothing
//! more, should it ever come back, and another one takes its place.

use super::com::{wait_for_any, Event};
use super::Error;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::*};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// [`Error::code`] for a driver that gives no answer, or no sound
/// (`ERROR_TIMEOUT` as an `HRESULT`).
pub const LATE: i32 = 0x8007_05b4_u32 as i32;

/// So many threads may be given up at a time. One more would only wait where
/// they wait.
const MOST: usize = 4;
static GIVEN_UP: AtomicUsize = AtomicUsize::new(0);

/// A thread and the way to end it. Letting go of this does nothing to it.
#[derive(Clone)]
pub struct Worker(Arc<Sign>);

/// What the thread looks at, and what shows how it is.
pub struct Sign {
    stop: AtomicBool,
    wake: Event,
    beats: AtomicU32,
    state: Mutex<State>,
    over: Condvar,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Runs,
    GivenUp,
    Over,
}

/// Why a wait ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Woken {
    /// The thread is to end.
    Stop,
    Event,
    /// The time is over.
    Late,
}

impl Sign {
    pub fn is_stop(&self) -> bool {
        self.stop.load(Acquire)
    }

    /// Waits for the event, or until the thread is to end.
    pub fn wait_for(&self, event: &Event, time: Duration) -> Woken {
        if self.is_stop() {
            return Woken::Stop;
        }
        // SAFETY: both events live longer than this call.
        match unsafe { wait_for_any(&[self.wake.handle(), event.handle()], Some(time)) } {
            Some(0) => Woken::Stop,
            Some(_) => Woken::Event,
            None => Woken::Late,
        }
    }

    /// Does nothing for that time. True: the thread is to end.
    pub fn rest(&self, time: Duration) -> bool {
        self.is_stop() || self.wake.wait(Some(time))
    }

    /// Another round of the thread's loop: one that makes none hangs.
    pub fn beat(&self) {
        self.beats.fetch_add(1, Relaxed);
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Worker {
    /// `work` looks at its sign after every call that may take long. The
    /// stack is large enough for the engine.
    pub fn start(name: &str, work: impl FnOnce(&Sign) + Send + 'static) -> Result<Worker, Error> {
        if GIVEN_UP.load(Relaxed) >= MOST {
            return Err(Error {
                call: "the sound driver",
                code: LATE,
            });
        }
        let sign = Arc::new(Sign {
            stop: AtomicBool::new(false),
            wake: Event::new()?,
            beats: AtomicU32::new(0),
            state: Mutex::new(State::Runs),
            over: Condvar::new(),
        });
        let over = Over(Arc::clone(&sign));
        std::thread::Builder::new()
            .name(name.into())
            .stack_size(2 << 20)
            .spawn(move || work(&over.0))
            .map_err(|e| Error {
                call: "CreateThread",
                code: windows::core::Error::from(e).code().0,
            })?;
        Ok(Worker(sign))
    }

    /// Tells it to end, and does not wait for that.
    pub fn stop(&self) {
        self.0.stop.store(true, Release);
        self.0.wake.set();
    }

    pub fn is_over(&self) -> bool {
        *self.0.state() == State::Over
    }

    /// Whether it ended within that time.
    pub fn over_within(&self, time: Duration) -> bool {
        let state = self.0.state();
        let wait = self
            .0
            .over
            .wait_timeout_while(state, time, |s| *s != State::Over);
        *wait.unwrap_or_else(PoisonError::into_inner).0 == State::Over
    }

    /// See the module.
    pub fn give_up(&self) {
        self.stop();
        let mut state = self.0.state();
        if *state == State::Runs {
            *state = State::GivenUp;
            GIVEN_UP.fetch_add(1, Relaxed);
        }
    }

    /// How many rounds its loop has made.
    pub fn beats(&self) -> u32 {
        self.0.beats.load(Relaxed)
    }
}

/// Also when it panics.
struct Over(Arc<Sign>);

impl Drop for Over {
    fn drop(&mut self) {
        let mut state = self.0.state();
        if *state == State::GivenUp {
            GIVEN_UP.fetch_sub(1, Relaxed);
        }
        *state = State::Over;
        self.0.over.notify_all();
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Instant;

    const LONG: Duration = Duration::from_secs(20);

    /// Whoever starts one: they share the count of those given up.
    pub(in super::super) fn alone() -> MutexGuard<'static, ()> {
        static ONE: Mutex<()> = Mutex::new(());
        ONE.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[test]
    fn it_ends_when_told() {
        let _alone = alone();
        let w = Worker::start("w", |sign| while !sign.rest(LONG) {}).unwrap();
        assert!(!w.is_over() && !w.over_within(Duration::from_millis(20)));
        w.stop();
        assert!(w.over_within(LONG) && w.is_over());
        // And once more is no harm.
        w.stop();
        w.give_up();
        assert_eq!(GIVEN_UP.load(Relaxed), 0);
    }

    #[test]
    fn it_wakes_for_what_happens_first() {
        let _alone = alone();
        let event = Arc::new(Event::new().unwrap());
        let (theirs, (tx, rx)) = (Arc::clone(&event), channel());
        let w = Worker::start("w", move |sign| {
            tx.send(sign.wait_for(&theirs, Duration::from_millis(1)))
                .unwrap();
            for _ in 0..3 {
                sign.beat();
                tx.send(sign.wait_for(&theirs, LONG)).unwrap();
            }
        })
        .unwrap();
        assert_eq!(rx.recv(), Ok(Woken::Late));
        event.set();
        assert_eq!(rx.recv(), Ok(Woken::Event));
        w.stop();
        assert_eq!(rx.recv(), Ok(Woken::Stop));
        // It stays told, however often it asks.
        assert_eq!(rx.recv(), Ok(Woken::Stop));
        assert_eq!(w.beats(), 3);
    }

    /// Four drivers that hang are enough; when one of them comes back, there
    /// is room again.
    #[test]
    fn those_given_up_are_counted() {
        let _alone = alone();
        let (free, wait) = channel::<()>();
        let wait = Arc::new(Mutex::new(wait));
        let hang = || {
            let wait = Arc::clone(&wait);
            Worker::start("hangs", move |_| wait.lock().unwrap().recv().unwrap())
        };
        let all: Vec<Worker> = (0..MOST).map(|_| hang().unwrap()).collect();
        all.iter().for_each(Worker::give_up);
        all.iter().for_each(Worker::give_up);
        assert_eq!(hang().err().map(|e| e.code), Some(LATE));
        free.send(()).unwrap();
        let start = Instant::now();
        while !all.iter().any(Worker::is_over) {
            assert!(start.elapsed() < LONG);
            std::thread::yield_now();
        }
        let more = hang().unwrap();
        (0..MOST).for_each(|_| free.send(()).unwrap());
        assert!(all.iter().chain([&more]).all(|w| w.over_within(LONG)));
        assert_eq!(GIVEN_UP.load(Relaxed), 0);
    }

    #[test]
    fn one_that_panics_is_over() {
        let _alone = alone();
        let w = Worker::start("w", |_| panic!("as planned")).unwrap();
        assert!(w.over_within(LONG));
    }
}
