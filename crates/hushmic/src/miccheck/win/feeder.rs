// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What carries a player's sound to the speakers on Windows, for Mic
//! check's replay and the Files page.
//!
//! A thread of its own renders the source 10 ms at a time and keeps about
//! 40 ms ready ([`Feeder`]). Windows' sound thread only takes them
//! ([`Fill`]): it must not wait for a disk, a lock or memory. With the
//! 30 ms the output keeps in its buffer, a hold or a new strength is in what
//! Windows mixes 80 to 100 ms after the click (measured); the output's own
//! delay comes on top.
//!
//! The playhead ([`Playhead`]) is the output's own count of the frames
//! heard. The sound handed over is one stream without jumps, whatever the
//! source does; where a piece of it comes from is noted as it is rendered,
//! so a seek or a wait is shown exactly when it is heard. A seek shows its
//! target at once and stands there until the jump is heard.

use super::super::mixer::{PlayerState, SEEK_FADE};
use super::queue::{queue, Put, Take};
use std::collections::VecDeque;
use std::fmt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::Thread;
use std::time::{Duration, Instant};

/// 48 kHz.
const RATE: f64 = 48_000.0;
/// Frames rendered at a time: 10 ms.
const BLOCK: usize = 480;
/// Frames kept ready while it plays.
const LEAD: usize = 1_920;
/// Frames ready before the output opens. It takes its whole buffer at once
/// and starts, while the feeder still waits for the open to return.
const FIRST: usize = 4_800;
/// Looks again after this without a call from the sound thread, which
/// wakes the feeder with every buffer it takes.
const TICK: Duration = Duration::from_millis(10);
/// An output whose count stands still for so many looks, 5 to 8 s, does not
/// play. Looks and not time: a computer that slept meanwhile has only just
/// begun to open its devices again.
const STALL: u32 = 500;
/// Stop: what the output holds and a 5 ms fade play out within this.
const STOP_GRACE: Duration = Duration::from_millis(500);
/// How far the playhead runs on after the output's last word (30 ms: the
/// feeder asks at least that often).
const AHEAD: u64 = 1_440;
/// How far each of the output's words pulls the playhead's line: one that
/// counts in steps of its buffer still moves it smoothly (a time constant
/// of about 0.1 s).
const GAIN: f64 = 0.1;
/// An output this far off the line starts it over (50 ms: a gap, another
/// device).
const REANCHOR: f64 = 2_400.0;

/// What a feeder plays: 48 kHz, interleaved.
pub trait Source: Send + 'static {
    /// How messages name it: "file playback".
    const NAME: &'static str;

    fn channels(&self) -> usize;
    /// Where the next frame comes from. A replay counts on over its laps.
    fn position(&self) -> u64;
    /// Jump to `to` after a short fade out. Returns where that is, as
    /// [`Self::position`] counts.
    fn seek(&mut self, to: u64) -> u64;
    /// That jump is still to come.
    fn seeking(&self) -> bool;
    /// The next frames, at most `max`. A jump comes before the first of
    /// them, never in between.
    fn next(&mut self, max: usize) -> Result<Next, String>;
}

pub enum Next {
    Sound(Vec<f32>),
    /// Nothing for now.
    Wait,
    /// Nothing any more.
    End,
}

/// An output that plays what its [`Fill`] gives; dropping it ends it.
pub trait Output {
    /// Frames heard so far.
    fn heard(&self) -> u64;
    /// Everything was heard, or the output is gone.
    fn finished(&self) -> bool;
    /// What took it away, if it knows that.
    fn lost(&self) -> Option<Failure> {
        None
    }
}

/// Opens the output for so many channels, on the feeder's thread.
pub trait Open: FnOnce(u16, Fill) -> Result<Box<dyn Output>, Failure> + Send + 'static {}

impl<F> Open for F where F: FnOnce(u16, Fill) -> Result<Box<dyn Output>, Failure> + Send + 'static {}

/// Why a player failed, in words for people.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The output does not play: there is none, it went away, it stands
    /// still.
    Output(String),
    /// Whatever else it was.
    Other(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (Failure::Output(why) | Failure::Other(why)) = self;
        f.write_str(why)
    }
}

/// What the feeder and the sound thread tell each other besides the sound.
#[derive(Default)]
struct Flow {
    /// Nothing is put into the queue any more.
    closed: AtomicBool,
    /// Fade out and end.
    stop: AtomicBool,
    /// Frames given that are none of the source's: the queue had run dry.
    dry: AtomicU64,
}

/// The sound thread's end of a feeder.
pub struct Fill {
    channels: usize,
    ready: Take,
    flow: Arc<Flow>,
    feeder: Thread,
    begun: bool,
    /// The last frame there was, as rendered: where none follows it, it
    /// fades out in their place.
    last: Vec<f32>,
    /// The gain, 0 to [`SEEK_FADE`]: down to a gap or a stop, and up again.
    gain: usize,
    over: bool,
}

