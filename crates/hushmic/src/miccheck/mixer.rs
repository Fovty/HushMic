// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What a replay of a frozen take sounds like, sample by sample, whichever
//! player carries it to the speakers: switching sides is "the next sample
//! comes from the other take" with a 20 ms crossfade, a seek is a 5 ms fade
//! out and in, and a take re-rendered at another strength takes over at the
//! same position (a 20 ms crossfade). A replay loops: past the take's end
//! it starts over (5 ms out, 5 ms in) until Stop.

use super::take::FrozenTake;
use super::types::Listen;
#[cfg(any(windows, test))]
use super::win::feeder::{Next, Source};
use std::sync::Arc;

/// Side switch: 20 ms crossfade.
pub const CROSSFADE: usize = 960;
/// Seek: 5 ms fade out, jump, 5 ms fade in.
pub const SEEK_FADE: usize = 240;

/// The sample generator. Pure: unit-tested without any process.
pub struct Mixer {
    take: Arc<FrozenTake>,
    pos: usize,
    side: Listen,
    /// Crossfading from this side; samples done of [`CROSSFADE`].
    fade: Option<(Listen, usize)>,
    /// Crossfading from this take (the one before a new strength);
    /// samples done of [`CROSSFADE`].
    retake: Option<(Arc<FrozenTake>, usize)>,
    /// Fading out before a jump to `.0`; samples done of [`SEEK_FADE`].
    seek: Option<(usize, usize)>,
    /// Fade-in samples left after a jump or at the start.
    fade_in: usize,
    /// Times the take started over (the replay loops until Stop).
    laps: u64,
    /// Stop: the take ends where the fade out lands, no lap follows.
    ending: bool,
    /// The take plays once: no lap follows its end.
    once: bool,
}

impl Mixer {
    /// Start at `pos`, fading in (a take never starts with a click).
    pub fn new(take: Arc<FrozenTake>, side: Listen, pos: usize) -> Mixer {
        Mixer {
            pos: pos.min(take.frames()),
            take,
            side,
            fade: None,
            retake: None,
            seek: None,
            fade_in: SEEK_FADE,
            laps: 0,
            ending: false,
            once: false,
        }
    }

    /// The take plays once, then ends (no lap).
    pub fn once(mut self, once: bool) -> Mixer {
        self.once = once;
        self
    }

    /// Fade out from here and end (Stop).
    pub fn finish(&mut self) {
        self.ending = true;
        self.seek(self.take.frames());
    }

    /// Frames played since the start, every lap counted: the playhead's
    /// clock runs on this (it never steps back at a lap).
    pub fn unrolled(&self) -> u64 {
        self.laps * self.take.frames() as u64 + self.pos as u64
    }

    /// Where a jump to `to` lands in [`Self::unrolled`] frames.
    pub fn unrolled_at(&self, to: usize) -> u64 {
        self.laps * self.take.frames() as u64 + to.min(self.take.frames()) as u64
    }

    fn sample(take: &FrozenTake, side: Listen, i: usize) -> f32 {
        match side {
            Listen::HushMic => take.clean[i],
            Listen::Original => take.raw[i],
        }
    }

    /// Sample `i` of `take` on the side heard, mid side-crossfade too.
    fn heard(&self, take: &FrozenTake, i: usize) -> f32 {
        let v = Self::sample(take, self.side, i);
        match self.fade {
            Some((from, done)) => {
                let g = (done + 1) as f32 / CROSSFADE as f32;
                Self::sample(take, from, i) * (1.0 - g) + v * g
            }
            None => v,
        }
    }

