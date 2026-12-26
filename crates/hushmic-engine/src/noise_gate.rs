// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The optional noise gate: once what is left after the suppression stays
//! below a threshold, the output goes to exact zeros (issue #42: faint
//! typing between sentences, audible once a recording is amplified). Off
//! unless the user turns it on.
//!
//! It runs on the DSP worker, on each hop the engine made, before the hop
//! reaches the meter, the Mic check tap and the output ring: the window
//! shows and replays what apps hear. It adds no latency. The level is the
//! hop's RMS, not its peak: what the models leave of a key press is a
//! short click, so against speech it measures about 10 dB lower that way.
//!
//! A hop at or above the threshold opens the gate from its first sample
//! on (a 5 ms ramp, no click); below it the gate stays open for
//! [`HOLD_HOPS`], which carries it over the gaps inside and between words,
//! then fades out over [`FADE`]. No hysteresis: the hold already keeps it
//! from chattering, and a lower closing threshold would let typing just
//! under the opening one hold it open after every sentence.
//!
//! Measured on speech with typed-over pauses (both models, three typing
//! levels): the typing left reached -64 dBFS RMS, speech sat at -33 (the
//! median), and at -60 the gate let none of the typing through and cut
//! 0.5 % of the speech hops, all of them 58 dB below the rest.

use hushmic_denoiser::HOP;

/// Samples an opening gate ramps over (5 ms).
pub const ATTACK: usize = 240;
/// Hops the gate stays open after the last one at or above the threshold
/// (250 ms).
pub const HOLD_HOPS: u32 = 25;
/// Samples a closing gate fades over (50 ms).
pub const FADE: usize = 5 * HOP;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoiseGate {
    /// The threshold as a mean square; none: off.
    threshold: Option<f32>,
    gain: f32,
    /// Hops left to stay open below the threshold.
    hold: u32,
}

impl Default for NoiseGate {
    fn default() -> Self {
        Self::new()
    }
}

/// A hop's mean square. A non-finite sample makes it NaN, which is at or
/// above no threshold.
fn mean_square(hop: &[f32; HOP]) -> f32 {
    hop.iter().map(|s| s * s).sum::<f32>() / HOP as f32
}

impl NoiseGate {
    /// Off, and open.
    pub const fn new() -> NoiseGate {
        NoiseGate {
            threshold: None,
            gain: 1.0,
            hold: 0,
        }
    }

    /// The threshold in dBFS (RMS), or none to turn the gate off. Heard
    /// from the next hop on; an open gate closes no faster for it.
    pub fn set_threshold_db(&mut self, db: Option<f32>) {
        self.threshold = db.map(|db| 10f32.powf(db / 10.0));
    }

    /// The stream starts over: closed until something is loud enough, or
    /// open while the gate is off.
    pub fn reset(&mut self) {
        self.gain = if self.threshold.is_some() { 0.0 } else { 1.0 };
        self.hold = 0;
    }

    /// Gate one hop. `filtered`: the hop came out of the suppression; one
    /// that apps hear unfiltered (bypass, the passthrough tier) is left
    /// alone, the threshold was not chosen for it. Returns the hop's mean
    /// square before the gate. Arithmetic only.
    pub fn process(&mut self, hop: &mut [f32; HOP], filtered: bool) -> f32 {
        let level = mean_square(hop);
        let open = match self.threshold {
            Some(t) if filtered => {
                if level >= t {
                    self.hold = HOLD_HOPS;
                    true
                } else if self.hold > 0 {
                    self.hold -= 1;
                    true
                } else {
                    false
                }
            }
            _ => {
                self.hold = 0;
                true
            }
        };
        if open {
            if self.gain < 1.0 {
                self.ramp(hop, 1.0 / ATTACK as f32);
            }
        } else if self.gain > 0.0 {
            self.ramp(hop, -1.0 / FADE as f32);
        } else {
            hop.fill(0.0);
        }
        level
    }

    fn ramp(&mut self, hop: &mut [f32; HOP], step: f32) {
        for s in hop.iter_mut() {
            self.gain = (self.gain + step).clamp(0.0, 1.0);
            // never `s * 0.0`: that keeps a sign or a NaN
            *s = if self.gain == 0.0 {
                0.0
            } else {
                *s * self.gain
            };
        }
    }

