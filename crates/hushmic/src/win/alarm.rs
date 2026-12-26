// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Wakes the main loop at a time it names. One thread for all of them: the
//! loop always names the next one only, and most turns name another.

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Instant;

#[derive(Default)]
struct Next {
    at: Option<Instant>,
    ended: bool,
}

#[derive(Default)]
struct Shared {
    next: Mutex<Next>,
    changed: Condvar,
}

impl Shared {
    fn next(&self) -> MutexGuard<'_, Next> {
        self.next.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct Alarm(Arc<Shared>);

impl Alarm {
    /// `ring` runs on the alarm's thread, once for each time that comes.
    pub fn start(ring: impl Fn() + Send + 'static) -> Alarm {
        let shared = Arc::new(Shared::default());
        let theirs = shared.clone();
        let started = std::thread::Builder::new()
            .name("hushmic-alarm".into())
            .spawn(move || watch(&theirs, ring));
        if let Err(e) = started {
            eprintln!("hushmic: cannot start the alarm thread: {e}");
        }
        Alarm(shared)
    }

    /// The next time, instead of the one named before.
    pub fn set(&self, at: Option<Instant>) {
        let mut next = self.0.next();
        if next.at != at {
            next.at = at;
            self.0.changed.notify_one();
        }
    }
}

impl Drop for Alarm {
    fn drop(&mut self) {
        self.0.next().ended = true;
        self.0.changed.notify_one();
    }
}

fn watch(shared: &Shared, ring: impl Fn()) {
    let mut next = shared.next();
    while !next.ended {
        let now = Instant::now();
        next = match next.at {
            Some(at) if now >= at => {
                next.at = None;
                drop(next);
                ring();
                shared.next()
            }
            Some(at) => {
                let woken = shared.changed.wait_timeout(next, at - now);
                woken.unwrap_or_else(|e| e.into_inner()).0
            }
            None => {
                let woken = shared.changed.wait(next);
                woken.unwrap_or_else(|e| e.into_inner())
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn it_rings_once_and_only_for_the_last_time_named() {
        let (tx, rx) = channel();
        let alarm = Alarm::start(move || {
            let _ = tx.send(Instant::now());
        });
        let now = Instant::now();
        // Named, and taken back.
        alarm.set(Some(now + Duration::from_millis(20)));
        alarm.set(Some(now + Duration::from_secs(600)));
        let at = now + Duration::from_millis(80);
        alarm.set(Some(at));
        assert!(rx.recv_timeout(Duration::from_secs(20)).unwrap() >= at);
        assert!(rx.recv_timeout(Duration::from_millis(60)).is_err());
        // One that has passed already rings at once.
        alarm.set(Some(now));
        rx.recv_timeout(Duration::from_secs(20)).unwrap();
        // Its thread ends with it, and with that the only sender.
        alarm.set(Some(Instant::now() + Duration::from_secs(600)));
        drop(alarm);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(20)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
    }
}
