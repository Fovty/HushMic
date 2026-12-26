// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What keeps the engine running while somebody looks at a page that shows
//! or plays its sound. Nobody records HushMic's microphone for that here:
//! the daemon is told, again and again, and stops listening by itself when
//! it hears no more of it (a window that crashed).

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// It is told again this often; it forgets after 2.5 s.
const EVERY: Duration = Duration::from_secs(1);

/// A page that is still there counts as looked at until nobody has touched
/// the computer for this long. An open microphone keeps Windows from going
/// to sleep, and the engine and the picture use the processor meanwhile.
const AWAY: Duration = Duration::from_secs(5 * 60);

/// Whether the user is away, who touched the computer `untouched` ago. A page
/// that began at `since` is looked at for that long, whoever opened it.
pub fn away(untouched: Duration, since: Instant) -> bool {
    untouched >= AWAY && since.elapsed() >= AWAY
}

/// Who looks, in the whole process. The next page starts to look before the
/// last one stops, so they are counted, and one thread does the telling: in
/// order, and without a page that waits for the daemon.
pub struct Listeners {
    state: Mutex<State>,
    changed: Condvar,
    /// Tells the daemon that somebody looks, or nobody any more.
    tell: Box<dyn Fn(bool) + Send + Sync>,
    /// [`away`], for a page that began then.
    away: Box<dyn Fn(Instant) -> bool + Send + Sync>,
}

#[derive(Default)]
struct State {
    looking: usize,
    /// When the latest of them began.
    since: Option<Instant>,
    /// The thread is there.
    telling: bool,
}

/// Somebody who looks, until this is dropped.
pub struct Looking(Arc<Listeners>);

impl Listeners {
    pub fn new(
        tell: impl Fn(bool) + Send + Sync + 'static,
        away: impl Fn(Instant) -> bool + Send + Sync + 'static,
    ) -> Arc<Listeners> {
        Arc::new(Listeners {
            state: Mutex::default(),
            changed: Condvar::new(),
            tell: Box::new(tell),
            away: Box::new(away),
        })
    }

    pub fn look(self: &Arc<Listeners>) -> Looking {
        let mut s = self.state.lock().unwrap();
        s.looking += 1;
        s.since = Some(Instant::now());
        if !s.telling {
            let me = Arc::clone(self);
            s.telling = std::thread::Builder::new()
                .name("hushmic-looking".into())
                .spawn(move || me.run())
                .is_ok();
        }
        Looking(Arc::clone(self))
    }

    fn run(&self) {
        loop {
            let (looking, since) = {
                let s = self.state.lock().unwrap();
                (s.looking > 0, s.since)
            };
            let away = since.is_some_and(|t| (self.away)(t));
            (self.tell)(looking && !away);
            let mut s = self.state.lock().unwrap();
            if looking {
                let looks = |s: &mut State| s.looking > 0;
                drop(self.changed.wait_timeout_while(s, EVERY, looks).unwrap());
            } else if s.looking == 0 {
                s.telling = false;
                return;
            }
        }
    }
}

impl Drop for Looking {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().looking -= 1;
        self.0.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};

    const LONG: Duration = Duration::from_secs(30);

    fn listeners() -> (Arc<Listeners>, Receiver<bool>) {
        let (tx, rx) = channel();
        let tell = move |on| {
            let _ = tx.send(on);
        };
        (Listeners::new(tell, |_| false), rx)
    }

    #[test]
    fn it_tells_at_once_again_and_when_it_is_over() {
        let (l, told) = listeners();
        let start = Instant::now();
        let page = l.look();
        assert_eq!(told.recv_timeout(LONG), Ok(true));
        assert_eq!(told.recv_timeout(LONG), Ok(true));
        assert!(start.elapsed() >= EVERY, "not more often than needed");
        drop(page);
        assert_eq!(told.recv_timeout(LONG), Ok(false));
        assert_eq!(told.recv_timeout(EVERY * 2), Err(RecvTimeoutError::Timeout));
        // and all of it again
        let page = l.look();
        assert_eq!(told.recv_timeout(LONG), Ok(true));
        drop(page);
        assert_eq!(told.recv_timeout(LONG), Ok(false));
    }

    #[test]
    fn one_page_that_goes_does_not_end_it_for_the_next() {
        let (l, told) = listeners();
        let live = l.look();
        assert_eq!(told.recv_timeout(LONG), Ok(true));
        let settings = l.look();
        drop(live);
        for _ in 0..2 {
            assert_eq!(told.recv_timeout(LONG), Ok(true));
        }
        drop(settings);
        assert_eq!(told.recv_timeout(LONG), Ok(false));
    }

    #[test]
    fn nobody_looks_when_the_user_is_away() {
        let gone = Arc::new(AtomicBool::new(true));
        let (tx, told) = channel();
        let tell = move |on| {
            let _ = tx.send(on);
        };
        let theirs = Arc::clone(&gone);
        let l = Listeners::new(tell, move |_| theirs.load(Ordering::Relaxed));
        let page = l.look();
        assert_eq!(told.recv_timeout(LONG), Ok(false));
        assert_eq!(told.recv_timeout(LONG), Ok(false), "and it stays so");
        gone.store(false, Ordering::Relaxed);
        let mut back = (0..3).map(|_| told.recv_timeout(LONG));
        assert!(back.any(|on| on == Ok(true)), "the mouse moves");
        drop(page);
        let mut over = (0..3).map(|_| told.recv_timeout(LONG));
        assert!(over.any(|on| on == Ok(false)));
    }

    #[test]
    fn a_page_that_has_just_opened_is_looked_at() {
        let now = Instant::now();
        assert!(!away(AWAY * 9, now));
        // (a computer that has just started has no time to go back to)
        if let Some(long_ago) = now.checked_sub(AWAY) {
            assert!(away(AWAY, long_ago));
            assert!(!away(AWAY - EVERY, long_ago), "somebody reads it");
        }
    }

    /// The daemon takes its time; the pages do not wait for it, and what it
    /// hears last is how things are.
    #[test]
    fn a_slow_daemon_hears_the_latest() {
        let (tx, told) = channel();
        let (go, wait) = channel::<()>();
        let wait = Mutex::new(wait);
        let tell = move |on| {
            tx.send(on).unwrap();
            let _ = wait.lock().unwrap().recv_timeout(LONG);
        };
        let l = Listeners::new(tell, |_| false);
        let page = l.look();
        assert_eq!(told.recv_timeout(LONG), Ok(true));
        drop(page);
        let page = l.look();
        drop(page);
        let page = l.look();
        go.send(()).unwrap();
        assert_eq!(told.recv_timeout(LONG), Ok(true));
        drop(page);
        go.send(()).unwrap();
        assert_eq!(told.recv_timeout(LONG), Ok(false));
        let _page = l.look();
        go.send(()).unwrap();
        assert_eq!(told.recv_timeout(LONG), Ok(true));
    }
}