impl Fill {
    /// Writes the next frames into `out` and returns how many: all of it,
    /// with silence where the feeder fell behind, and fewer only at the
    /// very end.
    pub fn fill(&mut self, out: &mut [f32]) -> usize {
        let (ch, asked) = (self.channels, out.len() / self.channels);
        let stop = self.flow.stop.load(Ordering::Acquire);
        self.over |= stop && !self.begun;
        if self.over {
            out.fill(0.0);
            return 0;
        }
        self.begun = true;
        // Before the queue: once it is closed, all of it is in there.
        let closed = self.flow.closed.load(Ordering::Acquire);
        let got = self.ready.take(&mut out[..asked * ch]) / ch;
        let mut given = 0;
        for frame in out[..asked * ch].chunks_exact_mut(ch) {
            let there = given < got;
            // The source's own end is heard as it is. Every other one, and
            // a gap, comes on the way down.
            let as_it_is = !stop && self.gain == SEEK_FADE;
            if (stop || closed && !there) && (self.gain == 0 || as_it_is) {
                self.over = true;
                break;
            }
            if there {
                self.last.copy_from_slice(frame);
            } else {
                frame.copy_from_slice(&self.last);
            }
            self.gain = if stop || !there {
                self.gain.saturating_sub(1)
            } else {
                SEEK_FADE.min(self.gain + 1)
            };
            let g = self.gain as f32 / SEEK_FADE as f32;
            frame.iter_mut().for_each(|v| *v *= g);
            given += 1;
        }
        out[given * ch..].fill(0.0);
        // (a stop may leave some of what it took)
        let gap = given.saturating_sub(got) as u64;
        self.flow.dry.fetch_add(gap, Ordering::Release);
        self.feeder.unpark();
        given
    }
}

/// See the module docs. Shared by the feeder and the page, which reads it
/// for every frame it paints.
pub struct Playhead(Mutex<Line>);

struct Line {
    /// Where the stream's frames come from; the first one is about what is
    /// heard now.
    marks: VecDeque<Mark>,
    /// Frames put into the stream so far.
    put: u64,
    /// The frame of the stream heard at a time.
    at: Option<(f64, Instant)>,
    /// The output's last word on that.
    told: u64,
    /// The one last shown: it never steps back.
    shown: u64,
    seek: Option<Seek>,
    seeks: u64,
}

struct Mark {
    /// From this frame of the stream on,
    first: u64,
    /// it is the source's frames from here on,
    from: u64,
    /// or silence, while the source waits there.
    sound: bool,
}

struct Seek {
    number: u64,
    to: u64,
    /// The stream's frame that comes from there.
    lands: Option<u64>,
}

impl Line {
    fn advance(&mut self, now: Instant) {
        if let Some((at, since)) = self.at {
            let at = at + now.saturating_duration_since(since).as_secs_f64() * RATE;
            let at = (at.max(0.0) as u64).min(self.told + AHEAD).min(self.put);
            self.shown = self.shown.max(at);
        }
        while self.marks.get(1).is_some_and(|m| m.first <= self.shown) {
            self.marks.pop_front();
        }
    }
}

impl Playhead {
    fn new(from: u64) -> Playhead {
        Playhead(Mutex::new(Line {
            marks: VecDeque::from([Mark {
                first: 0,
                from,
                sound: false,
            }]),
            put: 0,
            at: None,
            told: 0,
            shown: 0,
            seek: None,
            seeks: 0,
        }))
    }

    /// The source's frame heard at `now`.
    pub fn heard(&self, now: Instant) -> u64 {
        let s = &mut *self.0.lock().unwrap();
        s.advance(now);
        if let Some(seek) = &s.seek {
            if seek.lands.is_none_or(|at| at > s.shown) {
                return seek.to;
            }
            s.seek = None;
        }
        let m = &s.marks[0];
        m.from + if m.sound { s.shown - m.first } else { 0 }
    }

    /// The output says at `now` that so many frames of the stream were
    /// heard.
    fn observe(&self, told: u64, now: Instant) {
        let s = &mut *self.0.lock().unwrap();
        s.told = told;
        s.at = match s.at {
            Some((at, since)) => {
                let at = at + now.saturating_duration_since(since).as_secs_f64() * RATE;
                let off = told as f64 - at;
                if off.abs() > REANCHOR {
                    Some((told as f64, now))
                } else {
                    // (no further ahead than what is shown may be)
                    Some(((at + GAIN * off).min((told + AHEAD) as f64), now))
                }
            }
            None => (told > 0).then_some((told as f64, now)),
        };
        s.advance(now);
    }

    /// From the stream's frame `first` on it is the source's from `from`
    /// on, or silence while the source waits there.
    fn mark(&self, first: u64, from: u64, sound: bool) {
        let s = &mut *self.0.lock().unwrap();
        s.marks.pop_back_if(|m| m.first == first);
        s.marks.push_back(Mark { first, from, sound });
    }

    /// So many frames are in the stream.
    fn put(&self, put: u64) {
        self.0.lock().unwrap().put = put;
    }

