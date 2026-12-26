// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! A microphone's live level, before HushMic runs on it: first run's step 1
//! shows it under the microphone list ("the bar moves when this microphone
//! hears you").
//!
//! [`LevelProbe`] records the device itself on its own thread (no engine,
//! no shared memory) and keeps the RMS of the last 50 ms on the engine
//! meter's scale. It wakes the window only while there is something to
//! show, so a quiet room costs one frame every few seconds. As Mic check,
//! it stops recording when the window has not read a changed level for
//! [`super::LOOK_TIMEOUT`] (the window is not drawing), and starts again on
//! the next read. In a quiet room nothing changes, so the probe asks for
//! that one frame every [`QUIET_CHECK`] to learn whether the window still
//! draws: a hidden window never keeps the microphone.

use super::recorder::{self, Recorder, Stop};
use super::Repaint;
use crate::appstate::{AppState, Platform};
use crate::meter;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// One level per this many samples (50 ms at 48 kHz, the live views' rate).
const BLOCK: usize = 2_400;
/// A device that is missing, or whose stream ended, is tried again after
/// this.
const RETRY: Duration = Duration::from_secs(2);
/// Recordings that end before their first byte this many times in a row
/// mean this pw-cat cannot record to a pipe (one could be a hiccup).
const UNSUPPORTED_AFTER: u32 = 2;
/// The delay handed to the window's repaint (an immediate repaint from
/// another thread paints twice).
const WAKE: Duration = Duration::from_millis(5);
/// While the level stands still, the window is asked for a frame this
/// often, to see that it still reads.
pub const QUIET_CHECK: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProbeState {
    /// Finding the device, or waiting for its first samples.
    Starting,
    /// The RMS of the last 50 ms, 0..1 on [`meter::level`]'s scale.
    Live(f32),
    /// No such microphone right now (or none to follow as the default), or
    /// its stream ended; tried again every 2 s.
    Unavailable,
    /// This PipeWire cannot stream a recording to HushMic (pw-cat before
    /// mid-2022): first run shows its note instead of the bar.
    Unsupported,
    /// Windows' privacy settings keep the microphone from HushMic; tried
    /// again every 2 s, so the bar comes by itself once they allow it.
    Denied,
    /// Another program has the microphone for itself alone (Windows'
    /// exclusive mode); tried again every 2 s.
    Busy,
}

/// How a recording ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// It was stopped, or whoever took its sound asked to end.
    Stopped,
    /// It ended on its own.
    Died(Why),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// No such microphone, or it went away.
    Gone,
    /// The recorder exited before its first byte (a pw-cat that cannot
    /// record to a pipe).
    Unsupported,
    Denied,
    Busy,
}

/// See the module docs. Dropping it stops the recording.
pub struct LevelProbe {
    #[cfg(windows)]
    since: Instant,
    node: Option<String>,
    shared: Arc<Shared>,
    rec: Option<Recorder>,
}

struct Shared {
    state: Mutex<ProbeState>,
    /// CLOCK_MONOTONIC ms of the window's last read.
    read_ms: AtomicU64,
    /// Not recording for want of reads.
    paused: AtomicBool,
}

impl LevelProbe {
    /// Start listening to `node` (a source's node name), or with None to
    /// the microphone HushMic follows on "System default" (on Windows there
    /// is none then, see [`target`]). `repaint` is called when the state
    /// changes and with every level while the microphone hears something.
    pub fn start(node: Option<String>, repaint: Repaint) -> LevelProbe {
        let shared = Arc::new(Shared {
            state: Mutex::new(ProbeState::Starting),
            read_ms: AtomicU64::new(hushmic_shm::monotonic_ms()),
            paused: AtomicBool::new(false),
        });
        let (s, n) = (Arc::clone(&shared), node.clone());
        let rec = Recorder::spawn("hushmic-level", move |stop| {
            let listen = |target: &str, sink: Sink| recorder::listen(target, stop, sink);
            run(n.as_deref(), &s, &repaint, stop, recorder::resolve, listen)
        });
        if rec.is_none() {
            *shared.state.lock().unwrap() = ProbeState::Unavailable;
        }
        LevelProbe {
            #[cfg(windows)]
            since: Instant::now(),
            node,
            shared,
            rec,
        }
    }

