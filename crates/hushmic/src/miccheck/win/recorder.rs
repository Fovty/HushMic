// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The microphone first run listens to, on Windows: HushMic's own recorder
//! ([`hushmic_live::win::record`]).

use super::probe::Ended;
use super::win::hear::hear;
use hushmic_live::win::record;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::Thread;

/// How a recording is ended from outside.
#[derive(Default)]
pub(super) struct Stop(AtomicBool);

impl Stop {
    pub(super) fn is_set(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    pub(super) fn set(&self) {
        self.0.store(true, Ordering::Release);
    }
}

/// A thread that records, and the means to end it from outside. Dropping it
/// does not wait: a driver may take its time to close the microphone.
pub(super) struct Recorder {
    stop: Arc<Stop>,
    thread: Thread,
}

impl Recorder {
    /// Unpark the thread (it waits between recordings).
    pub(super) fn wake(&self) {
        self.thread.unpark();
    }

    /// Run `body(stop)` on a new thread; it must pass it to [`listen`] and
    /// return soon after `stop` is set (a thread waiting between
    /// recordings parks; `Drop` unparks it). None: no thread.
    pub(super) fn spawn(name: &str, body: impl FnOnce(&Stop) + Send + 'static) -> Option<Recorder> {
        let stop = Arc::new(Stop::default());
        let s = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || body(&s))
            .ok()?;
        Some(Recorder {
            stop,
            thread: thread.thread().clone(),
        })
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop.set();
        self.wake();
    }
}

/// Record the microphone `id` ([`resolve`]) as 48 kHz mono until `stop` is
/// set, it ends, or `sink` returns false.
pub(super) fn listen(id: &str, stop: &Stop, sink: &mut dyn FnMut(&[f32]) -> bool) -> Ended {
    let start = |take, end| record::Recorder::start(Some(id), take, end);
    hear(start, || stop.is_set(), sink)
}

/// The microphone to record for `id`. Which one "System default" is, the
/// daemon knows, and the page asks for that one: Windows' own word for it
/// may be HushMic's microphone.
pub(super) fn resolve(id: Option<&str>) -> Option<String> {
    id.map(str::to_string)
}