    /// A seek was asked for: shown at once. Returns its number.
    fn seek(&self, to: u64) -> u64 {
        let s = &mut *self.0.lock().unwrap();
        s.seeks += 1;
        s.seek = Some(Seek {
            number: s.seeks,
            to,
            lands: None,
        });
        s.seeks
    }

    /// Seek `number` goes to `to`, as the source counts.
    fn sought(&self, number: u64, to: u64) {
        if let Some(seek) = &mut self.0.lock().unwrap().seek {
            if seek.number == number {
                seek.to = to;
            }
        }
    }

    /// Its jump comes with the stream's frame `at`.
    fn lands(&self, number: u64, at: u64) {
        if let Some(seek) = &mut self.0.lock().unwrap().seek {
            if seek.number == number {
                seek.lands = Some(at);
            }
        }
    }

    /// It plays no more: stand still, at the end if it got there.
    fn stand(&self, at_end: bool) {
        let s = &mut *self.0.lock().unwrap();
        s.at = None;
        if at_end {
            s.shown = s.put;
        }
        s.advance(Instant::now());
    }
}

type Change<S> = Box<dyn FnOnce(&mut S) + Send>;

struct Orders<S> {
    changes: Vec<Change<S>>,
    /// The newest seek and its number.
    seek: Option<(u64, u64)>,
    waiting: bool,
    state: Option<PlayerState>,
    /// Why it failed.
    why: Option<Failure>,
}

struct Shared<S> {
    orders: Mutex<Orders<S>>,
    playhead: Arc<Playhead>,
    flow: Arc<Flow>,
}

impl<S: Source> Shared<S> {
    fn ended(&self, end: Result<(), Failure>) {
        let mut o = self.orders.lock().unwrap();
        o.state = Some(PlayerState::Ended);
        if let Err(why) = end {
            eprintln!("[hushmic] {}: {why}", S::NAME);
            o.state = Some(PlayerState::Failed { early: false });
            o.why = Some(why);
        }
    }
}

/// A source playing. See the module docs. Dropping it fades the sound out
/// without waiting for that.
pub struct Feeder<S: Source> {
    shared: Arc<Shared<S>>,
    thread: Option<Thread>,
}

impl<S: Source> Feeder<S> {
    /// Plays `source` from where it stands on the output that `open` opens.
    pub fn start(source: S, open: impl Open) -> Feeder<S> {
        let shared = Arc::new(Shared {
            orders: Mutex::new(Orders {
                changes: Vec::new(),
                seek: None,
                waiting: false,
                state: None,
                why: None,
            }),
            playhead: Arc::new(Playhead::new(source.position())),
            flow: Arc::default(),
        });
        let s = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("hushmic-play".into())
            .spawn(move || {
                let mut output = None;
                // A decoder that panics on a broken file ends the playback,
                // it does not leave it standing.
                let end = catch_unwind(AssertUnwindSafe(|| run(source, &s, open, &mut output)))
                    .unwrap_or_else(|_| {
                        let why = "an error in HushMic; its log says more";
                        Err(Failure::Other(why.into()))
                    });
                let stopped = s.flow.stop.swap(true, Ordering::AcqRel);
                // Whatever ended it, the sound thread fades out what it has.
                let until = Instant::now() + STOP_GRACE;
                while output.as_ref().is_some_and(|o| !o.finished()) && Instant::now() < until {
                    std::thread::park_timeout(TICK);
                }
                s.playhead.stand(end.is_ok() && !stopped);
                s.ended(end);
            });
        let thread = match thread {
            Ok(t) => Some(t.thread().clone()),
            Err(e) => {
                shared.ended(Err(Failure::Other(e.to_string())));
                None
            }
        };
        Feeder { shared, thread }
    }

    fn wake(&self) {
        if let Some(t) = &self.thread {
            t.unpark();
        }
    }

    /// Has the source changed before it renders on.
    pub fn change(&self, f: impl FnOnce(&mut S) + Send + 'static) {
        self.shared.orders.lock().unwrap().changes.push(Box::new(f));
        self.wake();
    }

    pub fn seek(&self, to: u64) {
        {
            let mut o = self.shared.orders.lock().unwrap();
            o.seek = Some((to, self.shared.playhead.seek(to)));
        }
        self.wake();
    }

    pub fn playhead(&self) -> &Arc<Playhead> {
        &self.shared.playhead
    }

    /// The source has nothing to play for now.
    pub fn waiting(&self) -> bool {
        self.shared.orders.lock().unwrap().waiting
    }

    pub fn state(&self) -> PlayerState {
        let state = self.shared.orders.lock().unwrap().state;
        state.unwrap_or(PlayerState::Playing)
    }

    /// Why it failed, once it has.
    pub fn why(&self) -> Option<Failure> {
        self.shared.orders.lock().unwrap().why.clone()
    }

    /// Fades out and ends, without waiting for it.
    pub fn stop(&self) {
        self.shared.flow.stop.store(true, Ordering::Release);
        self.wake();
    }
}

