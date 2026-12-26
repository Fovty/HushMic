// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The sound thread at the other end of a [`Feeder`], played by a test: it
//! takes a buffer when the test says so, and the test turns its clock.

use super::*;
use std::sync::mpsc::channel;

/// Only a test that hangs waits this long. An output that stands still
/// ([`STALL`]) takes 8 s to be found, and more than 30 s where many tests
/// share one processor.
const LONG: Duration = Duration::from_secs(300);

/// Waits for what another thread is about to do.
pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + LONG;
    while !done() {
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Everything asked of the source so far has reached it.
pub fn settled<S: Source>(f: &Feeder<S>) {
    let (tx, rx) = channel();
    f.change(move |_| tx.send(()).unwrap());
    rx.recv_timeout(LONG).unwrap();
    until("the seek is under way", || {
        f.shared.orders.lock().unwrap().seek.is_none()
    });
}

/// An output whose clock the test turns.
#[derive(Clone, Default)]
pub struct Fake {
    heard: Arc<AtomicU64>,
    finished: Arc<AtomicBool>,
    pub lost: Arc<Mutex<Option<Failure>>>,
}

impl Output for Fake {
    fn heard(&self) -> u64 {
        self.heard.load(Ordering::Acquire)
    }

    fn finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }

    fn lost(&self) -> Option<Failure> {
        self.lost.lock().unwrap().clone()
    }
}

pub struct Desk {
    fill: Fill,
    pub output: Fake,
    /// Frames the output has got so far.
    pub given: usize,
}

/// Has `start` start a feeder, or what has one, on such an output.
pub fn play<F>(start: impl FnOnce(Opener) -> F) -> (F, Desk) {
    let (tx, rx) = channel();
    let feeder = start(Box::new(move |channels, fill| {
        assert_eq!(channels as usize, fill.channels);
        let output = Fake::default();
        let desk = Desk {
            fill,
            output: output.clone(),
            given: 0,
        };
        tx.send(desk).expect("the test waits for it");
        Ok(Box::new(output))
    }));
    let desk = rx.recv_timeout(LONG).expect("an output is opened");
    (feeder, desk)
}

pub type Opener = Box<dyn FnOnce(u16, Fill) -> Result<Box<dyn Output>, Failure> + Send>;

impl Desk {
    /// Frames the feeder has ready.
    pub fn ready(&self) -> usize {
        self.fill.ready.held() / self.fill.channels
    }

    /// Frames given so far that were none of the source's.
    pub fn dry(&self) -> u64 {
        self.fill.flow.dry.load(Ordering::Acquire)
    }

    /// One buffer of `frames`, whatever is ready.
    pub fn buffer(&mut self, frames: usize) -> (usize, Vec<f32>) {
        let mut x = vec![7.0; frames * self.fill.channels];
        let n = self.fill.fill(&mut x);
        self.given += n;
        assert!(x[n * self.fill.channels..].iter().all(|&v| v == 0.0));
        (n, x)
    }

    /// The next `frames` as an output takes them that never runs dry.
    pub fn take(&mut self, frames: usize) -> Vec<f32> {
        let mut all = Vec::new();
        for n in [480, 441, 1_056, 128, 960].into_iter().cycle() {
            let left = frames - all.len() / self.fill.channels;
            if left == 0 {
                break;
            }
            let n = n.min(left);
            let closed = || self.fill.flow.closed.load(Ordering::Acquire);
            until("the feeder fills up", || self.ready() >= n || closed());
            let (got, x) = self.buffer(n);
            all.extend_from_slice(&x[..got * self.fill.channels]);
            if got < n {
                break;
            }
        }
        all
    }

    /// The feeder has filled up and waits.
    pub fn is_full(&self) {
        until("it fills up again", || self.ready() >= LEAD);
    }

    /// The feeder has not let go of the output yet.
    pub fn is_open(&self) -> bool {
        Arc::strong_count(&self.output.heard) > 1
    }

    /// Whether the sound is to fade out and end.
    pub fn is_told_to_stop(&self) -> bool {
        self.fill.flow.stop.load(Ordering::Acquire)
    }

    /// The output has played `heard` frames.
    pub fn hears(&self, heard: u64) {
        self.output.heard.store(heard, Ordering::Release);
    }

    /// It has, and the playhead gets to `at`, no further than it may run on
    /// by itself.
    pub fn shows(&self, playhead: &Playhead, heard: u64, at: u64) {
        self.hears(heard);
        let now = || playhead.heard(Instant::now());
        until("the playhead gets there", || now() >= at);
        let now = now();
        assert!((at..=at + AHEAD).contains(&now), "{now}, not {at}");
    }

    /// It has played everything, or is gone.
    pub fn finishes(&self) {
        self.output.finished.store(true, Ordering::Release);
    }
}
