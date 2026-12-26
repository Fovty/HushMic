// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Recording a microphone, or HushMic's own, through `pw-record`: for the
//! level first run shows and for Mic check's fallback.

use super::probe::{Ended, Why};
use super::proc::{self, Purpose};
use super::stream::{self, F32Reader, Header, SampleEndian, StreamInfo};
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// How a recording is ended from outside.
#[derive(Default)]
pub(super) struct Stop {
    set: AtomicBool,
    /// The recorder child's pid while it is unreaped: [`Recorder`]'s drop
    /// ends it so a read blocked in the thread returns. See [`record`] for
    /// the locking.
    pid: Mutex<Option<u32>>,
}

impl Stop {
    pub(super) fn is_set(&self) -> bool {
        self.set.load(Ordering::Acquire)
    }

    pub(super) fn set(&self) {
        self.set.store(true, Ordering::Release);
        if let Some(pid) = *self.pid.lock().unwrap() {
            // not reaped yet (see `pid`)
            crate::sys::ask_pid_to_end(pid);
        }
    }
}

/// A thread that records, and the means to end it from outside.
pub(super) struct Recorder {
    stop: Arc<Stop>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Recorder {
    /// Unpark the thread (it waits between recordings).
    pub(super) fn wake(&self) {
        if let Some(t) = &self.thread {
            t.thread().unpark();
        }
    }

    /// Run `body(stop)` on a new thread; it must pass it to [`record`] and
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
            thread: Some(thread),
        })
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop.set();
        if let Some(t) = self.thread.take() {
            t.thread().unpark();
            let _ = t.join();
        }
    }
}

/// Record `node` as 48 kHz mono f32 until `stop` is set, the stream ends,
/// or `sink` returns false, handing each chunk to `sink`. Owns and reaps
/// its pw-record child.
///
/// `stop` holds the child's pid while it is unreaped. The pid is published
/// under the lock only while `stop` is still clear, and taken under the lock
/// before the reap, so [`Recorder`]'s drop either sees the pid (and ends
/// the child) or this sees `stop` (and never blocks on a read), and a pid
/// is never signalled after reuse.
pub(super) fn record(
    node: &str,
    purpose: Purpose,
    stop: &Stop,
    mut sink: impl FnMut(&[f32]) -> bool,
) -> Ended {
    let mut child = match proc::spawn_record_pipe(node, purpose) {
        Ok(c) => c,
        Err(_) => return Ended::Died(Why::Gone),
    };
    {
        let mut slot = stop.pid.lock().unwrap();
        if stop.is_set() {
            drop(slot);
            proc::stop_child(&mut child);
            return Ended::Stopped;
        }
        *slot = Some(child.id());
    }
    let reap = |child: &mut Child| {
        stop.pid.lock().unwrap().take();
        proc::stop_child(child);
    };
    let ended = |why: Why| {
        if stop.is_set() {
            Ended::Stopped
        } else {
            Ended::Died(why)
        }
    };
    let Some(mut stdout) = child.stdout.take() else {
        reap(&mut child);
        return Ended::Died(Why::Gone);
    };
    let mut reader = match stream::read_header(&mut stdout) {
        Ok(Header::Parsed(StreamInfo {
            channels: 1,
            sample_rate: 48_000,
            endian,
        })) => F32Reader::new(stdout, endian, 16 * 1024),
        Ok(Header::Raw(prefix)) => {
            F32Reader::new_with_prefix(stdout, SampleEndian::Le, 16 * 1024, &prefix)
        }
        Ok(Header::Parsed(_)) | Err(_) => {
            reap(&mut child);
            // An old pw-cat that cannot write to a pipe exits before its
            // first byte (unless we stopped it ourselves).
            return ended(Why::Unsupported);
        }
    };
    let mut chunk = Vec::with_capacity(4096);
    let end = loop {
        if stop.is_set() {
            break Ended::Stopped;
        }
        match reader.read_samples(&mut chunk) {
            Ok(true) => {
                if !sink(&chunk) {
                    break Ended::Stopped;
                }
            }
            _ => break ended(Why::Gone),
        }
    };
    reap(&mut child);
    end
}

/// [`record`] for the level first run shows.
pub(super) fn listen(target: &str, stop: &Stop, sink: impl FnMut(&[f32]) -> bool) -> Ended {
    record(target, Purpose::Level, stop, sink)
}

/// The record target for `node`: the node itself when it is there, else
/// the source a chain on "System default" follows (never HushMic's own
/// node or a monitor). None: nothing to record now.
pub(super) fn resolve(node: Option<&str>) -> Option<String> {
    let dump = crate::pipewire::pw_dump();
    match node {
        Some(n) => {
            // Without a snapshot, try it anyway: pw-record's own failure
            // is the answer then.
            let present = dump.as_deref().is_none_or(|d| {
                crate::pipewire::parse_pwdump_nodes(d)
                    .iter()
                    .any(|s| s.name == n)
            });
            present.then(|| n.to_string())
        }
        None => {
            let prior = crate::controller::persisted_prior_default();
            match dump.as_deref() {
                Some(d) => crate::pipewire::followed_default(d, prior.as_deref()),
                None => crate::pipewire::get_default_source()
                    .filter(|d| crate::config::can_own_profile(d))
                    .or(prior),
            }
        }
    }
}