impl<S: Source> Drop for Feeder<S> {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The rendering side of the stream.
struct Stream<'a> {
    channels: usize,
    ready: Put,
    playhead: &'a Playhead,
    flow: &'a Flow,
    /// Frames put in so far.
    put: u64,
    /// The source's frame that goes on from there without a jump: with
    /// sound, or as the place where it waits.
    next: Option<(u64, bool)>,
    /// A seek whose jump is still to come.
    seek: Option<u64>,
    closed: bool,
    waiting: bool,
}

impl Stream<'_> {
    /// Renders until `want` frames are ready or the source ends.
    fn fill_up(&mut self, source: &mut impl Source, want: usize) -> Result<(), String> {
        while !self.closed && self.ready.held() / self.channels < want {
            let (samples, sound) = match source.next(BLOCK)? {
                Next::Sound(x) => (x, true),
                Next::Wait => (vec![0.0; BLOCK * self.channels], false),
                Next::End => (Vec::new(), false),
            };
            let frames = (samples.len() / self.channels) as u64;
            let from = source.position() - if sound { frames } else { 0 };
            if self.next != Some((from, sound)) {
                self.playhead.mark(self.put, from, sound);
            }
            if let Some(number) = self.seek.take_if(|_| !source.seeking()) {
                self.playhead.lands(number, self.put);
            }
            self.next = Some((source.position(), sound));
            self.waiting = !sound && frames > 0;
            self.ready.put(&samples);
            self.put += frames;
            self.playhead.put(self.put);
            if frames == 0 {
                self.closed = true;
                self.flow.closed.store(true, Ordering::Release);
            }
        }
        Ok(())
    }
}

/// The feeder's work, until the sound has ended or is to end. `output` is
/// where the one that `open` opens is kept.
fn run<S: Source>(
    mut source: S,
    shared: &Shared<S>,
    open: impl Open,
    output: &mut Option<Box<dyn Output>>,
) -> Result<(), Failure> {
    let (flow, playhead) = (&shared.flow, &shared.playhead);
    let channels = source.channels();
    let (put, take) = queue((FIRST + BLOCK) * channels);
    let mut stream = Stream {
        channels,
        ready: put,
        playhead,
        flow,
        put: 0,
        next: None,
        seek: None,
        closed: false,
        waiting: false,
    };
    let broken = Failure::Other;
    stream.fill_up(&mut source, FIRST).map_err(broken)?;
    let output = output.insert(open(
        channels as u16,
        Fill {
            channels,
            ready: take,
            flow: Arc::clone(flow),
            feeder: std::thread::current(),
            begun: false,
            last: vec![0.0; channels],
            gain: SEEK_FADE,
            over: false,
        },
    )?);
    let (mut last, mut still) = (output.heard(), 0);
    while !flow.stop.load(Ordering::Acquire) {
        let (changes, seek) = {
            let mut o = shared.orders.lock().unwrap();
            o.waiting = stream.waiting;
            (std::mem::take(&mut o.changes), o.seek.take())
        };
        for change in changes {
            change(&mut source);
        }
        if let Some((to, number)) = seek {
            playhead.sought(number, source.seek(to));
            stream.seek = Some(number);
        }
        stream.fill_up(&mut source, LEAD).map_err(broken)?;
        let (heard, now) = (output.heard(), Instant::now());
        playhead.observe(heard.saturating_sub(flow.dry.load(Ordering::Acquire)), now);
        if output.finished() {
            // (a slow disk leaves time for a stop to come and be done)
            let stopped = flow.stop.load(Ordering::Acquire);
            if stopped || stream.closed && stream.ready.held() == 0 {
                return Ok(());
            }
            let gone = || Failure::Output("the sound output is gone".into());
            return Err(output.lost().unwrap_or_else(gone));
        }
        still = if heard == last { still + 1 } else { 0 };
        last = heard;
        if still > STALL {
            return Err(Failure::Output("the sound output stands still".into()));
        }
        std::thread::park_timeout(TICK);
    }
    Ok(())
}

#[cfg(test)]
pub mod desk;

#[cfg(test)]
mod tests {
    use super::super::super::mixer::{Mixer, CROSSFADE};
    use super::super::super::take::FrozenTake;
    use super::super::super::types::Listen;
    use super::desk::{settled, until, Desk};
    use super::*;
    use std::sync::mpsc;

    /// `source` on an output the test plays.
    fn play<S: Source>(source: S) -> (Feeder<S>, Desk) {
        desk::play(|open| Feeder::start(source, open))
    }

    /// Every sample says which one it is.
    fn take(frames: usize) -> Arc<FrozenTake> {
        Arc::new(FrozenTake {
            raw: (0..frames).map(|i| i as f32 / 48_000.0).collect(),
            clean: (0..frames).map(|i| -(i as f32) / 48_000.0).collect(),
            columns: Vec::new(),
            modes: Vec::new(),
            strengths: Vec::new(),
        })
    }

    fn mixer(frames: usize) -> Mixer {
        Mixer::new(take(frames), Listen::HushMic, 0)
    }

    fn render(m: &mut Mixer, frames: usize) -> Vec<f32> {
        let mut x = vec![0.0; frames];
        let n = m.render(&mut x);
        x.truncate(n);
        x
    }

