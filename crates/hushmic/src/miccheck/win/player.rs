// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Replay of a frozen take with same-word switching, on the output the user
//! hears: the [`Mixer`] through the [`feeder`](crate::miccheck::win::feeder).
//! There is one way to play, which switches, seeks and loops without a gap,
//! and nothing of the take is ever written to a file.

pub use crate::miccheck::mixer::PlayerState;
use crate::miccheck::mixer::{in_lap, Mixer};
use crate::miccheck::take::FrozenTake;
use crate::miccheck::types::{Listen, PlaybackKind};
pub use crate::miccheck::win::feeder::Playhead as Clock;
use crate::miccheck::win::feeder::{Feeder, Open};
use std::sync::Arc;
use std::time::Instant;

/// Nothing to delete: no player leaves a file behind here.
pub fn remove_files() {}

/// A replay in progress. Dropping it fades the sound out.
pub struct Player {
    feeder: Feeder<Mixer>,
    frames: usize,
}

impl Player {
    /// Start `take` at `at` (0..=1) on `side`. It loops until stopped, or
    /// with `once` ends at the take's end.
    #[cfg(windows)]
    pub fn start(
        take: Arc<FrozenTake>,
        side: Listen,
        at: f32,
        _kind: PlaybackKind,
        once: bool,
    ) -> Option<Player> {
        let speakers = crate::miccheck::win::speakers::speakers;
        Some(Player::on(speakers, take, side, at, once))
    }

    /// The same on what `open` opens.
    fn on(open: impl Open, take: Arc<FrozenTake>, side: Listen, at: f32, once: bool) -> Player {
        let frames = take.frames();
        let mixer = Mixer::new(take, side, frame(at, frames)).once(once);
        Player {
            feeder: Feeder::start(mixer, open),
            frames,
        }
    }

    pub fn set_side(&mut self, side: Listen) {
        self.feeder.change(move |m| m.set_side(side));
    }

    /// Play `take` (this one at another strength) from where it is.
    pub fn set_take(&mut self, take: Arc<FrozenTake>) {
        self.feeder.change(move |m| m.set_take(take));
    }

    pub fn seek(&mut self, at: f32) {
        self.feeder.seek(frame(at, self.frames) as u64);
    }

    /// The take's length (frames).
    pub fn frames(&self) -> usize {
        self.frames
    }

    /// The playhead's clock, for a reader that wants it every frame.
    pub fn clock(&self) -> Option<Arc<Clock>> {
        Some(Arc::clone(self.feeder.playhead()))
    }

    /// The playhead, 0..=1 of the take (in the lap it is in).
    pub fn position(&self) -> f32 {
        in_lap(self.feeder.playhead().heard(Instant::now()), self.frames)
    }

    pub fn poll(&mut self) -> PlayerState {
        self.feeder.state()
    }

    pub fn kind(&self) -> PlaybackKind {
        PlaybackKind::Seamless
    }
}

fn frame(at: f32, frames: usize) -> usize {
    (at.clamp(0.0, 1.0) * frames as f32) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::miccheck::mixer::{CROSSFADE, SEEK_FADE};
    use crate::miccheck::win::feeder::desk::{self, settled, until, Desk};

    const FRAMES: usize = 48_000;

    /// How loud frame `i` of the raw side is: it says which one it is.
    fn level(i: usize) -> f32 {
        (i + 1) as f32 / 65_536.0
    }

    /// The clean side is the raw one times `gain`.
    fn take(gain: f32) -> Arc<FrozenTake> {
        let raw: Vec<f32> = (0..FRAMES).map(level).collect();
        let clean = raw.iter().map(|x| x * gain).collect();
        Arc::new(FrozenTake::from_audio(raw, clean))
    }

    fn play(at: f32, once: bool) -> (Player, Desk) {
        desk::play(|open| Player::on(open, take(-1.0), Listen::HushMic, at, once))
    }

    /// Has `ask` ask for something, and returns the last of the `frames` that
    /// are heard from then on.
    fn ask(p: &mut Player, desk: &mut Desk, frames: usize, ask: impl FnOnce(&mut Player)) -> f32 {
        desk.is_full();
        ask(p);
        settled(&p.feeder);
        let ready = desk.ready();
        *desk.take(ready + frames).last().unwrap()
    }

    #[test]
    fn a_replay_changes_side_and_strength_where_it_is() {
        let (mut p, mut desk) = play(0.25, false);
        let mut hears = |gain: f32, change: fn(&mut Player)| {
            let x = ask(&mut p, &mut desk, CROSSFADE + 1, change);
            assert_eq!(x, gain * level(FRAMES / 4 + desk.given - 1));
        };
        hears(-1.0, |_| ());
        hears(1.0, |p| p.set_side(Listen::Original));
        hears(1.0, |p| p.set_take(take(-0.5)));
        hears(-0.5, |p| p.set_side(Listen::HushMic));
        assert_eq!(p.poll(), PlayerState::Playing);
    }

    #[test]
    fn a_seek_goes_to_that_part_of_the_take() {
        let (mut p, mut desk) = play(0.5, false);
        assert_eq!(p.position(), 0.5, "where it begins");
        // On into the second lap.
        desk.take(FRAMES * 3 / 4);
        let clock = p.clock().unwrap();
        desk.shows(&clock, FRAMES as u64 * 3 / 4, FRAMES as u64 * 5 / 4);
        assert!((0.25..0.29).contains(&p.position()), "of that lap");
        let part = FRAMES * 3 / 4;
        let x = ask(&mut p, &mut desk, 2 * SEEK_FADE + 1, |p| p.seek(0.75));
        assert_eq!(x, -level(part + SEEK_FADE));
        assert_eq!(p.position(), 0.75, "at once, and until it is heard");
        let heard = (desk.given - 1) as u64;
        desk.shows(&clock, heard, (FRAMES + part + SEEK_FADE) as u64);
    }

    #[test]
    fn a_replay_goes_round_until_it_is_dropped_or_ends_with_the_take() {
        let (mut p, mut desk) = play(0.0, false);
        assert_eq!(desk.take(FRAMES * 2 + 1_000).len(), FRAMES * 2 + 1_000);
        assert_eq!(p.poll(), PlayerState::Playing);
        drop(p);
        assert_eq!(desk.buffer(480).0, SEEK_FADE);
        let (mut p, mut desk) = play(0.0, true);
        assert_eq!((p.frames(), desk.take(FRAMES * 2).len()), (FRAMES, FRAMES));
        desk.finishes();
        until("it ends", || p.poll() == PlayerState::Ended);
    }
}
