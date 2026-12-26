// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Replay of a frozen take with same-word switching, on PipeWire.
//!
//! The seamless player feeds one `pw-cat` playback stream itself, 10 ms at
//! a time from the [`Mixer`], keeping only about 40 ms queued in the pipe,
//! and the playhead is what is heard on the audio's own clock
//! ([`super::clock`]: how far pw-cat has read, less the measured output
//! latency, smooth between readings). Where `pw-cat` cannot play from a
//! pipe, the restart player plays a WAV of the rest of the chosen side and
//! starts over at the same position on every switch (a short gap), also
//! for a take re-rendered at another strength.

use super::clock::PlayClock;
pub use super::clock::PlayClock as Clock;
pub use super::mixer::PlayerState;
use super::mixer::{in_lap, Mixer, SEEK_FADE};
use super::proc;
use super::take::FrozenTake;
use super::types::{Listen, PlaybackKind, SAMPLE_RATE};
use std::io::Write;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const BLOCK: usize = 480;
/// Samples kept queued in the pipe ahead of pw-cat.
const LEAD: usize = 1920;
/// Pipe capacity: the lead plus one block always fits, so writes never
/// block.
const PIPE_BYTES: libc::c_int = 16_384;
/// No progress for this long while playing: no output device.
const STALL: Duration = Duration::from_secs(3);
/// Stop: the queued audio and a 5 ms fade play out within this.
const STOP_GRACE: Duration = Duration::from_millis(150);
/// The restart player's file in the runtime dir.
const PLAY_FILE: &str = "miccheck-play.wav";

/// Delete the files the window's players may have left in the runtime
/// dir: Mic check's restart player's WAV of a replay (the user's voice)
/// and the Files page's restart WAVs (a stretch of a recording). The
/// window removes them itself; the daemon calls this at start and exit,
/// and when the window ends, for a window that crashed.
pub fn remove_files() {
    if let Some(d) = proc::work_dir() {
        let _ = std::fs::remove_file(d.join(PLAY_FILE));
        crate::files::player::remove_files(&d);
    }
}

#[derive(Default)]
struct FeedCtl {
    side: Option<Listen>,
    take: Option<Arc<FrozenTake>>,
    seek: Option<usize>,
    stop: bool,
    /// Frames heard, every lap counted ([`Mixer::unrolled`]).
    heard: u64,
    state: Option<PlayerState>,
}

struct Seamless {
    ctl: Arc<Mutex<FeedCtl>>,
    clock: Arc<PlayClock>,
    thread: Option<JoinHandle<()>>,
    side: Listen,
}

impl Seamless {
    fn start(take: Arc<FrozenTake>, side: Listen, pos: usize, once: bool) -> Seamless {
        let ctl = Arc::new(Mutex::new(FeedCtl {
            heard: pos as u64,
            ..FeedCtl::default()
        }));
        let clock = Arc::new(PlayClock::new(1, pos as u64));
        let feeder_ctl = Arc::clone(&ctl);
        let feeder_clock = Arc::clone(&clock);
        let thread = std::thread::Builder::new()
            .name("miccheck-play".into())
            .spawn(move || {
                let mixer = Mixer::new(take, side, pos).once(once);
                let state = feed(mixer, &feeder_ctl, &feeder_clock);
                feeder_ctl.lock().unwrap().state = Some(state);
            })
            .ok();
        if thread.is_none() {
            ctl.lock().unwrap().state = Some(PlayerState::Failed { early: true });
        }
        Seamless {
            ctl,
            clock,
            thread,
            side,
        }
    }

