// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Sound to the user's ears: what mic check and the Files page play.

use super::com::Com;
use super::ears::{self, Ears};
use super::wasapi::Render;
use super::worker::{Sign, Woken, Worker, LATE};
use super::Error;
use crate::tape::Tape;
use hushmic_engine::ProAudio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// Until the output plays. A wireless headset may have to wake up first.
const OPEN: Duration = Duration::from_secs(5);
/// So long without a sign from the output, and it is asked whether it is
/// still there; so long, and it counts as broken.
const LOOK: Duration = Duration::from_millis(100);
const DEAD: Duration = Duration::from_secs(2);
/// When the output went away: until another one must play, and the pause
/// between tries. Windows needs a moment to choose the next.
const GONE: Duration = Duration::from_secs(3);
const AGAIN: Duration = Duration::from_millis(50);
/// So long at the start: one that was just plugged in ends its first streams
/// while Windows still sets it up.
const FIRST: Duration = Duration::from_millis(500);
/// Windows knows whose a new one is within some hundredths of a second. If
/// it does not say so for that long, the output is taken as it is.
const KNOWN: Duration = Duration::from_millis(300);
/// Silence behind the last frame: what the output's clock has counted may
/// still be on its way to the speakers.
const TAIL: Duration = Duration::from_millis(100);

const SILENT: Error = Error {
    call: "the sound output",
    code: LATE,
};

/// Plays on the output the user hears Windows on, and moves along when that
/// is another one. Never into HushMic's own end of the cable. Letting it go
/// ends the sound at once, and waits for nothing.
pub struct Player {
    worker: Worker,
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    heard: AtomicU64,
    finished: AtomicBool,
    lost: OnceLock<Error>,
}

impl Player {
    /// 48 kHz, `channels` of them. `fill` runs on the sound thread and writes
    /// the next frames (interleaved); it returns how many it wrote. Fewer
    /// than asked for: the rest is silence, and nothing comes after it.
    ///
    /// Comes back when the output plays. `fill` was asked by then for the
    /// 30 ms that are kept ready.
    pub fn start(
        channels: u16,
        fill: impl FnMut(&mut [f32]) -> usize + Send + 'static,
    ) -> Result<Player, Error> {
        let shared: Arc<Shared> = Arc::default();
        let theirs = Arc::clone(&shared);
        let (tell, told) = sync_channel(1);
        let worker = Worker::start("hushmic-player", move |sign| {
            Playing {
                sign,
                channels,
                tape: Tape::new(channels, fill),
                shared: &theirs,
                tell: Some(tell),
                silent: Some(Instant::now()),
            }
            .run();
            theirs.finished.store(true, Release);
        })?;
        match told.recv_timeout(OPEN) {
            Ok(Ok(())) => Ok(Player { worker, shared }),
            Ok(Err(e)) => Err(e),
            Err(_) => {
                worker.give_up();
                Err(SILENT)
            }
        }
    }

    /// How many frames were heard so far, by the output's own clock.
    pub fn heard(&self) -> u64 {
        self.shared.heard.load(Acquire)
    }

    /// Everything was played, or the output is gone.
    pub fn finished(&self) -> bool {
        self.shared.finished.load(Acquire) || self.worker.is_over()
    }

    /// Why it is gone.
    pub fn lost(&self) -> Option<&Error> {
        self.shared.lost.get()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.worker.stop();
    }
}

struct Playing<'a, F> {
    sign: &'a Sign,
    channels: u16,
    tape: Tape<F>,
    shared: &'a Shared,
    /// Hears how it began.
    tell: Option<SyncSender<Result<(), Error>>>,
    /// Since when no output plays.
    silent: Option<Instant>,
}

/// Why it ends on one output.
enum End {
    /// Told to, or everything was heard.
    Over,
    /// The user hears another one now.
    Moved,
}

impl<F: FnMut(&mut [f32]) -> usize> Playing<'_, F> {
    fn run(mut self) {
        let _com = Com::enter();
        let _pro = ProAudio::enter();
        loop {
            match self.on_one() {
                Ok(End::Over) => return,
                Ok(End::Moved) => {}
                Err(e) => {
                    let silent = self.silent.get_or_insert_with(Instant::now).elapsed();
                    if silent > if self.tell.is_some() { FIRST } else { GONE } {
                        match self.tell.take() {
                            Some(tell) => drop(tell.send(Err(e))),
                            None => drop(self.shared.lost.set(e)),
                        }
                        return;
                    }
                    if self.sign.rest(AGAIN) {
                        return;
                    }
                }
            }
            self.tape.again();
        }
    }

    fn on_one(&mut self) -> Result<End, Error> {
        // First ask to be told, then look: so nothing falls in between.
        let ears = Ears::watch()?;
        let mut ear = ears.now()?;
        let mut looked = Instant::now();
        if ear.unknown && self.silent.is_none_or(|s| s.elapsed() < KNOWN) {
            return Err(ears::NONE);
        }
        let mut stream = Render::to_ears(&ear.device, self.channels)?;
        let clock = stream.clock()?;
        self.fill(&mut stream)?;
        if self.sign.is_stop() {
            return Ok(End::Over);
        }
        stream.start()?;
        let (mut last, mut over) = (Instant::now(), None);
        loop {
            self.sign.beat();
            match self.sign.wait_for(stream.wants(), LOOK) {
                Woken::Stop => return Ok(End::Over),
                Woken::Event => {
                    self.fill(&mut stream)?;
                    last = Instant::now();
                    self.silent = None;
                    if let Some(tell) = self.tell.take() {
                        let _ = tell.send(Ok(()));
                    }
                }
                Woken::Late => {
                    // Fails when the device has gone.
                    stream.waiting()?;
                    if last.elapsed() > DEAD {
                        return Err(SILENT);
                    }
                }
            }
            let heard = self.tape.played(clock.heard()?);
            self.shared.heard.store(heard, Release);
            if self.tape.is_over() && over.get_or_insert_with(Instant::now).elapsed() >= TAIL {
                return Ok(End::Over);
            }
            if ears.moved() || (ear.for_now && looked.elapsed() > LOOK) {
                looked = Instant::now();
                if ear.follow(ears.now())? {
                    return Ok(End::Moved);
                }
            }
        }
    }

    fn fill(&mut self, stream: &mut Render) -> Result<(), Error> {
        let tape = &mut self.tape;
        stream.fill(&mut |out| tape.give(out))
    }
}