    #[test]
    fn the_output_gets_what_the_source_renders() {
        // two and a half laps, in buffers of all sizes
        let (_f, mut desk) = play(mixer(20_000));
        assert_eq!(desk.take(50_000), render(&mut mixer(20_000), 50_000));
        assert_eq!(desk.dry(), 0);
    }

    #[test]
    fn a_switch_and_a_seek_are_heard_after_what_is_ready() {
        let (f, mut desk) = play(mixer(100_000));
        let mut like = mixer(100_000);
        assert_eq!(desk.take(FIRST), render(&mut like, FIRST));
        desk.is_full();
        f.change(|m| m.set_side(Listen::Original));
        settled(&f);
        let ready = desk.ready();
        let mut want = render(&mut like, ready);
        like.set_side(Listen::Original);
        want.extend(render(&mut like, CROSSFADE + 1_000));
        assert_eq!(desk.take(want.len()), want);

        desk.is_full();
        f.seek(70_000);
        settled(&f);
        let ready = desk.ready();
        let mut want = render(&mut like, ready);
        like.seek(70_000);
        want.extend(render(&mut like, 5_000));
        assert_eq!(desk.take(want.len()), want);
        assert_eq!(*want.last().unwrap(), (70_000 + 4_759) as f32 / 48_000.0);
    }

    #[test]
    fn a_seek_shows_its_target_until_the_jump_is_heard() {
        let (f, mut desk) = play(mixer(100_000));
        let at = || f.playhead().heard(Instant::now());
        assert_eq!(at(), 0);
        desk.take(4_800);
        desk.shows(f.playhead(), 3_000, 3_000);
        desk.is_full();
        let jump = (4_800 + desk.ready() + SEEK_FADE) as u64;
        f.seek(70_000);
        assert_eq!(at(), 70_000, "at once");
        settled(&f);
        desk.take(4_000);
        // what was ready and the fade out are heard first
        desk.hears(jump - AHEAD - 1);
        until("the feeder reads the clock", || {
            f.playhead().0.lock().unwrap().told == jump - AHEAD - 1
        });
        std::thread::sleep(Duration::from_millis(40));
        assert_eq!(at(), 70_000);
        desk.shows(f.playhead(), jump + 100, 70_100);
    }

    #[test]
    fn it_ends_with_the_last_frame_heard() {
        let (f, mut desk) = play(mixer(10_000).once(true));
        assert_eq!(
            desk.take(20_000),
            render(&mut mixer(10_000).once(true), 20_000)
        );
        assert_eq!(desk.buffer(480).0, 0, "nothing comes after it");
        desk.shows(f.playhead(), 9_000, 9_000);
        assert_eq!(f.state(), PlayerState::Playing, "the rest is still heard");
        desk.hears(10_000);
        desk.finishes();
        until("it ends", || f.state() == PlayerState::Ended);
        assert_eq!(f.playhead().heard(Instant::now()), 10_000);
        assert_eq!(f.why(), None);
    }

    /// 1.0 all the way, once the first 5 ms have faded in.
    fn full(frames: usize) -> Mixer {
        let audio = || vec![1.0; frames];
        let take = FrozenTake::from_audio(audio(), audio());
        Mixer::new(Arc::new(take), Listen::Original, 0)
    }

    /// Goes from full down to nothing in 5 ms, without a step.
    fn fades_out(x: &[f32], channels: usize) {
        let step = 1.01 / SEEK_FADE as f32;
        let left: Vec<f32> = x.iter().step_by(channels).copied().collect();
        assert_eq!(left.len(), SEEK_FADE);
        assert!(1.0 - left[0] <= step && left[SEEK_FADE - 1] == 0.0);
        let falls = |w: &[f32]| w[1] < w[0] && w[0] - w[1] <= step;
        assert!(left.windows(2).all(falls), "{left:?}");
    }

    #[test]
    fn a_stop_fades_out_at_once() {
        let (f, mut desk) = play(full(48_000));
        desk.take(1_000);
        f.stop();
        let (n, x) = desk.buffer(480);
        fades_out(&x[..n], 1);
        assert_eq!(desk.buffer(480).0, 0);
        desk.finishes();
        until("it ends", || f.state() == PlayerState::Ended);
        let at = f.playhead().heard(Instant::now());
        assert_eq!(at, 0, "nothing was heard yet, and the end is far");
    }

    /// What it was given before the fade is still to be heard.
    #[test]
    fn a_stop_leaves_the_output_open_until_it_has_played() {
        let (f, mut desk) = play(full(48_000));
        desk.take(1_000);
        let stopped = Instant::now();
        f.stop();
        while stopped.elapsed() < STOP_GRACE / 5 {
            let open = desk.is_open();
            assert!(open || stopped.elapsed() >= STOP_GRACE);
            std::thread::sleep(Duration::from_millis(1));
        }
        desk.finishes();
        until("it closes", || !desk.is_open());
        assert_eq!(f.state(), PlayerState::Ended);
    }

