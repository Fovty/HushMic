// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The device's clock: which piece of time an isochronous transfer covers.
//!
//! A frame is 1 ms. Time is Windows' interrupt time in ticks of 100 ns, the
//! clock usbip-win2 counts the bus' frames by: a transfer's first frame is
//! its start in whole milliseconds, and Windows works out from it when the
//! sound was recorded.

/// Ticks a second, a millisecond.
pub const SECOND: u64 = 10_000_000;
pub const MS: u64 = SECOND / 1000;

/// Up to here a late transfer is caught up with: the sound of the time that
/// passed is still delivered. Later than that the time is given up, as a
/// real bus never repeats a frame.
const LATE: u64 = 20 * MS;

#[derive(Debug, Default)]
pub struct Clock {
    /// Where the next transfer starts. None: nothing runs.
    next: Option<u64>,
    /// How much faster than Windows' clock this one runs, parts per million.
    ppm: i32,
    /// What the division left over, in millionths of a tick.
    rest: i64,
    /// How often time was given up.
    pub gaps: u64,
}

impl Clock {
    /// Runs this much faster from the next transfer on. (A real microphone
    /// has a crystal of its own, some 10 to 100 ppm off; this one keeps
    /// exact time, unless a test wants it to be off.)
    pub fn set_ppm(&mut self, ppm: i32) {
        self.ppm = ppm.clamp(-100_000, 100_000);
    }

    /// The next transfer starts a stream anew.
    pub fn stop(&mut self) {
        self.next = None;
    }

    /// Start and end of a transfer of `frames` frames that was asked for at
    /// `now`: right behind the one before.
    pub fn take(&mut self, now: u64, frames: u32) -> (u64, u64) {
        let start = match self.next {
            Some(next) if next + LATE >= now => next,
            before => {
                self.gaps += u64::from(before.is_some());
                now
            }
        };
        let ticks = frames as i64 * MS as i64;
        self.rest += ticks * self.ppm as i64;
        let less = self.rest.div_euclid(1_000_000);
        self.rest = self.rest.rem_euclid(1_000_000);
        let end = start + (ticks - less) as u64;
        self.next = Some(end);
        (start, end)
    }

    /// How far everything that waits has to move when a transfer that ended
    /// at `end` is only answered `now`: 0 while catching up is enough.
    pub fn slip(&mut self, now: u64, end: u64) -> u64 {
        let late = now.saturating_sub(end);
        if late <= LATE {
            return 0;
        }
        if let Some(next) = &mut self.next {
            *next += late;
        }
        self.gaps += 1;
        late
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfers_follow_each_other_without_a_gap() {
        let mut c = Clock::default();
        assert_eq!(c.take(5_000, 10), (5_000, 105_000));
        // Asked for ahead, in time and a little late: always right behind.
        assert_eq!(c.take(5_010, 10), (105_000, 205_000));
        assert_eq!(c.take(204_000, 10), (205_000, 305_000));
        assert_eq!(c.take(500_000, 10), (305_000, 405_000));
        assert_eq!(c.gaps, 0);
        // More than 20 ms late: from now on.
        assert_eq!(c.take(605_001, 10), (605_001, 705_001));
        assert_eq!(c.gaps, 1);
        // A stream that starts anew has no gap.
        c.stop();
        assert_eq!(c.take(6_100_000, 1), (6_100_000, 6_110_000));
        assert_eq!(c.gaps, 1);
    }

    #[test]
    fn what_was_answered_much_too_late_moves_the_rest() {
        let mut c = Clock::default();
        let first = c.take(0, 10).1;
        c.take(0, 10);
        assert_eq!(c.slip(first + 20 * MS, first), 0);
        assert_eq!(c.gaps, 0);
        assert_eq!(c.slip(first + 300 * MS, first), 300 * MS);
        assert_eq!(c.gaps, 1);
        assert_eq!(c.take(0, 10).0, (20 + 300) * MS);
        // A clock that went back (it must not) is no reason to panic.
        assert_eq!(c.slip(0, first), 0);
    }

    #[test]
    fn a_clock_that_is_off_is_off_by_exactly_that() {
        for ppm in [-100_000, -731, -1, 0, 1, 50, 731, 100_000] {
            let mut c = Clock::default();
            c.set_ppm(ppm);
            let mut end = 0;
            for i in 0..100_000 {
                let (start, e) = c.take(end, 10);
                assert_eq!((i, start), (i, end));
                end = e;
            }
            let exact = 1e10 * (1.0 - ppm as f64 / 1e6);
            assert!((end as f64 - exact).abs() <= 1.0, "{ppm}: {end}");
        }
    }

    /// Two years without a restart of Windows.
    #[test]
    fn it_runs_for_years() {
        let mut c = Clock::default();
        let long = 2 * 365 * 24 * 3600 * SECOND;
        assert_eq!(c.take(long, 10), (long, long + 100_000));
    }
}
