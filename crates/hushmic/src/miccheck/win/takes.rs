// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What `hushmic miccheck` records and plays: a few seconds from the
//! engine's tap, raw and clean of the same moment, kept in memory only, and
//! then one side of them after the other through the [`feeder`](super::feeder).

use super::super::mixer::{Mixer, PlayerState};
use super::super::source::{TapPoll, TapSource};
use super::super::take::{FrozenTake, Rolling};
use super::super::types::Listen;
use super::feeder::{Failure, Feeder, Open};
use crate::mictest::CANCELLED_MSG;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Between two looks, also at `cancel`.
const LOOK: Duration = Duration::from_millis(50);

/// Records `secs` seconds from the first sound on, which may take `opens`,
/// from the engine with this meter. Less if it came later than that.
pub fn record(
    meter: &Path,
    secs: u64,
    opens: Duration,
    cancel: &AtomicBool,
) -> Result<Arc<FrozenTake>, String> {
    let (mut rolling, mut done) = (Rolling::new(), Vec::new());
    let mut tap = TapSource::request(meter).ok();
    let limit = Instant::now() + opens + Duration::from_secs(secs);
    while rolling.held_secs() < secs as f32 && Instant::now() < limit {
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED_MSG.to_string());
        }
        let polled = tap
            .as_mut()
            .map(|t| t.poll(Instant::now(), &mut rolling, &mut done));
        done.clear();
        if !matches!(polled, Some(TapPoll::Waiting | TapPoll::Running)) {
            // The engine begins again, or a page wants the tap. A page does
            // not ask back at once, so this one gets it.
            rolling.clear();
            // (its name has to go before there can be another)
            drop(tap.take());
            tap = TapSource::request(meter).ok();
        }
        std::thread::sleep(LOOK);
    }
    match rolling.freeze() {
        Some(take) => Ok(Arc::new(take)),
        None => Err("the raw recording came out empty — is the microphone capturing?".into()),
    }
}