    #[test]
    fn a_stop_before_the_first_buffer_is_silent() {
        let (f, mut desk) = play(full(48_000));
        f.stop();
        assert_eq!(desk.buffer(480), (0, vec![0.0; 480]));
        desk.finishes();
        until("it ends", || f.state() == PlayerState::Ended);
    }

    /// 1.0 for as many frames as it is allowed. Then it blocks, as on a
    /// slow disk, or it waits, as at the end of what is cleaned.
    struct Slow {
        allowed: mpsc::Receiver<usize>,
        blocks: bool,
        at: u64,
    }

    impl Slow {
        fn new(blocks: bool, frames: usize) -> (mpsc::Sender<usize>, Slow) {
            let (allow, allowed) = mpsc::channel();
            for _ in 0..frames / BLOCK {
                allow.send(BLOCK).unwrap();
            }
            let at = 0;
            (
                allow,
                Slow {
                    allowed,
                    blocks,
                    at,
                },
            )
        }
    }

    impl Source for Slow {
        const NAME: &'static str = "test";

        fn channels(&self) -> usize {
            2
        }

        fn position(&self) -> u64 {
            self.at
        }

        fn seek(&mut self, to: u64) -> u64 {
            to
        }

        fn seeking(&self) -> bool {
            false
        }

        fn next(&mut self, max: usize) -> Result<Next, String> {
            let n = match self.allowed.try_recv() {
                Ok(n) => n,
                Err(mpsc::TryRecvError::Empty) if !self.blocks => return Ok(Next::Wait),
                Err(_) => match self.allowed.recv() {
                    Ok(n) => n,
                    Err(_) => return Err("the disk is gone".into()),
                },
            };
            assert_eq!(n, max);
            self.at += n as u64;
            Ok(Next::Sound(vec![1.0; n * 2]))
        }
    }

    /// The feeder waits for its source, and nothing more gets ready.
    fn hangs(desk: &Desk) {
        let mut last = desk.ready();
        until("it waits for the disk", || {
            std::thread::sleep(Duration::from_millis(30));
            std::mem::replace(&mut last, desk.ready()) == last
        });
    }

    #[test]
    fn a_feeder_that_falls_behind_leaves_a_gap_without_a_click() {
        // Of the first buffer that is not all there, so many frames are
        // ready: none too, since an output asks for as much at a time as
        // the feeder renders. The gap lasts so many buffers.
        for (left, buffers) in [(300, 5), (100, 5), (0, 5), (400, 1), (479, 1)] {
            let (allow, source) = Slow::new(true, FIRST);
            let (f, mut desk) = play(source);
            let mut all = desk.take(FIRST - left);
            for _ in 0..buffers {
                let (n, x) = desk.buffer(480);
                assert_eq!(n, 480, "the output plays on");
                all.extend(x);
            }
            let gap = buffers * 480 - left;
            assert_eq!(desk.dry(), gap as u64);
            let silent = all.iter().filter(|v| **v == 0.0).count() / 2;
            assert_eq!(silent, (gap + 1).saturating_sub(SEEK_FADE));
            for _ in 0..LEAD / BLOCK {
                allow.send(BLOCK).unwrap();
            }
            until("it fills up again", || desk.ready() == LEAD);
            all.extend(desk.buffer(480).1);
            assert_eq!(all[all.len() - 2..], [1.0, 1.0]);
            let step = |w: &[f32]| (w[2] - w[0]).abs();
            let largest = all.windows(3).map(step).fold(0.0, f32::max);
            assert!(largest <= 1.01 / SEEK_FADE as f32, "a click of {largest}");
            // the playhead does not count the gap, and one of 40 ms and
            // more is longer than it may run on by itself
            allow.send(BLOCK).unwrap();
            let heard = FIRST + gap + 100;
            desk.shows(f.playhead(), heard as u64, FIRST as u64 + 100);
            drop(allow);
        }
    }

    #[test]
    fn a_stop_fades_out_what_is_not_there() {
        for left in [100, 0] {
            let (allow, source) = Slow::new(true, FIRST);
            let (f, mut desk) = play(source);
            desk.take(FIRST - left);
            f.stop();
            let (n, x) = desk.buffer(480);
            fades_out(&x[..n * 2], 2);
            assert_eq!(desk.buffer(480).0, 0);
            drop(allow);
        }
        // in a gap it is silent already, and on the way there it goes on
        for (gap, rest) in [(480, 0), (100, SEEK_FADE - 100)] {
            let (allow, source) = Slow::new(true, FIRST);
            let (f, mut desk) = play(source);
            desk.take(FIRST);
            let last = desk.buffer(gap).1[gap * 2 - 1];
            f.stop();
            let (n, x) = desk.buffer(480);
            assert_eq!(n, rest);
            assert!(x[..n * 2].iter().all(|v| *v < last));
            drop(allow);
        }
    }