    pub fn side(&self) -> Listen {
        self.side
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn frames(&self) -> usize {
        self.take.frames()
    }

    /// Continue on `side` from the next sample, crossfading. A switch back
    /// during a running crossfade reverses it from where it stands, so the
    /// output never jumps.
    pub fn set_side(&mut self, side: Listen) {
        if side == self.side {
            return;
        }
        self.fade = match self.fade {
            Some((from, done)) if from == side => Some((self.side, CROSSFADE - done)),
            _ => Some((self.side, 0)),
        };
        self.side = side;
    }

    /// Go on with `take` (the same audio at another strength, the same
    /// length) from the next sample, crossfading from the one playing. A
    /// take of another length is not this one: it is ignored.
    pub fn set_take(&mut self, take: Arc<FrozenTake>) {
        if take.frames() != self.take.frames() {
            return;
        }
        let old = std::mem::replace(&mut self.take, take);
        self.retake = Some((old, 0));
    }

    /// Jump to frame `to` after a short fade out.
    pub fn seek(&mut self, to: usize) {
        let to = to.min(self.take.frames());
        self.seek = Some(match self.seek {
            Some((_, done)) => (to, done),
            None => (to, 0),
        });
    }

    /// Fill `out` from the current position; returns the samples written
    /// (fewer than `out.len()` only at the end, after Stop: past the take's
    /// end it starts over).
    pub fn render(&mut self, out: &mut [f32]) -> usize {
        let mut n = 0;
        while n < out.len() {
            if let Some((to, done)) = self.seek {
                if done >= SEEK_FADE {
                    self.pos = to;
                    self.seek = None;
                    self.fade = None;
                    self.fade_in = SEEK_FADE;
                    continue;
                }
            }
            if self.pos >= self.take.frames() {
                if self.ending || self.once || self.take.frames() == 0 {
                    break;
                }
                // the last 5 ms faded out: start over, fading in
                self.pos = 0;
                self.laps += 1;
                self.fade_in = SEEK_FADE;
                continue;
            }
            let mut v = self.heard(&self.take, self.pos);
            if let Some((old, done)) = self.retake.take() {
                let g = (done + 1) as f32 / CROSSFADE as f32;
                v = self.heard(&old, self.pos) * (1.0 - g) + v * g;
                self.retake = (done + 1 < CROSSFADE).then_some((old, done + 1));
            }
            if let Some((from, done)) = self.fade {
                self.fade = (done + 1 < CROSSFADE).then_some((from, done + 1));
            }
            if let Some((to, done)) = self.seek {
                v *= 1.0 - (done + 1) as f32 / SEEK_FADE as f32;
                self.seek = Some((to, done + 1));
            }
            if self.fade_in > 0 {
                v *= (SEEK_FADE - self.fade_in + 1) as f32 / SEEK_FADE as f32;
                self.fade_in -= 1;
            }
            // The take's last 5 ms fade out: it ends without a click.
            let left = self.take.frames() - self.pos;
            if left < SEEK_FADE {
                v *= left as f32 / SEEK_FADE as f32;
            }
            out[n] = v;
            n += 1;
            self.pos += 1;
        }
        n
    }
}

#[cfg(any(windows, test))]
impl Source for Mixer {
    const NAME: &'static str = "replay";

    fn channels(&self) -> usize {
        1
    }

    fn position(&self) -> u64 {
        self.unrolled()
    }

    fn seek(&mut self, to: u64) -> u64 {
        Mixer::seek(self, to as usize);
        self.unrolled_at(to as usize)
    }

    fn seeking(&self) -> bool {
        self.seek.is_some()
    }