/// Plays one side of `take` to its end on what `open` opens. A replay that
/// is not over `margin` after its length is stuck.
pub fn play(
    take: &Arc<FrozenTake>,
    side: Listen,
    margin: Duration,
    cancel: &AtomicBool,
    open: impl Open,
) -> Result<(), String> {
    let feeder = Feeder::start(Mixer::new(Arc::clone(take), side, 0).once(true), open);
    let limit = Instant::now() + Duration::from_secs_f32(take.secs()) + margin;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED_MSG.to_string());
        }
        match (feeder.state(), feeder.why()) {
            (PlayerState::Ended, _) => return Ok(()),
            (_, Some(Failure::Output(why))) => {
                return Err(format!(
                    "playback failed ({why}) — is an output device available?"
                ))
            }
            (_, Some(Failure::Other(why))) => return Err(format!("playback failed ({why})")),
            _ if Instant::now() >= limit => {
                return Err("playback never finished — is an output device available?".into())
            }
            _ => std::thread::sleep(LOOK),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fake::{scratch, Engine};
    use super::super::feeder::desk::until;
    use super::super::feeder::{Fill, Output};
    use super::*;
    use hushmic_shm::tap;
    use std::sync::Mutex;

    const LONG: Duration = Duration::from_secs(30);

    fn is_one_piece(take: &FrozenTake) {
        let next = |w: &[f32]| w[1] - w[0] == 1.0 / 16_777_216.0;
        assert!(take.raw.windows(2).all(next), "without a gap");
        assert!(
            take.raw.iter().zip(&take.clean).all(|(r, c)| *r == -c),
            "both sides of the same moment"
        );
    }

    #[test]
    fn it_records_both_sides_of_the_same_moment() {
        let engine = Engine::start("both");
        let take = record(&engine.meter, 1, LONG, &AtomicBool::new(false)).unwrap();
        assert!((48_000..96_000).contains(&take.frames()));
        is_one_piece(&take);
        // and it lets go of the tap
        assert!(!tap::request_path(&engine.meter).exists());
    }

    #[test]
    fn it_takes_the_tap_back_from_a_page() {
        let engine = Engine::start("back");
        // (not enough for the check to be over before the page has asked)
        engine.until.store(2 * 48_000, Ordering::Relaxed);
        let meter = engine.meter.clone();
        let check = std::thread::spawn(move || record(&meter, 3, LONG, &AtomicBool::new(false)));
        until("the check has the tap", || engine.mapped() > 0);
        let (mut rolling, mut done) = (Rolling::new(), Vec::new());
        let mut page = None;
        until("the page has had it", || {
            let mut p = page
                .take()
                .or_else(|| TapSource::request(&engine.meter).ok());
            let polled = p
                .as_mut()
                .map(|p| p.poll(Instant::now(), &mut rolling, &mut done));
            let has = matches!(polled, Some(TapPoll::Waiting | TapPoll::Running));
            page = p.filter(|_| has);
            polled == Some(TapPoll::Taken)
        });
        until("the check has it back", || engine.mapped() >= 3);
        engine.until.store(i64::MAX, Ordering::Relaxed);
        let take = check.join().unwrap().unwrap();
        assert!(take.frames() >= 3 * 48_000);
        is_one_piece(&take);
    }

    #[test]
    fn it_ends_without_sound_and_when_told() {
        let dir = scratch("none");
        let meter = dir.join("meter-1");
        let limit = Duration::from_millis(100);
        let none = record(&meter, 0, limit, &AtomicBool::new(false));
        assert_eq!(
            none.unwrap_err(),
            "the raw recording came out empty — is the microphone capturing?"
        );
        let told = record(&meter, 5, LONG, &AtomicBool::new(true));
        assert_eq!(told.unwrap_err(), CANCELLED_MSG);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An output that keeps what it plays, ten times as fast as time.
    struct Heard {
        frames: Arc<Mutex<Vec<f32>>>,
        over: Arc<AtomicBool>,
    }

    impl Output for Heard {
        fn heard(&self) -> u64 {
            self.frames.lock().unwrap().len() as u64
        }

        fn finished(&self) -> bool {
            self.over.load(Ordering::Acquire)
        }
    }

    fn heard(mut fill: Fill, frames: &Arc<Mutex<Vec<f32>>>) -> Box<dyn Output> {
        let over = Arc::new(AtomicBool::new(false));
        let output = Heard {
            frames: Arc::clone(frames),
            over: Arc::clone(&over),
        };
        let frames = Arc::clone(frames);
        std::thread::spawn(move || loop {
            let mut x = [0.0; 480];
            let n = fill.fill(&mut x);
            frames.lock().unwrap().extend_from_slice(&x[..n]);
            if n < x.len() {
                over.store(true, Ordering::Release);
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        });
        Box::new(output)
    }

    #[test]
    fn it_plays_the_side_it_is_told_to_the_end() {
        let ramp: Vec<f32> = (0..24_000).map(|i| (i + 1) as f32 / 48_000.0).collect();
        let clean = ramp.iter().map(|x| -x).collect();
        let take = Arc::new(FrozenTake::from_audio(ramp, clean));
        for (side, sign) in [(Listen::Original, 1.0), (Listen::HushMic, -1.0)] {
            let frames = Arc::default();
            let f = Arc::clone(&frames);
            let go = AtomicBool::new(false);
            play(&take, side, LONG, &go, move |_, fill| Ok(heard(fill, &f))).unwrap();
            let frames = frames.lock().unwrap();
            assert!(frames.len() >= 24_000);
            assert!(frames.iter().all(|x| x * sign >= 0.0), "only this side");
            // (faded for 5 ms where the feeder falls behind so fast a clock)
            assert!(frames.iter().any(|x| x * sign >= 0.49), "to the end");
        }
    }

    #[test]
    fn a_replay_that_cannot_be_says_why_and_never_stands_still() {
        let take = Arc::new(FrozenTake::from_audio(vec![0.1; 4_800], vec![0.1; 4_800]));
        let go = AtomicBool::new(false);
        let side = Listen::Original;
        let fails = |why| play(&take, side, LONG, &go, |_, _| Err(why)).unwrap_err();
        assert_eq!(
            fails(Failure::Output("no output".into())),
            "playback failed (no output) — is an output device available?"
        );
        assert_eq!(
            fails(Failure::Other("somebody else has it".into())),
            "playback failed (somebody else has it)"
        );
        // one that never asks for a frame
        let deaf = |_, _| {
            Ok(Box::new(Heard {
                frames: Arc::default(),
                over: Arc::default(),
            }) as Box<dyn Output>)
        };
        let stuck = play(&take, side, Duration::from_millis(100), &go, deaf);
        assert_eq!(
            stuck.unwrap_err(),
            "playback never finished — is an output device available?"
        );
        let told = play(&take, side, LONG, &AtomicBool::new(true), deaf);
        assert_eq!(told.unwrap_err(), CANCELLED_MSG);
    }
}