    pub fn gain(&self) -> f32 {
        self.gain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hop whose RMS is `db` dBFS.
    fn hop(db: f32) -> [f32; HOP] {
        let a = 10f32.powf(db / 20.0);
        std::array::from_fn(|i| if i % 2 == 0 { a } else { -a })
    }

    fn gate(db: f32) -> NoiseGate {
        let mut g = NoiseGate::new();
        g.set_threshold_db(Some(db));
        g.reset();
        g
    }

    fn silent(h: &[f32; HOP]) -> bool {
        h.iter().all(|v| v.to_bits() == 0)
    }

    #[test]
    fn off_changes_no_bit() {
        let mut g = NoiseGate::new();
        g.reset();
        for db in [-120.0, -70.0, -20.0] {
            let mut h = hop(db);
            h[3] = -0.0;
            let was = h;
            g.process(&mut h, true);
            assert!(h.iter().zip(&was).all(|(a, b)| a.to_bits() == b.to_bits()));
        }
    }

    #[test]
    fn an_open_gate_changes_no_bit() {
        let mut g = gate(-60.0);
        g.process(&mut hop(-30.0), true);
        for _ in 0..50 {
            let mut h = hop(-30.0);
            g.process(&mut h, true);
            assert_eq!(h, hop(-30.0));
        }
    }

    #[test]
    fn below_the_threshold_it_holds_then_fades_then_is_exact_zero() {
        let mut g = gate(-60.0);
        g.process(&mut hop(-30.0), true);
        for i in 0..HOLD_HOPS {
            let mut h = hop(-64.0);
            g.process(&mut h, true);
            assert_eq!(h, hop(-64.0), "hop {i} of the hold");
        }
        let mut last = f32::INFINITY;
        for i in 0..FADE / HOP {
            let mut h = hop(-64.0);
            g.process(&mut h, true);
            assert!(!silent(&h), "hop {i} of the fade");
            for v in h {
                assert!(v.abs() <= last, "down, never up");
                last = v.abs();
            }
        }
        for _ in 0..3 {
            let mut h = hop(-64.0);
            g.process(&mut h, true);
            assert!(silent(&h));
        }
    }

    #[test]
    fn a_pause_shorter_than_the_hold_never_closes_it() {
        let mut g = gate(-60.0);
        g.process(&mut hop(-30.0), true);
        for _ in 0..10 {
            for _ in 0..HOLD_HOPS {
                g.process(&mut hop(-90.0), true);
                assert_eq!(g.gain(), 1.0);
            }
            g.process(&mut hop(-59.0), true);
            assert_eq!(g.gain(), 1.0);
        }
    }

    #[test]
    fn it_opens_within_the_hop_that_is_loud_enough() {
        let mut g = gate(-60.0);
        let mut h = hop(-70.0);
        g.process(&mut h, true);
        assert!(silent(&h), "a fresh stream starts closed");
        let mut h = hop(-59.0);
        g.process(&mut h, true);
        let full = hop(-59.0);
        assert!(h[0].abs() > 0.0 && h[0].abs() < 0.01 * full[0].abs());
        assert!(h[..ATTACK].windows(2).all(|w| w[1].abs() >= w[0].abs()));
        assert_eq!(h[ATTACK..], full[ATTACK..]);
    }

    #[test]
    fn a_word_during_the_fade_opens_it_from_where_it_is() {
        let mut g = gate(-60.0);
        g.process(&mut hop(-30.0), true);
        for _ in 0..HOLD_HOPS + 2 {
            g.process(&mut hop(-90.0), true);
        }
        let mid = g.gain();
        assert!(mid > 0.5 && mid < 0.7, "{mid}");
        let mut h = hop(-30.0);
        g.process(&mut h, true);
        assert!(h[0].abs() >= mid * hop(-30.0)[0].abs(), "no step down");
        assert_eq!(g.gain(), 1.0);
    }

    #[test]
    fn unfiltered_hops_pass_and_the_level_is_the_one_before_the_gate() {
        let mut g = gate(-60.0);
        // closed on filtered sound, opened by bypass with a ramp
        let mut h = hop(-70.0);
        let level = g.process(&mut h, true);
        assert!(silent(&h) && (10.0 * level.log10() + 70.0).abs() < 0.1);
        g.process(&mut hop(-70.0), false);
        let mut h = hop(-70.0);
        g.process(&mut h, false);
        assert_eq!(h, hop(-70.0));
        // back to filtering: no hold is owed, it fades out
        g.process(&mut hop(-70.0), true);
        assert!(g.gain() < 1.0);
    }

    #[test]
    fn turning_it_off_opens_it_and_a_garbled_hop_does_not() {
        let mut g = gate(-60.0);
        let mut bad = hop(-20.0);
        bad[7] = f32::NAN;
        g.process(&mut bad, true);
        assert!(silent(&bad));
        g.set_threshold_db(None);
        g.process(&mut hop(-70.0), true);
        assert_eq!(g.gain(), 1.0);
        let mut h = hop(-70.0);
        g.process(&mut h, true);
        assert_eq!(h, hop(-70.0));
    }
}