    fn next(&mut self, max: usize) -> Result<Next, String> {
        // up to where the fade out before a jump ends
        let max = match self.seek {
            Some((_, done)) if done < SEEK_FADE => max.min(SEEK_FADE - done),
            _ => max,
        };
        let mut out = vec![0.0; max];
        let n = self.render(&mut out);
        out.truncate(n);
        Ok(if n > 0 { Next::Sound(out) } else { Next::End })
    }
}

/// A playhead in frames heard, every lap counted, as 0..1 of the take:
/// the replay loops, so it starts over at each lap.
pub fn in_lap(heard: u64, frames: usize) -> f32 {
    if frames == 0 {
        return 0.0;
    }
    (heard % frames as u64) as f32 / frames as f32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerState {
    Playing,
    Ended,
    /// The player could not play (no output; on Linux no pw-cat, or one
    /// that cannot read a pipe). `early`: before any audio went out, so
    /// another player may be tried.
    Failed {
        early: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    /// raw = +1 everywhere, clean = -1 everywhere: the mix shows exactly
    /// how much of each side is in every sample.
    fn take(frames: usize) -> Arc<FrozenTake> {
        Arc::new(FrozenTake {
            raw: vec![1.0; frames],
            clean: vec![-1.0; frames],
            columns: Vec::new(),
            modes: Vec::new(),
            strengths: Vec::new(),
        })
    }

    fn render(m: &mut Mixer, n: usize) -> Vec<f32> {
        let mut out = vec![0f32; n];
        let k = m.render(&mut out);
        out.truncate(k);
        out
    }

    #[test]
    fn a_replay_fades_in_and_out() {
        let mut m = Mixer::new(take(2_000), Listen::Original, 0);
        let x = render(&mut m, 2_000);
        assert_eq!(x.len(), 2_000);
        assert!(
            (x[0] - 1.0 / SEEK_FADE as f32).abs() < 1e-6,
            "starts near 0"
        );
        assert!(x[..SEEK_FADE].windows(2).all(|w| w[1] > w[0]));
        assert!(x[SEEK_FADE..2_000 - SEEK_FADE].iter().all(|&v| v == 1.0));
        assert!(x[2_000 - SEEK_FADE..].windows(2).all(|w| w[1] < w[0]));
        assert!(
            (x[1_999] - 1.0 / SEEK_FADE as f32).abs() < 1e-6,
            "ends near 0"
        );
        // Stop: a 5 ms fade from where it stands, then nothing.
        let mut m = Mixer::new(take(48_000), Listen::Original, 0);
        render(&mut m, 1_000);
        m.finish();
        let x = render(&mut m, 1_000);
        assert_eq!(x.len(), SEEK_FADE);
        assert!(x.windows(2).all(|w| w[1] < w[0]));
        assert_eq!(*x.last().unwrap(), 0.0);
    }

    #[test]
    fn a_switch_crossfades_in_twenty_ms_at_the_same_position() {
        let mut m = Mixer::new(take(48_000), Listen::HushMic, 1000);
        render(&mut m, SEEK_FADE);
        assert_eq!(render(&mut m, 10), vec![-1.0; 10]);
        m.set_side(Listen::Original);
        let x = render(&mut m, CROSSFADE + 10);
        assert_eq!(
            m.position(),
            1010 + SEEK_FADE + CROSSFADE + 10,
            "no jump in position"
        );
        assert!(x.windows(2).all(|w| w[1] >= w[0]), "monotonic crossfade");
        assert!((x[CROSSFADE / 2] - 0.0).abs() < 0.01);
        assert_eq!(x[CROSSFADE - 1], 1.0);
        assert!(x[CROSSFADE..].iter().all(|&v| v == 1.0));
    }

    #[test]
    fn switching_back_mid_fade_reverses_without_a_jump() {
        let mut m = Mixer::new(take(48_000), Listen::HushMic, 0);
        m.set_side(Listen::Original);
        let a = render(&mut m, 300);
        m.set_side(Listen::HushMic);
        let b = render(&mut m, CROSSFADE);
        let step = 2.0 / CROSSFADE as f32 + 1e-6;
        assert!((b[0] - a[299]).abs() <= step, "{} -> {}", a[299], b[0]);
        assert!(b.windows(2).all(|w| w[1] <= w[0]));
        assert_eq!(*b.last().unwrap(), -1.0);
        assert_eq!(render(&mut m, 5), vec![-1.0; 5]);
    }

    /// A new take (another strength) takes over at the same position
    /// with a 20 ms crossfade, on the side heard; the original side is the
    /// same audio and does not move.
    #[test]
    fn a_new_take_crossfades_in_where_it_plays() {
        let quieter = |frames: usize| {
            Arc::new(FrozenTake {
                raw: vec![1.0; frames],
                clean: vec![-0.5; frames],
                columns: Vec::new(),
                modes: Vec::new(),
                strengths: Vec::new(),
            })
        };
        let mut m = Mixer::new(take(48_000), Listen::HushMic, 1000);
        render(&mut m, SEEK_FADE + 100);
        let at = m.position();
        m.set_take(quieter(48_000));
        let x = render(&mut m, CROSSFADE + 10);
        assert_eq!(m.position(), at + CROSSFADE + 10, "the same place");
        assert!((x[0] - -1.0).abs() < 0.01, "{}", x[0]);
        assert!((x[CROSSFADE / 2] - -0.75).abs() < 0.01);
        assert!(x.windows(2).all(|w| w[1] >= w[0] - 1e-6), "a ramp, no jump");
        assert_eq!(x[CROSSFADE + 5], -0.5);
        // the original side is the same in both
        m.set_take(take(48_000));
        m.set_side(Listen::Original);
        let y = render(&mut m, CROSSFADE * 2);
        assert_eq!(*y.last().unwrap(), 1.0);
        // another length is another take: ignored
        m.set_take(quieter(100));
        assert_eq!(m.frames(), 48_000);
    }

    #[test]
    fn a_seek_fades_out_jumps_and_fades_in() {
        let t = Arc::new(FrozenTake {
            raw: (0..48_000).map(|i| i as f32).collect(),
            clean: (0..48_000).map(|i| i as f32).collect(),
            columns: Vec::new(),
            modes: Vec::new(),
            strengths: Vec::new(),
        });
        let mut m = Mixer::new(Arc::clone(&t), Listen::HushMic, 100);
        m.seek(30_000);
        let x = render(&mut m, SEEK_FADE * 2 + 10);
        // Fade-out over the old position (under the start's fade-in),
        // then the new one fading in.
        assert!(x[..SEEK_FADE].iter().enumerate().all(|(k, &v)| {
            let g = (k + 1) as f32 / SEEK_FADE as f32;
            let want = (100 + k) as f32 * (1.0 - g) * g;
            (v - want).abs() < 1e-2
        }));
        assert_eq!(x[SEEK_FADE - 1], 0.0);
        assert!((x[SEEK_FADE] - 30_000.0 / SEEK_FADE as f32).abs() < 1e-2);
        assert_eq!(x[2 * SEEK_FADE + 5], (30_000 + SEEK_FADE + 5) as f32);
        assert_eq!(m.position(), 30_000 + SEEK_FADE + 10);
    }

    /// A replay loops until Stop: past the end (its last 5 ms faded out)
    /// it starts over, fading in, on the side it plays, and the unrolled
    /// count the playhead's clock runs on goes on rising.
    #[test]
    fn a_replay_loops_until_stop() {
        let mut m = Mixer::new(take(1000), Listen::Original, 900);
        let x = render(&mut m, 480);
        assert_eq!(x.len(), 480, "no end: it starts over");
        assert_eq!((m.position(), m.unrolled()), (380, 1380));
        assert!(x[99].abs() < 0.01, "faded out at the end: {}", x[99]);
        assert!(x[100].abs() < 0.01, "fades in at the start: {}", x[100]);
        assert_eq!(x[479], 1.0);
        // a hold (the other side) plays on across the next lap
        m.set_side(Listen::HushMic);
        let y = render(&mut m, 1000);
        assert_eq!(*y.last().unwrap(), -1.0);
        assert_eq!(m.side(), Listen::HushMic);
        assert_eq!(m.unrolled(), 2380);
        assert_eq!(in_lap(m.unrolled(), 1000), 0.38);
        // Stop: fades out and ends
        m.finish();
        let end = render(&mut m, 2000);
        assert_eq!(end.len(), SEEK_FADE);
        assert_eq!(render(&mut m, 480).len(), 0);
        let m = Mixer::new(take(1000), Listen::Original, 5000);
        assert_eq!(m.position(), 1000, "clamped");
    }

    /// First run's replay plays the take once: it ends at the take's end,
    /// its last 5 ms faded out, with no lap.
    #[test]
    fn a_take_played_once_ends_at_its_end() {
        let mut m = Mixer::new(take(1000), Listen::Original, 900).once(true);
        let x = render(&mut m, 480);
        assert_eq!(x.len(), 100, "the rest of the take, no more");
        assert!(x[99].abs() < 0.01, "faded out at the end: {}", x[99]);
        assert_eq!(render(&mut m, 480).len(), 0);
        assert_eq!(m.unrolled(), 1000);
    }

    /// A feeder marks where the jump is heard: it comes with the first frame
    /// of a block, and it goes to that place in the lap that plays.
    #[test]
    fn a_feeder_is_told_when_a_jump_comes_and_where_it_goes() {
        let mut m = Mixer::new(take(2_000), Listen::Original, 0);
        let next = |m: &mut Mixer, max| match m.next(max) {
            Ok(Next::Sound(x)) => x.len(),
            _ => 0,
        };
        assert_eq!(next(&mut m, 3_000), 3_000);
        assert_eq!(Source::seek(&mut m, 500), 2_500, "it is in its second lap");
        assert!(m.seeking());
        assert_eq!(next(&mut m, 480), SEEK_FADE, "the fade out alone");
        assert!(m.seeking());
        assert_eq!(next(&mut m, 480), 480);
        assert!(!m.seeking());
        assert_eq!(Source::position(&m), 2_500 + 480);
    }
}
