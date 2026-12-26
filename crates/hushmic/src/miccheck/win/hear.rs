// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! A microphone's sound on its way from the thread Windows records on to
//! the one that looks at it.

use super::super::probe::{Ended, Why};
use super::queue::queue;
use hushmic_live::proto::Fault;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

/// So many samples may wait (0.2 s). What does not fit is lost, and a level
/// is no worse for it.
const ROOM: usize = 9_600;
/// Without sound the reader looks up this often.
const TICK: Duration = Duration::from_millis(200);

/// A microphone that went is looked for so often, and so soon again, before
/// it counts as gone: one that was just plugged in ends its first streams
/// while Windows still sets it up.
const TRIES: u32 = 4;
const AGAIN: Duration = Duration::from_millis(250);
/// A recording that went well for so long goes on at once when it ends:
/// that is how Windows tells of a microphone's new settings.
const WELL: Duration = Duration::from_secs(1);

/// What a recorder calls with its sound, and with why it ended; both on its
/// own thread.
pub type Take = Box<dyn FnMut(&[f32]) + Send>;
pub type End = Box<dyn FnOnce(Fault) + Send>;

/// Hands what the recorder hears that `start` starts to `sink`, on this
/// thread, until it is `stopped`, `sink` returns false or the recorder ends
/// by itself. `sink` is called without sound too: it is the one that
/// notices when nobody looks any more. Whoever stops it unparks this thread.
///
/// A recording that ends because the microphone went is started again.
pub fn hear<R>(
    mut start: impl FnMut(Take, End) -> R,
    stopped: impl Fn() -> bool,
    sink: &mut dyn FnMut(&[f32]) -> bool,
) -> Ended {
    let mut tries = 0;
    loop {
        let (begun, mut heard) = (Instant::now(), false);
        let fault = hear_once(&mut start, &stopped, &mut |x| {
            heard |= !x.is_empty();
            sink(x)
        });
        let why = match fault {
            None => return Ended::Stopped,
            Some(Fault::MicDenied) => Why::Denied,
            Some(Fault::MicBusy { .. }) => Why::Busy,
            Some(_) => Why::Gone,
        };
        let well = heard && begun.elapsed() >= WELL;
        tries = if well { 0 } else { tries + 1 };
        // (A driver that fails otherwise may take its time for every try.)
        let again = well || fault == Some(Fault::MicGone) && tries <= TRIES;
        if why != Why::Gone || !again {
            return Ended::Died(why);
        }
        // A level does not stand still meanwhile.
        if heard && !sink(&[0.0; 4_800]) {
            return Ended::Stopped;
        }
        let until = Instant::now() + if well { Duration::ZERO } else { AGAIN };
        while Instant::now() < until {
            if stopped() || !sink(&[]) {
                return Ended::Stopped;
            }
            std::thread::park_timeout(until.saturating_duration_since(Instant::now()));
        }
    }
}