    /// The current state. Call it from the frames that draw the meter: the
    /// reads are how the probe knows someone is looking.
    pub fn state(&self) -> ProbeState {
        // The window draws on while nobody is there: that is no look.
        #[cfg(windows)]
        if super::keepalive::away(self.since) {
            return *self.shared.state.lock().unwrap();
        }
        self.shared
            .read_ms
            .store(hushmic_shm::monotonic_ms(), Ordering::Release);
        if self.shared.paused.swap(false, Ordering::AcqRel) {
            if let Some(r) = &self.rec {
                r.wake();
            }
        }
        *self.shared.state.lock().unwrap()
    }

    /// The level while the microphone streams.
    pub fn level(&self) -> Option<f32> {
        match self.state() {
            ProbeState::Live(l) => Some(l),
            _ => None,
        }
    }

    /// The node this probe was started for (None = the default).
    pub fn node(&self) -> Option<&str> {
        self.node.as_deref()
    }
}

/// The microphone whose level a page shows ([`LevelProbe::start`]): the
/// chosen one. On "System default" PipeWire is asked as the recording starts
/// (None). On Windows it is the daemon's word: Windows' own default may be
/// HushMic's microphone, and only the daemon knows which one it follows then.
pub fn target(s: &AppState) -> Option<String> {
    let follows = match s.daemon.platform {
        Platform::Linux => None,
        Platform::Windows => s.mic.system_default.clone(),
    };
    s.mic.selected.clone().or(follows)
}

/// Takes a recording's sound; false ends it.
type Sink<'a> = &'a mut dyn FnMut(&[f32]) -> bool;

/// The probe thread: resolve, record, retry until stopped. `resolve` finds
/// the microphone for a node, `listen` records it (this system's
/// recorder; tests have their own).
fn run(
    node: Option<&str>,
    shared: &Shared,
    repaint: &Repaint,
    stop: &Stop,
    resolve: impl Fn(Option<&str>) -> Option<String>,
    mut listen: impl FnMut(&str, Sink) -> Ended,
) {
    let set = |s: ProbeState| {
        let mut g = shared.state.lock().unwrap();
        if *g != s {
            *g = s;
            drop(g);
            repaint(WAKE);
        }
    };
    let look_ms = super::LOOK_TIMEOUT.as_millis() as u64;
    let check_ms = QUIET_CHECK.as_millis() as u64;
    let mut early_deaths = 0;
    #[cfg(windows)]
    let (since, mut left) = (Instant::now(), false);
    while !stop.is_set() {
        if shared.paused.load(Ordering::Acquire) {
            // Until the window reads again (it unparks this thread).
            std::thread::park_timeout(Duration::from_secs(1));
            // Nobody was there: one frame when somebody is again.
            #[cfg(windows)]
            if left && !super::keepalive::away(since) {
                left = false;
                repaint(WAKE);
            }
            continue;
        }
        let Some(target) = resolve(node) else {
            set(ProbeState::Unavailable);
            pause(stop, RETRY);
            continue;
        };
        // A refusal stands until there is sound: every try would take its
        // note off the page for a moment.
        let refused = |s| matches!(s, ProbeState::Denied | ProbeState::Busy);
        if !refused(*shared.state.lock().unwrap()) {
            set(ProbeState::Starting);
        }
        let mut meter = BlockMeter::default();
        let mut shown = 0.0f32;
        let mut got = false;
        let mut unread_since: Option<u64> = None;
        let mut woke = hushmic_shm::monotonic_ms();
        let mut not_looking = false;
        let end = listen(&target, &mut |chunk| {
            got |= !chunk.is_empty();
            meter.push(chunk, |l| {
                let live = ProbeState::Live(l);
                let was = std::mem::replace(&mut *shared.state.lock().unwrap(), live);
                // Quiet stays quiet without level frames; the step down to
                // the floor is still shown.
                if l > 0.0 || shown > 0.0 || refused(was) {
                    repaint(WAKE);
                    woke = hushmic_shm::monotonic_ms();
                    unread_since.get_or_insert(woke);
                }
                shown = l;
            });
            let now = hushmic_shm::monotonic_ms();
            if unread_since.is_some_and(|t| shared.read_ms.load(Ordering::Acquire) >= t) {
                unread_since = None;
            }
            if unread_since.is_none() && now.saturating_sub(woke) >= check_ms {
                // Is anyone still looking? One frame tells.
                repaint(WAKE);
                woke = now;
                unread_since = Some(now);
            }
            not_looking = unread_since.is_some_and(|t| now.saturating_sub(t) > look_ms);
            !not_looking
        });
        if not_looking && !stop.is_set() {
            *shared.state.lock().unwrap() = ProbeState::Starting;
            shared.paused.store(true, Ordering::Release);
            #[cfg(windows)]
            {
                left = super::keepalive::away(since);
            }
            continue;
        }
        match end {
            Ended::Stopped => return,
            Ended::Died(why) => {
                early_deaths = if why == Why::Unsupported && !got {
                    early_deaths + 1
                } else {
                    0
                };
                if early_deaths >= UNSUPPORTED_AFTER {
                    set(ProbeState::Unsupported);
                    return;
                }
                set(match why {
                    Why::Gone | Why::Unsupported => ProbeState::Unavailable,
                    Why::Denied => ProbeState::Denied,
                    Why::Busy => ProbeState::Busy,
                });
                pause(stop, RETRY);
            }
        }
    }
}