    /// The source turns out to have ended there: the last of its sound
    /// still fades out, and then nothing comes any more.
    #[test]
    fn a_gap_at_the_very_end_fades_out_too() {
        let (mut put, take) = queue(960);
        let flow: Arc<Flow> = Arc::default();
        let mut fill = Fill {
            channels: 1,
            ready: take,
            flow: Arc::clone(&flow),
            feeder: std::thread::current(),
            begun: false,
            last: vec![0.0],
            gain: SEEK_FADE,
            over: false,
        };
        put.put(&[1.0; 100]);
        let mut all = [0.0; 960];
        assert_eq!(fill.fill(&mut all[..200]), 200);
        flow.closed.store(true, Ordering::Release);
        assert_eq!(fill.fill(&mut all[200..]), SEEK_FADE - 100);
        assert_eq!(all[..100], [1.0; 100]);
        fades_out(&all[100..100 + SEEK_FADE], 1);
        assert_eq!(flow.dry.load(Ordering::Acquire), SEEK_FADE as u64);
        assert_eq!(fill.fill(&mut all), 0);
    }

    /// However the two threads meet there: as often as they do in a moment.
    #[test]
    fn the_last_frames_are_never_taken_for_missing() {
        let end = Instant::now() + Duration::from_millis(300);
        while Instant::now() < end {
            let (mut put, take) = queue(64);
            let flow: Arc<Flow> = Arc::default();
            let mut fill = Fill {
                channels: 1,
                ready: take,
                flow: Arc::clone(&flow),
                feeder: std::thread::current(),
                begun: false,
                last: vec![0.0],
                gain: SEEK_FADE,
                over: false,
            };
            let theirs = Arc::clone(&flow);
            let feeds = std::thread::spawn(move || {
                put.put(&[1.0; 64]);
                theirs.closed.store(true, Ordering::Release);
            });
            let (mut given, mut n) = (0, 16);
            while n == 16 {
                n = fill.fill(&mut [0.0; 16]);
                given += n as u64;
            }
            feeds.join().unwrap();
            assert_eq!(given - flow.dry.load(Ordering::Acquire), 64);
        }
    }

    #[test]
    fn dropping_it_never_waits_for_the_source() {
        let (allow, source) = Slow::new(true, FIRST);
        let (f, mut desk) = play(source);
        desk.take(LEAD * 2);
        // the feeder now waits for a disk that never answers
        drop(f);
        assert_eq!(desk.buffer(480).0, SEEK_FADE);
        drop(allow);
    }

    /// The output is done with the fade before the disk answers.
    #[test]
    fn a_stop_beside_a_slow_disk_is_no_failure() {
        let (allow, source) = Slow::new(true, FIRST);
        let (f, mut desk) = play(source);
        desk.take(LEAD * 2);
        hangs(&desk);
        f.stop();
        assert_eq!(desk.buffer(480).0, SEEK_FADE);
        desk.finishes();
        for _ in 0..LEAD / BLOCK + 1 {
            // (it may have ended by now)
            let _ = allow.send(BLOCK);
        }
        until("it ends", || f.state() != PlayerState::Playing);
        assert_eq!((f.state(), f.why()), (PlayerState::Ended, None));
    }

    #[test]
    fn a_source_that_waits_is_silent_and_the_playhead_stands() {
        let (allow, source) = Slow::new(false, 2_400);
        let (f, mut desk) = play(source);
        until("the page hears of it", || f.waiting());
        let x = desk.take(2_400 + 1_200);
        assert_eq!((x[0], x[4_799], x[4_800]), (1.0, 1.0, 0.0));
        desk.shows(f.playhead(), 2_000, 2_000);
        desk.shows(f.playhead(), 3_600, 2_400);
        assert_eq!(f.playhead().heard(Instant::now()), 2_400, "it stands");
        for _ in 0..40 {
            allow.send(BLOCK).unwrap();
        }
        // the silence that was ready, then the sound goes on
        let x = desk.take(LEAD + 1_920);
        until("the page hears of it", || !f.waiting());
        let silent = x.iter().position(|&v| v == 1.0).unwrap() / 2;
        assert!(silent <= LEAD + BLOCK, "{silent}");
        assert!(x[silent * 2..].iter().all(|&v| v == 1.0));
        desk.shows(f.playhead(), (3_600 + silent + 200) as u64, 2_600);
    }

    /// It failed, and why.
    fn fails<S: Source>(f: &Feeder<S>, why: Failure) {
        until("it fails", || f.state() != PlayerState::Playing);
        assert_eq!(f.state(), PlayerState::Failed { early: false });
        assert_eq!(f.why(), Some(why));
    }

    #[test]
    fn an_output_that_is_not_there_is_a_failure() {
        let no = || Failure::Output("there is none".into());
        // from the start
        let f = Feeder::start(mixer(48_000), move |_, _| Err(no()));
        fails(&f, no());
        // it goes away, and says why or does not
        let gone = || Failure::Output("the sound output is gone".into());
        let busy = || Failure::Other("somebody else has it".into());
        for (says, why) in [(None, gone()), (Some(busy()), busy())] {
            let (f, mut desk) = play(mixer(48_000));
            desk.take(2_000);
            *desk.output.lost.lock().unwrap() = says;
            desk.finishes();
            fails(&f, why);
        }
    }