/// One recording; returns why it ended, if it did so by itself.
fn hear_once<R>(
    start: impl FnOnce(Take, End) -> R,
    stopped: impl Fn() -> bool,
    sink: &mut dyn FnMut(&[f32]) -> bool,
) -> Option<Fault> {
    let (mut put, mut take) = queue(ROOM);
    let (tell, ended) = channel();
    let (me, me_too) = (std::thread::current(), std::thread::current());
    let recorder = start(
        Box::new(move |samples| {
            put.put(samples);
            me.unpark();
        }),
        Box::new(move |fault| {
            let _ = tell.send(fault);
            me_too.unpark();
        }),
    );
    let (mut samples, mut fault) = ([0.0; 4_800], None);
    let end = loop {
        let n = take.take(&mut samples);
        if stopped() || !sink(&samples[..n]) {
            break None;
        }
        if n > 0 {
            continue;
        }
        if fault.is_some() {
            break fault;
        }
        fault = ended.try_recv().ok();
        // (when it has ended, its last sound may have come since the look)
        if fault.is_none() {
            std::thread::park_timeout(TICK);
        }
    };
    drop(recorder);
    end
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    /// Recorders that end one after the other: each hears so many blocks of
    /// 10 ms, no more than there is room for, and ends a while later.
    fn recorders(all: Vec<(u32, Duration, Fault)>) -> impl FnMut(Take, End) {
        let (mut all, mut k) = (all.into_iter(), 0);
        move |mut take, end| {
            let (blocks, later, fault) = all.next().expect("no more than that");
            let first = k;
            k += blocks;
            std::thread::spawn(move || {
                (first..k).for_each(|k| take(&[(k + 1) as f32; 480]));
                std::thread::sleep(later);
                end(fault);
            });
        }
    }

    /// Everything `all` hear, one value for each block.
    fn hears(all: Vec<(u32, Duration, Fault)>) -> (Ended, Vec<u32>) {
        let mut got = Vec::new();
        let end = hear(recorders(all), || false, &mut |x| {
            got.extend_from_slice(x);
            true
        });
        let blocks = got.chunks(480);
        assert!(blocks.clone().all(|b| b == [b[0]; 480]), "in order");
        (end, blocks.map(|b| b[0] as u32).collect())
    }

    const AT_ONCE: Duration = Duration::ZERO;

    #[test]
    fn the_sound_arrives_in_order_and_then_the_reason_it_ended() {
        let detail = String::new();
        for (blocks, fault, why) in [
            (15, Fault::MicDenied, Why::Denied),
            (15, Fault::MicBusy { by: None }, Why::Busy),
            (0, Fault::MicDenied, Why::Denied),
            (0, Fault::MicFailed { detail }, Why::Gone),
        ] {
            let (end, got) = hears(vec![(blocks, AT_ONCE, fault)]);
            assert_eq!(end, Ended::Died(why));
            assert_eq!(got, (1..=blocks).collect::<Vec<_>>());
        }
    }

    #[test]
    fn a_microphone_that_goes_is_looked_for_before_it_counts_as_gone() {
        let gone = |blocks, later| (blocks, later, Fault::MicGone);
        // It was just plugged in: two streams die at once, one a little
        // later, and it is there. Then somebody pulls it out.
        let mut all = vec![gone(0, AT_ONCE); 2];
        all.extend([gone(10, AT_ONCE), gone(15, WELL)]);
        all.extend(vec![gone(0, AT_ONCE); 1 + TRIES as usize]);
        let begun = Instant::now();
        let (end, got) = hears(all);
        assert_eq!(end, Ended::Died(Why::Gone));
        assert!(begun.elapsed() >= AGAIN * (3 + TRIES));
        let mut want: Vec<u32> = (1..=10).collect();
        want.extend([0; 10]);
        want.extend(11..=25);
        want.extend([0; 10]);
        assert_eq!(got, want, "the level falls between them");
    }

    #[test]
    fn a_recording_that_went_well_goes_on_whatever_ended_it() {
        let detail = String::new();
        let (end, got) = hears(vec![
            (1, WELL, Fault::MicFailed { detail }),
            (1, WELL, Fault::AudioService),
            (0, AT_ONCE, Fault::AudioService),
        ]);
        assert_eq!(end, Ended::Died(Why::Gone));
        assert_eq!(got.into_iter().filter(|k| *k > 0).sum::<u32>(), 1 + 2);
    }

    struct Open(Arc<AtomicBool>);

    impl Drop for Open {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }

    /// Its last sound and its end come between two looks of the reader's.
    #[test]
    fn what_came_right_before_the_end_is_heard() {
        let mut got = 0;
        let start = recorders(vec![(15, AT_ONCE, Fault::MicDenied)]);
        let end = hear(start, || false, &mut |x| {
            if x.is_empty() {
                std::thread::sleep(Duration::from_millis(20));
            }
            got += x.len();
            true
        });
        assert_eq!((end, got), (Ended::Died(Why::Denied), 15 * 480));
    }

    /// Also while it waits for a microphone that went: it is not started
    /// again then.
    #[test]
    fn a_stop_ends_the_wait_for_the_next_recording() {
        let gone = vec![(1, AT_ONCE, Fault::MicGone)];
        let waits = Cell::new(false);
        let end = hear(recorders(gone), || waits.get(), &mut |x| {
            // (the level that falls when the recording has ended)
            waits.set(x.contains(&0.0));
            true
        });
        assert_eq!(end, Ended::Stopped);
    }

    #[test]
    fn it_ends_when_told_and_lets_go_of_the_recorder() {
        let open = Arc::new(AtomicBool::new(false));
        // nothing to hear, and nobody looks any more
        let mut calls = 0;
        let end = hear(
            |take, end| {
                open.store(true, Ordering::Release);
                (Open(Arc::clone(&open)), take, end)
            },
            || false,
            &mut |x| {
                assert!(x.is_empty());
                calls += 1;
                calls < 3
            },
        );
        assert_eq!((end, calls), (Ended::Stopped, 3));
        assert!(!open.load(Ordering::Acquire));
        // stopped from outside
        let stop = Arc::new(AtomicBool::new(false));
        let (s, reader) = (Arc::clone(&stop), std::thread::current());
        std::thread::spawn(move || {
            s.store(true, Ordering::Release);
            reader.unpark();
        });
        let end = hear(
            |take, end| (take, end),
            || stop.load(Ordering::Acquire),
            &mut |_| true,
        );
        assert_eq!(end, Ended::Stopped);
    }
}