/// Sleep up to `d`, waking early when stopped (the recorder's drop
/// unparks this thread).
fn pause(stop: &Stop, d: Duration) {
    let until = Instant::now() + d;
    while !stop.is_set() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        std::thread::park_timeout(left);
    }
}

/// Splits a stream into 50 ms blocks and reports each block's RMS level.
#[derive(Default)]
struct BlockMeter {
    sum: f64,
    n: usize,
}

impl BlockMeter {
    fn push(&mut self, samples: &[f32], mut done: impl FnMut(f32)) {
        for &s in samples {
            let s = if s.is_finite() { s as f64 } else { 0.0 };
            self.sum += s * s;
            self.n += 1;
            if self.n == BLOCK {
                done(meter::level((self.sum / BLOCK as f64).sqrt() as f32));
                self.sum = 0.0;
                self.n = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_report_rms_on_the_meter_scale() {
        let mut m = BlockMeter::default();
        let mut out = Vec::new();
        // A full-scale square wave has RMS 1.0; a -20 dBFS one 0.1.
        let loud: Vec<f32> = (0..BLOCK)
            .map(|i| if i % 2 == 0 { 1.0 } else { -1.0 })
            .collect();
        let soft: Vec<f32> = loud.iter().map(|s| s * 0.1).collect();
        // Split across chunk boundaries as a pipe delivers it.
        m.push(&loud[..1000], |l| out.push(l));
        assert!(out.is_empty(), "no level before a whole block");
        m.push(&loud[1000..], |l| out.push(l));
        m.push(&soft, |l| out.push(l));
        m.push(&vec![0.0; BLOCK], |l| out.push(l));
        assert_eq!(out.len(), 3);
        assert!((out[0] - 1.0).abs() < 1e-6);
        assert!((out[1] - meter::level(0.1)).abs() < 1e-6);
        assert!(
            (out[1] - 40.0 / 60.0).abs() < 1e-4,
            "-20 dBFS on a 60 dB scale"
        );
        assert_eq!(out[2], 0.0);
    }

    #[test]
    fn broken_samples_do_not_poison_the_level() {
        let mut m = BlockMeter::default();
        let mut out = Vec::new();
        let mut block = vec![0.5f32; BLOCK];
        block[7] = f32::NAN;
        block[8] = f32::INFINITY;
        m.push(&block, |l| out.push(l));
        assert_eq!(out.len(), 1);
        assert!(out[0].is_finite() && out[0] > 0.8);
    }

    /// What the probe showed, whenever it asked for a frame.
    type Seen = Arc<Mutex<Vec<ProbeState>>>;

    /// The probe on its thread, over a microphone the test plays. The page
    /// looks as long as the test does.
    fn probe(
        resolve: impl Fn(Option<&str>) -> Option<String> + Send + 'static,
        listen: impl FnMut(&str, Sink) -> Ended + Send + 'static,
    ) -> (LevelProbe, Seen, Arc<Stop>, std::thread::JoinHandle<()>) {
        let shared = Arc::new(Shared {
            state: Mutex::new(ProbeState::Starting),
            read_ms: AtomicU64::new(hushmic_shm::monotonic_ms()),
            paused: AtomicBool::new(false),
        });
        let (seen, stop) = (Seen::default(), Arc::new(Stop::default()));
        let (now, all) = (Arc::clone(&shared), Arc::clone(&seen));
        let repaint: Repaint = Arc::new(move |_| {
            let state = *now.state.lock().unwrap();
            all.lock().unwrap().push(state);
        });
        let (s, st) = (Arc::clone(&shared), Arc::clone(&stop));
        let thread =
            std::thread::spawn(move || run(Some("mic"), &s, &repaint, &st, resolve, listen));
        let probe = LevelProbe {
            #[cfg(windows)]
            since: Instant::now(),
            node: Some("mic".into()),
            shared,
            rec: None,
        };
        (probe, seen, stop, thread)
    }

    fn until(what: &str, mut f: impl FnMut() -> bool) {
        let limit = Instant::now() + Duration::from_secs(30);
        while !f() {
            assert!(Instant::now() < limit, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_level_is_the_one_of_the_microphone_hushmic_follows() {
        let mut s = AppState::default();
        s.mic.system_default = Some("default".into());
        s.daemon.platform = Platform::Linux;
        assert_eq!(target(&s), None, "found as it starts");
        s.daemon.platform = Platform::Windows;
        assert_eq!(target(&s).as_deref(), Some("default"));
        s.mic.selected = Some("chosen".into());
        assert_eq!(target(&s).as_deref(), Some("chosen"));
        s.daemon.platform = Platform::Linux;
        assert_eq!(target(&s).as_deref(), Some("chosen"));
    }

    #[test]
    fn what_stands_in_the_way_is_said_until_there_is_sound() {
        let (tx, tries) = std::sync::mpsc::channel();
        let there = AtomicBool::new(false);
        // plugged in only at the second try, then kept from us twice
        let resolve = move |n: Option<&str>| {
            assert_eq!(n, Some("mic"));
            there.swap(true, Ordering::Relaxed).then(|| "id".into())
        };
        let mut n = 0;
        let listen = move |id: &str, sink: Sink| {
            assert_eq!(id, "id");
            n += 1;
            tx.send(n).unwrap();
            match n {
                1 => Ended::Died(Why::Denied),
                2 => Ended::Died(Why::Busy),
                // a quiet room: no frame but the one that ends the note
                _ => {
                    while sink(&[0.0; BLOCK]) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Ended::Stopped
                }
            }
        };
        let (probe, seen, stop, thread) = probe(resolve, listen);
        until("the level comes", || probe.level().is_some());
        until("it is shown", || seen.lock().unwrap().len() >= 5);
        assert_eq!(
            seen.lock().unwrap()[..5],
            [
                ProbeState::Unavailable,
                ProbeState::Starting,
                ProbeState::Denied,
                ProbeState::Busy,
                ProbeState::Live(0.0),
            ]
        );
        assert_eq!(tries.try_iter().collect::<Vec<_>>(), [1, 2, 3]);
        stop.set();
        drop(probe);
        thread.thread().unpark();
        thread.join().unwrap();
    }

    #[test]
    fn a_microphone_that_says_nothing_is_let_go_when_nobody_looks() {
        // no sound at all, as from a driver that stopped
        let tries = Arc::new(AtomicU64::new(0));
        let t = Arc::clone(&tries);
        let listen = move |_: &str, sink: Sink| {
            t.fetch_add(1, Ordering::Relaxed);
            while sink(&[]) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ended::Stopped
        };
        let (probe, seen, stop, thread) = probe(|_| Some("id".into()), listen);
        until("it lets go", || probe.shared.paused.load(Ordering::Acquire));
        assert_eq!(*seen.lock().unwrap(), [ProbeState::Starting], "it asked");
        assert_eq!(tries.load(Ordering::Relaxed), 1);
        assert_eq!(probe.state(), ProbeState::Starting);
        thread.thread().unpark();
        until("the next look starts it again", || {
            tries.load(Ordering::Relaxed) == 2
        });
        stop.set();
        thread.thread().unpark();
        thread.join().unwrap();
    }

    #[test]
    fn a_recorder_that_never_gives_sound_is_given_up() {
        let died = |_: &str, _: Sink| Ended::Died(Why::Unsupported);
        let (probe, _, _, thread) = probe(|_| Some("id".into()), died);
        until("it gives up", || probe.state() == ProbeState::Unsupported);
        thread.join().unwrap();
    }

    #[test]
    fn pause_returns_early_when_stopped() {
        let stop = Arc::new(Stop::default());
        let s = Arc::clone(&stop);
        let t = std::thread::spawn(move || {
            let t0 = Instant::now();
            pause(&s, Duration::from_secs(30));
            t0.elapsed()
        });
        std::thread::sleep(Duration::from_millis(50));
        stop.set();
        t.thread().unpark();
        assert!(t.join().unwrap() < Duration::from_secs(5));
    }
}
