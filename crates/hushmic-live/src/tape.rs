// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What a player gives to the output it plays on. Windows' default output may
//! change in the middle of a sound: what the old one took and nobody heard
//! any more is given to the new one again. So nothing is missing, and the
//! count of what was heard stays true.

/// Frames that are kept for that: a second, more than any output holds.
const KEPT: u64 = 48_000;

pub struct Tape<F> {
    make: F,
    channels: usize,
    /// The last frames `make` wrote, each at its number modulo [`KEPT`].
    kept: Vec<f32>,
    /// How many frames it wrote.
    made: u64,
    /// It wrote fewer than it was asked for: there are no more.
    all: bool,
    /// The next frame to give, and the first this output got.
    next: u64,
    begun: u64,
    heard: u64,
}

impl<F: FnMut(&mut [f32]) -> usize> Tape<F> {
    /// `make` writes the next frames and says how many.
    pub fn new(channels: u16, make: F) -> Tape<F> {
        let channels = channels.max(1).into();
        Tape {
            make,
            channels,
            kept: vec![0.0; KEPT as usize * channels],
            made: 0,
            all: false,
            next: 0,
            begun: 0,
            heard: 0,
        }
    }

    /// The next frames for the output: fills `out`, with silence after the
    /// last of them.
    pub fn give(&mut self, out: &mut [f32]) {
        let ch = self.channels;
        let mut out = &mut out[..];
        while self.next < self.made && out.len() >= ch {
            let at = (self.next % KEPT) as usize;
            let frames = (out.len() / ch)
                .min((self.made - self.next) as usize)
                .min(KEPT as usize - at);
            let (now, later) = out.split_at_mut(frames * ch);
            now.copy_from_slice(&self.kept[at * ch..][..frames * ch]);
            self.next += frames as u64;
            out = later;
        }
        let asked = out.len() / ch;
        if asked == 0 {
            return;
        }
        let mut wrote = 0;
        if !self.all {
            wrote = (self.make)(&mut out[..asked * ch]).min(asked);
            self.all = wrote < asked;
            for frame in out[..wrote * ch].chunks_exact(ch) {
                let at = (self.made % KEPT) as usize;
                self.kept[at * ch..][..ch].copy_from_slice(frame);
                self.made += 1;
            }
            self.next = self.made;
        }
        out[wrote * ch..].fill(0.0);
    }

    /// The output has played so many frames since it began. Returns how many
    /// were heard in all.
    pub fn played(&mut self, frames: u64) -> u64 {
        let heard = self.begun.saturating_add(frames).min(self.made);
        self.heard = self.heard.max(heard);
        self.heard
    }

    /// From here on for another output.
    pub fn again(&mut self) {
        self.heard = self.heard.max(self.made.saturating_sub(KEPT));
        self.next = self.heard;
        self.begun = self.heard;
    }

    /// There are no more, and all of them were heard.
    pub fn is_over(&self) -> bool {
        self.all && self.heard >= self.made
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two channels: a frame's number, and the same below zero.
    fn numbers(count: usize) -> Tape<impl FnMut(&mut [f32]) -> usize> {
        let mut at = 0;
        Tape::new(2, move |out: &mut [f32]| {
            let frames = (out.len() / 2).min(count - at);
            for frame in &mut out.as_chunks_mut().0[..frames] {
                at += 1;
                *frame = [at as f32, -(at as f32)];
            }
            frames
        })
    }

    fn take(tape: &mut Tape<impl FnMut(&mut [f32]) -> usize>, frames: usize) -> Vec<usize> {
        let mut out = vec![7.0; frames * 2];
        tape.give(&mut out);
        let number = |[one, other]: &[f32; 2]| {
            assert_eq!(*one, -other);
            *one as usize
        };
        out.as_chunks().0.iter().map(number).collect()
    }

    fn from_to(from: usize, to: usize) -> Vec<usize> {
        (from..=to).collect()
    }

    #[test]
    fn one_output_gets_every_frame_once() {
        let mut t = numbers(1_000);
        assert_eq!(take(&mut t, 480), from_to(1, 480));
        assert_eq!(t.played(100), 100);
        assert_eq!(take(&mut t, 480), from_to(481, 960));
        assert_eq!(t.played(480), 480);
        let last = take(&mut t, 480);
        assert_eq!(last[..40], from_to(961, 1_000));
        assert!(last[40..].iter().all(|n| *n == 0));
        assert_eq!(t.played(960), 960);
        assert!(!t.is_over(), "40 are still to be heard");
        assert_eq!(take(&mut t, 480), [0; 480]);
        assert_eq!(t.played(1_440), 1_000, "silence does not count");
        assert!(t.is_over());
    }

    /// The end lies at the end of a buffer: nobody knows before the next.
    #[test]
    fn an_end_at_the_end_of_a_buffer() {
        let mut t = numbers(480);
        assert_eq!(take(&mut t, 480), from_to(1, 480));
        assert_eq!(t.played(480), 480);
        assert!(!t.is_over());
        assert_eq!(take(&mut t, 480), [0; 480]);
        assert!(t.is_over());
    }

    #[test]
    fn another_output_begins_with_what_nobody_heard() {
        let mut t = numbers(1_000_000);
        // Far enough that what is kept went round.
        for k in 1..=250 {
            take(&mut t, 480);
            t.played(k * 480 - 200);
        }
        let heard = 250 * 480 - 200;
        t.again();
        assert_eq!(take(&mut t, 150), from_to(heard + 1, heard + 150));
        assert_eq!(t.played(0), heard as u64, "it only begins");
        // The rest of the old ones, and new ones right behind.
        assert_eq!(take(&mut t, 480), from_to(heard + 151, heard + 630));
        assert_eq!(t.played(630), heard as u64 + 630);
        // This one goes at once.
        t.again();
        t.again();
        assert_eq!(take(&mut t, 10), from_to(heard + 631, heard + 640));
    }

    /// An output that takes much and plays nothing.
    #[test]
    fn more_than_is_kept_is_lost() {
        let mut t = numbers(1_000_000);
        take(&mut t, 2 * KEPT as usize + 5);
        t.again();
        assert_eq!(t.played(0), KEPT + 5);
        let first = KEPT as usize + 6;
        assert_eq!(take(&mut t, 480), from_to(first, first + 479));
    }

    #[test]
    fn another_output_after_the_end() {
        let mut t = numbers(1_000);
        take(&mut t, 1_440);
        t.played(900);
        t.again();
        let last = take(&mut t, 200);
        assert_eq!(last[..100], from_to(901, 1_000));
        assert!(last[100..].iter().all(|n| *n == 0));
        assert!(!t.is_over());
        t.played(100);
        assert!(t.is_over());
    }
}
