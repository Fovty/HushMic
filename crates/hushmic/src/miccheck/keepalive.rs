// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What keeps the chain running while a page listens, on PipeWire: it
//! stops when nobody records HushMic's microphone, so the window does.

use super::proc::{self, HUSHMIC_NODE};
use std::process::Child;
use std::time::{Duration, Instant};

/// A keep-alive that ended is started again at most this often.
const KEEP_ALIVE_RETRY: Duration = Duration::from_secs(1);

/// The keep-alive consumer ([`proc::spawn_keep_alive`]) on hushmic_source.
/// One lasts as long as the page listens, whatever the source does
/// meanwhile: a chain restart (a new meter and tap, or none for a moment),
/// a lost tap, the fallback streams. hushmic_source, in its own host,
/// outlives them all. A recorder stopped and started again just as a
/// restarted chain links its microphone has left another client's stream
/// in that graph stuck for good on PipeWire 1.0 (the CI's virtual
/// microphone went silent after it came back).
pub struct KeepAlive {
    child: Option<Child>,
    /// When it may be started again, after it ended or could not start.
    retry: Option<Instant>,
    /// Why the last one could not start.
    error: Option<std::io::ErrorKind>,
}

impl KeepAlive {
    pub fn start(now: Instant) -> KeepAlive {
        let mut k = KeepAlive {
            child: None,
            retry: None,
            error: None,
        };
        k.spawn(now);
        k
    }

    fn spawn(&mut self, now: Instant) {
        match proc::spawn_keep_alive(HUSHMIC_NODE) {
            Ok(c) => {
                self.child = Some(c);
                self.error = None;
            }
            Err(e) => {
                self.error = Some(e.kind());
                self.retry = Some(now + KEEP_ALIVE_RETRY);
            }
        }
    }

    /// Start it again if it ended, but not in a loop when it cannot run.
    pub fn poll(&mut self, now: Instant) {
        if let Some(c) = self.child.as_mut() {
            if let Ok(Some(_)) = c.try_wait() {
                // Without a consumer the chain goes idle.
                self.child = None;
                self.retry = Some(now + KEEP_ALIVE_RETRY);
            }
        }
        if self.child.is_none() && self.retry.is_some_and(|at| now >= at) {
            self.retry = None;
            self.spawn(now);
        }
    }

    /// Why it could not start, if it could not.
    pub fn error(&self) -> Option<std::io::ErrorKind> {
        self.error
    }
}

impl Drop for KeepAlive {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            proc::stop_child(&mut c);
        }
    }
}