    /// The sound fades out, and the reason says what broke.
    #[test]
    fn a_source_that_breaks_is_a_failure() {
        let gone = || Failure::Other("the disk is gone".into());
        // before anything plays
        let (allow, source) = Slow::new(true, 0);
        drop(allow);
        let f = Feeder::start(source, |_, _| unreachable!("nothing to play"));
        fails(&f, gone());
        // and in the middle: it fails, or it panics
        let bug = Failure::Other("an error in HushMic; its log says more".into());
        for (panics, why) in [(false, gone()), (true, bug)] {
            let (allow, source) = Slow::new(true, FIRST);
            let (f, mut desk) = play(source);
            desk.take(LEAD * 2);
            hangs(&desk);
            if panics {
                f.change(|_| panic!("as a broken file may make a decoder do"));
                allow.send(BLOCK).unwrap();
                allow.send(BLOCK).unwrap();
            } else {
                drop(allow);
            }
            until("it notices", || desk.is_told_to_stop());
            let (n, x) = desk.buffer(480);
            fades_out(&x[..n * 2], 2);
            desk.finishes();
            fails(&f, why);
        }
    }

    #[test]
    fn an_output_that_does_not_play_is_a_failure() {
        let (f, mut desk) = play(mixer(48_000));
        desk.take(2_000);
        desk.shows(f.playhead(), 1_000, 1_000);
        fails(&f, Failure::Output("the sound output stands still".into()));
        assert_eq!(f.playhead().heard(Instant::now()), 1_000 + AHEAD);
    }

    /// A clock that counts whole buffers of 10 ms, read now and then: the
    /// playhead follows the sound, not the steps.
    #[test]
    fn a_clock_that_steps_moves_the_playhead_smoothly() {
        let start = Instant::now();
        let at = |ms: f64| start + Duration::from_secs_f64(ms / 1e3);
        let p = Playhead::new(1_000_000);
        p.mark(0, 1_000_000, true);
        p.put(u64::MAX);
        let mut shown = Vec::new();
        let (mut read, mut paint) = (3.0, 0.0);
        for step in 0..4_000 {
            let ms = step as f64;
            if ms >= read {
                p.observe((ms / 10.0).floor() as u64 * 480, at(ms));
                // the feeder wakes with a buffer, or a little later
                read += [10.0, 11.0, 9.0, 16.0][step % 4];
            }
            if ms >= paint {
                shown.push((ms, p.heard(at(ms)) - 1_000_000));
                paint += 16.0;
            }
        }
        for w in shown.windows(2).filter(|w| w[0].0 > 1_000.0) {
            let step = w[1].1 as i64 - w[0].1 as i64;
            assert!((680..=860).contains(&step), "{w:?}: 768 is 16 ms");
            let off = w[1].1 as f64 - w[1].0 * 48.0;
            assert!((-480.0..=0.0).contains(&off), "{off} off");
        }
    }

    #[test]
    fn an_output_that_stands_holds_the_playhead() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let p = Playhead::new(0);
        p.mark(0, 0, true);
        p.put(48_000);
        for ms in (10..=500).step_by(10) {
            p.observe(ms * 48, at(ms));
        }
        assert_eq!(p.heard(at(500)), 24_000);
        // it moves to another device, which takes a while
        let mut last = 24_000;
        for ms in (510..=900).step_by(10) {
            p.observe(24_000, at(ms));
            let now = p.heard(at(ms));
            assert!(now >= last && now <= 24_000 + AHEAD, "{now}");
            last = now;
        }
        for ms in (910..=1_300).step_by(10) {
            p.observe(24_000 + (ms - 900) * 48, at(ms));
            let now = p.heard(at(ms));
            assert!(now >= last, "never back");
            last = now;
        }
        let off = last - (24_000 + 400 * 48);
        assert!(off < 48, "{off} frames ahead of what is heard");
        // nothing is heard that was not put in
        p.observe(48_000, at(1_700));
        assert_eq!(p.heard(at(1_720)), 48_000);
    }

    #[test]
    fn the_newest_seek_is_the_one_that_shows() {
        let now = Instant::now();
        let p = Playhead::new(0);
        p.mark(0, 0, true);
        p.put(100_000);
        p.observe(10_000, now);
        assert_eq!(p.heard(now), 10_000);
        let first = p.seek(500_000);
        p.sought(first, 500_000);
        p.mark(20_000, 500_000, true);
        p.lands(first, 20_000);
        let second = p.seek(700_000);
        assert_eq!(p.heard(now), 700_000);
        // the first one's jump is heard while the second is under way
        p.observe(21_000, now);
        p.sought(first, 1);
        p.lands(first, 1);
        assert_eq!(p.heard(now), 700_000);
        p.sought(second, 600_000);
        assert_eq!(p.heard(now), 600_000, "the file is shorter than that");
        p.mark(30_000, 600_000, true);
        p.lands(second, 30_000);
        p.observe(29_999, now);
        assert_eq!(p.heard(now), 600_000);
        p.observe(35_000, now);
        assert_eq!(p.heard(now), 605_000);
        assert_eq!(p.0.lock().unwrap().marks.len(), 1, "old marks go");
    }
}