    fn stop(&mut self) {
        self.ctl.lock().unwrap().stop = true;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Seamless {
    fn drop(&mut self) {
        self.stop();
    }
}

fn queued_bytes(fd: i32) -> usize {
    let mut n: libc::c_int = 0;
    // SAFETY: FIONREAD writes one int; on Linux it reports the bytes in
    // the pipe from either end.
    if unsafe { libc::ioctl(fd, libc::FIONREAD, &mut n) } == 0 {
        n.max(0) as usize
    } else {
        0
    }
}

/// The feeder thread: see the module docs. Owns and reaps the child.
fn feed(mut mixer: Mixer, ctl: &Mutex<FeedCtl>, clock: &Arc<PlayClock>) -> PlayerState {
    let mut child = match proc::spawn_feed() {
        Ok(c) => c,
        Err(_) => return PlayerState::Failed { early: true },
    };
    // The output latency, measured while this stream plays.
    let _latency = super::outlat::Watch::start(child.id(), Arc::clone(clock));
    let Some(mut stdin) = child.stdin.take() else {
        proc::stop_child(&mut child);
        return PlayerState::Failed { early: true };
    };
    let fd = stdin.as_raw_fd();
    // SAFETY: plain fcntl on our pipe end; failure keeps the default size,
    // which is larger and only loosens the lead.
    unsafe { libc::fcntl(fd, libc::F_SETPIPE_SZ, PIPE_BYTES) };
    let started = Instant::now();
    let mut block = [0f32; BLOCK];
    let mut bytes = Vec::with_capacity(BLOCK * 4);
    let mut written_any = false;
    // samples written into the pipe, so far
    let mut written = 0;
    let mut last_heard = (mixer.unrolled(), Instant::now());
    // Never read back before the last seek's target: audio from before it
    // can still be queued in the pipe. (Frames as unrolled: every lap
    // counted, so the clock never steps back at a lap.)
    let mut floor = mixer.unrolled();
    let mut fed_all = false;
    // Stop: the rest fades out and plays, then pw-cat goes.
    let mut stopping: Option<Instant> = None;
    loop {
        {
            let mut c = ctl.lock().unwrap();
            if c.stop && stopping.is_none() {
                if !written_any {
                    drop(c);
                    proc::stop_child(&mut child);
                    return PlayerState::Ended;
                }
                mixer.finish();
                fed_all = false;
                stopping = Some(Instant::now());
            }
            if stopping.is_none() {
                if let Some(side) = c.side.take() {
                    mixer.set_side(side);
                }
                if let Some(take) = c.take.take() {
                    mixer.set_take(take);
                }
                if let Some(to) = c.seek.take() {
                    mixer.seek(to);
                    floor = mixer.unrolled_at(to);
                    // the playhead starts over there (the reading lags
                    // the jump while the pipe drains)
                    clock.reset(floor);
                    fed_all = false;
                }
            }
        }
        if stopping.is_some_and(|t| t.elapsed() > STOP_GRACE) {
            proc::stop_child(&mut child);
            return PlayerState::Ended;
        }
        if let Ok(Some(_)) = child.try_wait() {
            // Early: nothing went out (it never read the pipe; on a loaded
            // machine it can take a while to end), or it ended at once.
            let read_none = queued_bytes(fd) / 4 >= written;
            let early = !written_any || read_none || started.elapsed() < Duration::from_millis(500);
            return if fed_all {
                PlayerState::Ended
            } else {
                PlayerState::Failed { early }
            };
        }
        let mut queued = queued_bytes(fd) / 4;
        while !fed_all && queued < LEAD {
            let n = mixer.render(&mut block);
            if n == 0 {
                fed_all = true;
                break;
            }
            bytes.clear();
            for s in &block[..n] {
                bytes.extend_from_slice(&s.to_le_bytes());
            }
            if stdin.write_all(&bytes).is_err() {
                proc::stop_child(&mut child);
                return PlayerState::Failed {
                    early: !written_any,
                };
            }
            written_any = true;
            written += n;
            queued += n;
        }
        let now = Instant::now();
        let read = mixer.unrolled().saturating_sub(queued as u64).max(floor);
        clock.observe(read, now);
        let heard = clock.heard(now);
        ctl.lock().unwrap().heard = heard;
        if heard != last_heard.0 {
            last_heard = (heard, Instant::now());
        } else if last_heard.1.elapsed() > STALL && !fed_all {
            proc::stop_child(&mut child);
            return PlayerState::Failed { early: false };
        }
        if fed_all && queued == 0 {
            // Everything is with pw-cat: close the pipe and let it drain.
            drop(stdin);
            let deadline = match stopping {
                Some(t) => t + STOP_GRACE,
                None => Instant::now() + Duration::from_secs(1),
            };
            loop {
                let stop_now = stopping.is_none() && ctl.lock().unwrap().stop;
                if stop_now || Instant::now() > deadline {
                    proc::stop_child(&mut child);
                    break;
                }
                if let Ok(Some(_)) = child.try_wait() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            ctl.lock().unwrap().heard = mixer.unrolled();
            return PlayerState::Ended;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The restart fallback: a WAV of the rest of one side per start.
struct Restart {
    take: Arc<FrozenTake>,
    side: Listen,
    from: usize,
    started: Instant,
    child: Option<Child>,
    file: PathBuf,
    failed: bool,
    /// The take plays once: its end ends the replay.
    once: bool,
}

impl Restart {
    fn start(take: Arc<FrozenTake>, side: Listen, pos: usize, dir: &Path, once: bool) -> Restart {
        let mut r = Restart {
            take,
            side,
            from: pos,
            started: Instant::now(),
            child: None,
            file: dir.join(PLAY_FILE),
            failed: false,
            once,
        };
        r.play_from(pos);
        r
    }

    fn play_from(&mut self, pos: usize) {
        if let Some(mut c) = self.child.take() {
            proc::stop_child(&mut c);
        }
        let pos = pos.min(self.take.frames());
        let mut src = match self.side {
            Listen::HushMic => self.take.clean[pos..].to_vec(),
            Listen::Original => self.take.raw[pos..].to_vec(),
        };
        // 5 ms in and out, as the seamless player.
        let n = src.len();
        let fade = SEEK_FADE.min(n / 2);
        for k in 0..fade {
            let g = (k + 1) as f32 / SEEK_FADE as f32;
            src[k] *= g;
            src[n - 1 - k] *= g;
        }
        self.from = pos;
        self.started = Instant::now();
        match proc::write_wav(&self.file, &src).and_then(|()| proc::spawn_play(&self.file)) {
            Ok(c) => self.child = Some(c),
            Err(_) => self.failed = true,
        }
    }

    fn position(&self) -> usize {
        let played = (self.started.elapsed().as_secs_f32() * SAMPLE_RATE as f32) as usize;
        (self.from + played).min(self.take.frames())
    }

    fn poll(&mut self) -> PlayerState {
        if self.failed {
            return PlayerState::Failed { early: false };
        }
        match self.child.as_mut().map(Child::try_wait) {
            Some(Ok(None)) => PlayerState::Playing,
            Some(Ok(Some(status))) if !status.success() => PlayerState::Failed { early: false },
            Some(Ok(Some(_))) if self.once => PlayerState::Ended,
            // the take played to its end: it loops, from the start
            Some(Ok(Some(_))) => {
                self.play_from(0);
                if self.failed {
                    PlayerState::Failed { early: false }
                } else {
                    PlayerState::Playing
                }
            }
            _ => PlayerState::Ended,
        }
    }
}

impl Drop for Restart {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            proc::stop_child(&mut c);
        }
        let _ = std::fs::remove_file(&self.file);
    }
}

enum Inner {
    Seamless(Seamless),
    Restart(Restart),
}

/// A replay in progress. Dropping it stops the sound.
pub struct Player {
    inner: Inner,
    frames: usize,
    /// Switching restarts the side from the start (unaligned take).
    sequential: bool,
}

impl Player {
    /// Start `take` at `at` (0..=1) on `side`, the way `kind` says
    /// (`Sequential` plays seamlessly but switches by starting over). It
    /// loops until stopped, or with `once` ends at the take's end.
    pub fn start(
        take: Arc<FrozenTake>,
        side: Listen,
        at: f32,
        kind: PlaybackKind,
        once: bool,
    ) -> Option<Player> {
        let frames = take.frames();
        let pos = (at.clamp(0.0, 1.0) * frames as f32) as usize;
        // of the restart player's file
        let dir = proc::work_dir();
        let inner = match (kind, dir.as_deref()) {
            (PlaybackKind::Restart, Some(d)) => {
                Inner::Restart(Restart::start(take, side, pos, d, once))
            }
            (PlaybackKind::Restart, None) => return None,
            _ => Inner::Seamless(Seamless::start(take, side, pos, once)),
        };
        Some(Player {
            inner,
            frames,
            sequential: kind == PlaybackKind::Sequential,
        })
    }

    pub fn set_side(&mut self, side: Listen) {
        if self.sequential {
            match &mut self.inner {
                Inner::Seamless(s) => {
                    let mut c = s.ctl.lock().unwrap();
                    c.side = Some(side);
                    c.seek = Some(0);
                    s.side = side;
                }
                Inner::Restart(r) => {
                    r.side = side;
                    r.play_from(0);
                }
            }
            return;
        }
        match &mut self.inner {
            Inner::Seamless(s) => {
                s.ctl.lock().unwrap().side = Some(side);
                s.side = side;
            }
            Inner::Restart(r) if r.side != side => {
                let at = r.position();
                r.side = side;
                r.play_from(at);
            }
            Inner::Restart(_) => {}
        }
    }

    /// Play `take` (this one at another strength) from where it is.
    pub fn set_take(&mut self, take: Arc<FrozenTake>) {
        if take.frames() != self.frames {
            return;
        }
        match &mut self.inner {
            Inner::Seamless(s) => s.ctl.lock().unwrap().take = Some(take),
            Inner::Restart(r) => {
                let at = r.position();
                r.take = take;
                r.play_from(at);
            }
        }
    }

    pub fn seek(&mut self, at: f32) {
        let to = (at.clamp(0.0, 1.0) * self.frames as f32) as usize;
        match &mut self.inner {
            Inner::Seamless(s) => s.ctl.lock().unwrap().seek = Some(to),
            Inner::Restart(r) => r.play_from(to),
        }
    }

    /// The take's length (frames).
    pub fn frames(&self) -> usize {
        self.frames
    }

    /// The playhead's clock, for a reader that wants it every frame
    /// (None for the restart player, whose playhead is the wall clock).
    pub fn clock(&self) -> Option<Arc<Clock>> {
        match &self.inner {
            Inner::Seamless(s) => Some(Arc::clone(&s.clock)),
            Inner::Restart(_) => None,
        }
    }

    /// The playhead, 0..=1 of the take (in the lap it is in).
    pub fn position(&self) -> f32 {
        let heard = match &self.inner {
            Inner::Seamless(s) => {
                let c = s.ctl.lock().unwrap();
                match c.state {
                    // playing: what is heard right now
                    None => s.clock.heard(Instant::now()),
                    Some(_) => c.heard,
                }
            }
            Inner::Restart(r) => r.position() as u64,
        };
        in_lap(heard, self.frames)
    }

    pub fn poll(&mut self) -> PlayerState {
        match &mut self.inner {
            Inner::Seamless(s) => s.ctl.lock().unwrap().state.unwrap_or(PlayerState::Playing),
            Inner::Restart(r) => r.poll(),
        }
    }

    pub fn kind(&self) -> PlaybackKind {
        match (&self.inner, self.sequential) {
            (_, true) => PlaybackKind::Sequential,
            (Inner::Seamless(_), _) => PlaybackKind::Seamless,
            (Inner::Restart(_), _) => PlaybackKind::Restart,
        }
    }
}
