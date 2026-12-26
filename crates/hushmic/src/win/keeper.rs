// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What the main loop decides about the sound on Windows, turn by turn: when
//! the sound process is started again, when a microphone that went gives way
//! to another, what counts as wrong and for how long, and what the user is
//! told. The rules are the ones the loop has on Linux ([`crate::watchdog`],
//! [`FailureGate`]); what feeds them is not a graph but what the sound
//! process and Windows say.
//!
//! It asks no clock and calls no system: the loop hands it the time and a
//! [`Backend`], so the tests run it with a fake one on every system.

use super::child::Heard;
use super::faults;
use super::live::{has, sources, Live, Sound};
use super::setup::{Done, Job};
use crate::apps::{self, DirectWatch, DIRECT_AFTER};
use crate::appstate::{AppRef, DirectUse, Phase, StartReason};
use crate::config::Config;
use crate::controller::RunMode;
use crate::notify::{FailureGate, Problem};
use crate::snapshot::{Lifecycle, Start, START_LIMIT};
use crate::tr;
use crate::usemark::UseMark;
use crate::watchdog::{Backoff, Recovery, Switch};
use hushmic_live::proto::{Fault, Installed, Output, Outputs, Setup};
use std::io;
use std::time::{Duration, Instant};

/// How long our window's word that it listens holds: it says so every
/// second, and a window that is gone says nothing.
pub const LISTEN_LEASE: Duration = Duration::from_millis(2500);
/// How long something may be wrong before the desktop says so too: at
/// sign-in the sound comes up piece by piece.
const TELL_AFTER: Duration = Duration::from_secs(5);
/// A sound process that ran this long is a good one: the next that ends
/// is started again at once.
const PROVEN: Duration = Duration::from_secs(30);
/// Ticks (of 5 s) in which the engine took no sound, though a program
/// listens and a microphone is open: it hangs.
const STILL_TICKS: u32 = 3;
/// How long a new sound process may say nothing about a fault the one
/// before it had, until that counts as over.
const EARLY: Duration = Duration::from_secs(3);
/// The loop comes by at every tick (5 s). When it did not for this long, the
/// computer slept: `Instant` goes on meanwhile. (No clock tells it for sure:
/// in Modern Standby Windows runs on, and only stops the programs.)
const SLEPT: Duration = Duration::from_secs(10);

/// What the keeper asks of the backend and tells it: [`Live`], or a fake.
pub trait Backend {
    fn sound(&self) -> Option<&Sound>;
    fn heard(&self) -> &Heard;
    fn is_running(&mut self) -> bool;
    /// How long the present process has been running.
    fn ran(&self) -> Option<Duration>;
    fn hung_at(&self) -> Option<Instant>;
    /// Asks the process whether it still listens; [`Backend::hung_at`] has
    /// the answer.
    fn ask(&mut self);
    /// No process runs for this way out until it is None again.
    fn keep_off(&mut self, way: Option<Output>);
    /// The computer slept: what the process still owes an answer to counts
    /// from now on.
    fn woke(&mut self);
    fn last_sound(&mut self) -> Option<u64>;
    fn is_muted(&self) -> bool;
    fn active_mic(&self) -> Option<&str>;
    fn in_use(&self) -> Option<&str>;
    /// A microphone as the window names it.
    fn label(&self, cfg: &Config, device: &str) -> String;
    fn enable(&mut self, cfg: &Config) -> io::Result<()>;
    fn disable(&mut self);
    /// Ends a process that hangs.
    fn kill(&mut self);
    fn set_mic_fallback(&mut self, on: bool);
    fn listen(&mut self, on: bool);
    fn retry(&mut self);
}

impl Backend for Live {
    fn sound(&self) -> Option<&Sound> {
        Live::sound(self)
    }
    fn heard(&self) -> &Heard {
        Live::heard(self)
    }
    fn is_running(&mut self) -> bool {
        Live::is_running(self)
    }
    fn ran(&self) -> Option<Duration> {
        Live::ran(self)
    }
    fn hung_at(&self) -> Option<Instant> {
        Live::hung_at(self)
    }
    fn ask(&mut self) {
        Live::ask(self)
    }
    fn keep_off(&mut self, way: Option<Output>) {
        Live::keep_off(self, way)
    }
    fn woke(&mut self) {
        Live::woke(self)
    }
    fn last_sound(&mut self) -> Option<u64> {
        Live::last_sound(self)
    }
    fn is_muted(&self) -> bool {
        Live::mode(self) == RunMode::Mute
    }
    fn active_mic(&self) -> Option<&str> {
        Live::active_mic(self)
    }
    fn in_use(&self) -> Option<&str> {
        Live::in_use(self)
    }
    fn label(&self, cfg: &Config, device: &str) -> String {
        let mics = Live::sound(self).map(sources).unwrap_or_default();
        self.mic_name(cfg, &mics, device)
            .unwrap_or_else(|| device.to_string())
    }
    fn enable(&mut self, cfg: &Config) -> io::Result<()> {
        Live::enable(self, cfg)
    }
    fn disable(&mut self) {
        let _ = Live::disable(self);
    }
    fn kill(&mut self) {
        Live::kill(self)
    }
    fn set_mic_fallback(&mut self, on: bool) {
        Live::set_mic_fallback(self, on)
    }
    fn listen(&mut self, on: bool) {
        Live::listen(self, on)
    }
    fn retry(&mut self) {
        Live::retry(self)
    }
}

/// How the chosen way out stands.
fn there(b: &impl Backend, cfg: &Config) -> Installed {
    b.sound()
        .map(|s| faults::installed(cfg.output, s).clone())
        .unwrap_or_default()
}

/// What the loop lends the keeper for a turn.
pub struct Loop<'a> {
    pub cfg: &'a Config,
    pub now: Instant,
    /// `diagnostics::engine_generation`
    pub generation: u64,
    /// HushMic's window is open.
    pub window: bool,
    pub lifecycle: &'a mut Lifecycle,
    pub why: &'a mut Start,
    pub gate: &'a mut FailureGate,
}

/// What the turn is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Beat {
    /// The loop had something else to do.
    Other,
    /// Its 5 s tick.
    Tick,
    /// The running sound process ended.
    Ended,
    /// Somebody wants it to be tried again now: the user, or the computer
    /// that woke up.
    Again,
}

/// What the loop does or says for the keeper.
#[derive(Clone, Debug, PartialEq)]
pub enum Tell {
    /// The sound process went, or listens to another microphone: whoever
    /// records it (a mic check) stops.
    Interrupted,
    Problem {
        problem: Problem,
        title: String,
        body: String,
    },
    /// What was wrong is over, and there is nothing to say about it: the
    /// notification of it goes.
    Over,
    /// Windows' default microphone is another one now, while a program uses
    /// HushMic.
    Moved(String),
    /// Programs lost HushMic's microphone and did not come back to it: it is
    /// to be chosen in them again.
    Lost { title: String, body: String },
}

#[derive(Clone, Debug, PartialEq)]
struct Trouble {
    fault: Fault,
    /// Since when something is wrong.
    since: Instant,
    /// Since when it is this fault.
    this: Instant,
    /// The desktop was told of it.
    told: bool,
}

/// Programs whose microphone went: the USB microphone, with the sound process
/// that ended, or the one of the other way out.
#[derive(Debug)]
struct Lost {
    programs: Vec<AppRef>,
    had: Output,
    now: Output,
}

#[derive(Default)]
pub struct Keeper {
    recovery: Recovery,
    backoff: Backoff,
    trouble: Option<Trouble>,
    /// When the last one was over.
    mended: Option<Instant>,
    /// The ways out it worked with since HushMic began: only with one of
    /// them can it run "again". The first time with the other one, the apps
    /// still listen at the one before: they do not hear the user "again".
    worked: Vec<Output>,
    /// The way out the last failure was told of. That the other one works
    /// is no recovery either.
    failed: Option<Output>,
    /// The way out in use is on this computer and can be used, and when that
    /// was found.
    stands: bool,
    came: Option<Instant>,
    setup: Setup,
    /// The driver of this way out is being taken away.
    away: Option<Output>,
    /// It is the one HushMic uses, so no sound process runs.
    held: bool,
    /// The way out the user had taken away: that it is gone is no news.
    removed: Option<Output>,
    listening: Option<Instant>,
    /// The programs that used HushMic at the last turn of the sound process.
    used: Vec<AppRef>,
    /// Those that have to come to the microphone there is now, and since when
    /// it is there.
    lost: Option<Lost>,
    back: Option<Instant>,
    followed: Option<String>,
    /// When the engine last took sound, and for how many ticks that is so.
    stood: Option<(u64, u32)>,
    direct: DirectWatch,
    /// A microphone was open at the last word of the process.
    flowed: bool,
    due: Option<Instant>,
    /// The last turn.
    turned: Option<Instant>,
}

impl Keeper {
    pub fn new() -> Keeper {
        Keeper {
            recovery: Recovery::in_place(),
            ..Keeper::default()
        }
    }

    /// Asked before every turn: did the computer sleep since the last one,
    /// and how long? Then what was wrong before that is not wrong for hours,
    /// a microphone that is missing may just be waking up too, a process
    /// that owes an answer slept as well, and the turn is one for
    /// [`Beat::Again`].
    pub fn slept(&mut self, b: &mut impl Backend, now: Instant) -> Option<Duration> {
        let last = self.turned.replace(now)?;
        let time = now.saturating_duration_since(last);
        if time < SLEPT {
            return None;
        }
        self.recovery = Recovery::in_place();
        b.woke();
        Some(time)
    }

    /// One turn, before the loop publishes its state. Cheap when nothing
    /// happened.
    pub fn turn(&mut self, b: &mut impl Backend, l: &mut Loop, beat: Beat) -> Vec<Tell> {
        let mut out = Vec::new();
        if self.listening.is_some_and(|until| l.now >= until) {
            self.listen(b, false, l.now);
        }
        if let Some(sound) = b.sound() {
            self.settle(sound);
        }
        self.removed = self.removed.filter(|o| *o == l.cfg.output);
        self.held = self.away == Some(l.cfg.output);
        self.weigh(b, l, beat);
        if l.cfg.enabled && !self.held {
            self.keep(b, l, beat, &mut out);
            self.recover(b, l, &mut out);
            self.complain(b, l, &mut out);
            let failed = out.iter().any(|t| {
                let Tell::Problem { problem, .. } = t else {
                    return false;
                };
                matches!(problem, Problem::Failure | Problem::Flapping)
            });
            if failed {
                self.failed = Some(l.cfg.output);
            }
        } else {
            self.recovery = Recovery::in_place();
            self.backoff = Backoff::new();
            self.stood = None;
            self.used.clear();
            self.lost = None;
            if !l.cfg.enabled {
                l.gate.reset();
            }
        }
        self.follow(b, l, &mut out);
        self.due = self.next(b, l.now);
        out
    }

    /// When the loop has to come again, though nothing happens.
    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    // --- the sound process -----------------------------------------------

    fn keep(&mut self, b: &mut impl Backend, l: &mut Loop, beat: Beat, out: &mut Vec<Tell>) {
        let mut beat = beat;
        if b.is_running() {
            self.used = apps::of_users(&b.heard().using);
            let deaf = b.hung_at().is_some_and(|at| l.now >= at);
            if deaf || self.stands_still(b, beat) {
                let what = if deaf {
                    "does not answer"
                } else {
                    "takes no sound any more"
                };
                eprintln!("[hushmic] the sound process {what}; ending it");
                b.kill();
                l.lifecycle
                    .failed(&format!("the sound process {what}"), l.generation);
                beat = Beat::Ended;
            }
        }
        if b.is_running() {
            if beat == Beat::Again {
                self.backoff = Backoff::new();
                b.retry();
            }
            if beat == Beat::Tick {
                b.ask();
            }
            let heard = b.heard();
            let up = heard.microphone.is_some();
            if up {
                l.lifecycle.observe(l.generation, Some(true));
            }
            self.miss(b, l, out);
            if b.ran().is_some_and(|t| t >= PROVEN) {
                self.backoff.record(true);
            }
            if up && self.trouble.is_none() {
                let new = !self.worked.contains(&l.cfg.output);
                if new {
                    self.worked.push(l.cfg.output);
                }
                if new || self.failed.is_some_and(|o| o != l.cfg.output) {
                    self.failed = None;
                    if l.gate.on_first_up() {
                        out.push(Tell::Over);
                    }
                }
                if l.gate.on_healthy_at(l.now) {
                    // Who reads that the apps hear them again, and is muted,
                    // presses the key for it: and is heard.
                    let body = match b.is_muted() {
                        true => tr!("notify-running-again-muted-body-win"),
                        false => tr!("notify-running-again-body-win"),
                    };
                    out.push(Tell::Problem {
                        problem: Problem::Recovered,
                        title: tr!("notify-running-again-summary"),
                        body,
                    });
                }
                l.gate.on_up();
            }
            return;
        }
        let used = std::mem::take(&mut self.used);
        if !used.is_empty() && l.cfg.output == Output::UsbMic {
            self.moved(used, Output::UsbMic, Output::UsbMic);
        }
        let go = match beat {
            Beat::Again => {
                self.backoff = Backoff::new();
                true
            }
            Beat::Tick | Beat::Ended => self.backoff.should_attempt(),
            Beat::Other => false,
        };
        if !go {
            return;
        }
        out.push(Tell::Interrupted);
        eprintln!("[hushmic] starting the sound process again");
        *l.why = Start::Watchdog;
        // Whether it is a good one shows after a while (`PROVEN`).
        self.backoff.record(false);
        match b.enable(l.cfg) {
            Ok(()) => {
                if l.gate.on_respawn_at(l.now) {
                    out.push(Tell::Problem {
                        problem: Problem::Flapping,
                        title: tr!("notify-crashing-title-win"),
                        body: tr!("notify-crashing-body-win"),
                    });
                }
            }
            Err(e) => self.not_started(&e.to_string(), l, out),
        }
    }

    /// `programs` used the way out `had`, and need the microphone of `now`,
    /// which is not there yet: they are told of it once it is.
    pub fn moved(&mut self, programs: Vec<AppRef>, had: Output, now: Output) {
        self.lost = (!programs.is_empty()).then_some(Lost { programs, had, now });
        self.back = None;
    }

    /// The USB microphone goes with the sound process. Some programs come
    /// back to it by themselves; the others hear nothing any more, or took a
    /// real one, which no mute of HushMic's reaches. Likewise after a change
    /// to a way out that had to be installed first; if the user takes that
    /// change back, the USB microphone was unplugged all the same.
    fn miss(&mut self, b: &mut impl Backend, l: &Loop, out: &mut Vec<Tell>) {
        let way = l.cfg.output;
        let unplugged = |x: &Lost| x.had == way && way == Output::UsbMic;
        self.lost = self.lost.take().filter(|x| x.now == way || unplugged(x));
        let there = b.heard().microphone.as_ref();
        let Some(name) = there.filter(|_| self.lost.is_some()) else {
            self.back = None;
            return;
        };
        let back = *self.back.get_or_insert(l.now);
        if l.now < back + DIRECT_AFTER {
            return;
        }
        self.back = None;
        let Some(mut lost) = self.lost.take() else {
            return;
        };
        let used = &self.used;
        lost.programs.retain(|a| !used.iter().any(|u| u.id == a.id));
        if !lost.programs.is_empty() {
            let ids: Vec<&str> = lost.programs.iter().map(|a| a.id.as_str()).collect();
            let ids = ids.join(", ");
            eprintln!("[hushmic] HushMic's microphone is there, but not used by {ids}");
            let (title, body) = faults::choose(&lost.programs, lost.had, name);
            out.push(Tell::Lost { title, body });
        }
    }

    fn not_started(&mut self, e: &str, l: &mut Loop, out: &mut Vec<Tell>) {
        eprintln!("hushmic: {e}");
        l.lifecycle.failed(e, l.generation);
        if l.gate.on_enable_error(e, false) {
            let (title, body) = faults::not_started();
            out.push(Tell::Problem {
                problem: Problem::Failure,
                title,
                body,
            });
        }
    }

    /// A program listens and a microphone is open, but the engine takes no
    /// sound: asked at every tick. (Ticks, not time: after a sleep hours
    /// have passed, and the streams need a moment.)
    fn stands_still(&mut self, b: &mut impl Backend, beat: Beat) -> bool {
        if beat != Beat::Tick {
            return false;
        }
        let h = b.heard();
        let should = !h.using.is_empty() && h.mic.is_some() && h.fault.is_none();
        let last = if should { b.last_sound() } else { None };
        self.stood = last.map(|l| match self.stood {
            Some((before, ticks)) if before == l => (l, ticks + 1),
            _ => (l, 0),
        });
        let still = self.stood.is_some_and(|(_, ticks)| ticks >= STILL_TICKS);
        if still {
            self.stood = None;
        }
        still
    }

    // --- the microphone --------------------------------------------------

    /// The chosen microphone went, or is back.
    fn recover(&mut self, b: &mut impl Backend, l: &mut Loop, out: &mut Vec<Tell>) {
        if !b.is_running() {
            return;
        }
        let there = |s: &Sound| l.cfg.mic.as_deref().is_some_and(|m| has(s, m));
        let present = b.sound().filter(|s| s.service).map(there);
        let decision = self.recovery.observe(
            l.cfg.mic.is_some(),
            b.active_mic() == l.cfg.mic.as_deref(),
            present,
            false,
            l.now,
        );
        let (Some(switch), Some(chosen)) = (decision, l.cfg.mic.as_deref()) else {
            return;
        };
        let stood_in = self.followed.clone();
        *l.why = Start::Recovery;
        b.set_mic_fallback(switch == Switch::Fallback);
        eprintln!(
            "[hushmic] the chosen microphone is {}",
            match switch {
                Switch::Fallback => "gone; another one stands in",
                Switch::Return => "back",
            }
        );
        out.push(Tell::Interrupted);
        if let Err(e) = b.enable(l.cfg) {
            return self.not_started(&e.to_string(), l, out);
        }
        let other = match switch {
            Switch::Fallback => b.in_use().map(str::to_string),
            Switch::Return => stood_in,
        };
        // Told as moved already.
        self.followed = b.in_use().map(str::to_string);
        // Without another microphone nothing stood in: then its absence is
        // the news, and [`Keeper::complain`] has it.
        let Some(other) = other else {
            return;
        };
        let mic = b.label(l.cfg, chosen);
        let standin = b.label(l.cfg, &other);
        let (problem, body) = match switch {
            Switch::Fallback => (
                Problem::MicFallback,
                tr!("notify-mic-fallback-body", mic = mic, standin = standin),
            ),
            Switch::Return => (
                Problem::MicBack,
                tr!("notify-mic-return-body", mic = mic, standin = standin),
            ),
        };
        out.push(Tell::Problem {
            problem,
            title: "HushMic".into(),
            body,
        });
    }

    /// Windows' default moved under "System default" while a program uses
    /// HushMic: say to which microphone.
    fn follow(&mut self, b: &mut impl Backend, l: &Loop, out: &mut Vec<Tell>) {
        let following = l.cfg.enabled && b.is_running() && b.active_mic().is_none();
        if !following {
            self.followed = None;
            return;
        }
        // Between two microphones there may be none for a moment.
        let Some(new) = b.in_use().map(str::to_string) else {
            return;
        };
        // The chosen one is back and Windows' default again: [`recover`]
        // says so in a moment, with the name of the one that stood in.
        if l.cfg.mic.as_ref() == Some(&new) {
            return;
        }
        let old = self.followed.replace(new.clone());
        let Some(old) = old.filter(|o| *o != new && !b.heard().using.is_empty()) else {
            return;
        };
        let gone = b.sound().is_some_and(|s| !has(s, &old));
        let (old, new) = (b.label(l.cfg, &old), b.label(l.cfg, &new));
        out.push(Tell::Moved(if gone {
            tr!("notify-mic-fallback-body", mic = old, standin = new)
        } else {
            tr!("notify-default-switched-body", new = new, old = old)
        }));
    }

    // --- what is wrong ---------------------------------------------------

    /// Which fault there is now, and since when something is wrong.
    fn weigh(&mut self, b: &mut impl Backend, l: &Loop, beat: Beat) {
        let stands = matches!(there(b, l.cfg), Installed::Yes { .. });
        if !std::mem::replace(&mut self.stands, stands) && stands {
            self.came = Some(l.now);
        }
        // It is being taken away: that is what the user wanted.
        let fault = match self.held {
            true => None,
            false => faults::now(l.cfg.output, b.sound(), b.heard()),
        };
        let Some(fault) = fault else {
            // A process that has just begun has not come across it yet.
            let ready = b.heard().microphone.is_some();
            let early = !ready && b.is_running() && b.ran().is_none_or(|t| t < EARLY);
            if self.trouble.is_some() && !early {
                self.trouble = None;
                self.mended = Some(l.now);
            }
            return;
        };
        // Just installed: the process said that before, and has not looked
        // again.
        let missing = matches!(fault, Fault::CableMissing | Fault::UsbMissing);
        if missing && stands && self.came.is_some_and(|t| l.now < t + START_LIMIT) {
            (self.trouble, self.mended) = (None, self.came);
            return;
        }
        let same = |t: &Trouble| std::mem::discriminant(&t.fault) == std::mem::discriminant(&fault);
        let known = self.trouble.as_ref().is_some_and(same);
        if !known {
            eprintln!("[hushmic] {}", faults::words(&fault, &there(b, l.cfg)));
        }
        let t = self.trouble.get_or_insert(Trouble {
            fault: fault.clone(),
            since: l.now,
            this: l.now,
            told: false,
        });
        t.fault = fault;
        if !known {
            // Another one is news, and may pass by itself as well.
            (t.this, t.told) = (l.now, false);
        }
        if beat == Beat::Again {
            (t.since, t.this) = (l.now, l.now);
        }
    }

    /// Tells the desktop what is wrong, once it is for a while.
    fn complain(&mut self, b: &mut impl Backend, l: &mut Loop, out: &mut Vec<Tell>) {
        // The user is mending it.
        let busy = matches!(self.setup, Setup::Running { .. });
        let Some(t) = self.trouble.as_mut().filter(|t| !t.told && !busy) else {
            return;
        };
        // A computer without a microphone needs none while no program wants
        // one.
        let of_the_mic = matches!(
            t.fault,
            Fault::MicGone | Fault::MicDenied | Fault::MicBusy { .. } | Fault::MicFailed { .. }
        );
        let matters = !of_the_mic || !b.heard().using.is_empty();
        // At first the window says it, with the way to get one: this would
        // lie over the page it has just sent the user to.
        let in_window = l.window
            && self.worked.is_empty()
            && matches!(t.fault, Fault::CableMissing | Fault::UsbMissing)
            && there(b, l.cfg) == Installed::No;
        let known = match t.fault {
            // Said by whoever tried to start it.
            Fault::Engine { .. } => !b.is_running(),
            _ => self.removed.is_some() && t.fault.is_of_the_way_out(),
        };
        let early = l.now < t.this + faults::patience(&t.fault) + TELL_AFTER;
        if known || in_window || !matters || early {
            return;
        }
        t.told = true;
        let (title, body) = faults::note(&t.fault, &there(b, l.cfg));
        // (Several of them have the same title.)
        if l.gate.on_enable_error(&body, false) {
            out.push(Tell::Problem {
                problem: Problem::Failure,
                title,
                body,
            });
        }
    }

    /// The fault to show; also while HushMic is off, where a look at the
    /// devices is enough to know it.
    pub fn fault(&self) -> Option<&Fault> {
        self.trouble.as_ref().map(|t| &t.fault)
    }

    /// The phase, from what the lifecycle says of the process alone.
    pub fn phase(
        &self,
        process: (Phase, Option<StartReason>),
        now: Instant,
    ) -> (Phase, Option<StartReason>) {
        match self.phase_of(process, now) {
            // The window would say "Running again." after it.
            (Phase::Reconnecting, _) if self.worked.is_empty() => {
                (Phase::Starting, Some(StartReason::Settings))
            }
            phase => phase,
        }
    }

    fn phase_of(
        &self,
        process: (Phase, Option<StartReason>),
        now: Instant,
    ) -> (Phase, Option<StartReason>) {
        if process.0 == Phase::Off {
            return process;
        }
        if self.held {
            return (Phase::Reconnecting, None);
        }
        let Some(t) = &self.trouble else {
            // The way out has just come: the process takes a moment to use
            // it.
            let just = self.mended.is_some_and(|t| now < t + START_LIMIT);
            return match process.0 {
                Phase::Down if just => (Phase::Reconnecting, None),
                _ => process,
            };
        };
        if now >= t.since + faults::patience(&t.fault) {
            (Phase::Down, None)
        } else if process.0 == Phase::Starting {
            process
        } else {
            (Phase::Reconnecting, None)
        }
    }

    /// The ways out, as the window shows them.
    pub fn outputs(&self, chosen: Output, sound: Option<&Sound>, heard: &Heard) -> Outputs {
        let none = Sound::default();
        let s = sound.unwrap_or(&none);
        let there = match chosen {
            Output::VbCable => &s.cable_microphone,
            Output::UsbMic => &s.usb_microphone,
        };
        Outputs {
            chosen,
            cable: s.cable.clone(),
            usb: s.usb.clone(),
            microphone: heard.microphone.clone().or_else(|| there.clone()),
            shared: heard.shared.clone(),
            cable_bundled: super::setup::cable_is_here(),
            setup: self.setup.clone(),
        }
    }

    // --- who listens -----------------------------------------------------

    /// Our window looks at the level or records a mic check. `on` holds for
    /// [`LISTEN_LEASE`].
    pub fn listen(&mut self, b: &mut impl Backend, on: bool, now: Instant) {
        let was = self.listening.is_some();
        self.listening = on.then(|| now + LISTEN_LEASE);
        if was != on {
            b.listen(on);
        }
    }

    /// The programs that use HushMic, and since when what they hear is
    /// theirs: sound that flowed before (for our own window, or for the one
    /// that has just gone) nobody of them heard. `ms` is the meter's clock.
    pub fn using(&mut self, heard: &Heard, mark: &mut UseMark, ms: u64) -> Vec<AppRef> {
        let using = apps::of_users(&heard.using);
        let began = if self.flowed { 0 } else { u64::MAX };
        mark.observe(ms, !using.is_empty(), self.flowed, None, began);
        self.flowed = heard.mic.is_some();
        using
    }

    /// The programs that record the microphone itself, past HushMic, once
    /// they did for a moment.
    pub fn direct(&mut self, cfg: &Config, heard: &Heard, now: Instant) -> Vec<DirectUse> {
        if !cfg.enabled {
            self.direct = DirectWatch::default();
            return Vec::new();
        }
        let seen = apps::of_users(&heard.direct)
            .into_iter()
            .map(|app| DirectUse {
                app,
                follows_default: false,
            })
            .collect();
        let hidden = |id: &str| cfg.hidden_notices.iter().any(|h| h.app == id);
        self.direct.settle(seen, &hidden, now)
    }

    // --- a way out is set up ---------------------------------------------

    /// A setup or a removal begins. Err: why not.
    pub fn setup_begins(
        &mut self,
        b: &mut impl Backend,
        cfg: &Config,
        job: Job,
        output: Output,
    ) -> Result<(), String> {
        if let Setup::Running { job, output } = self.setup {
            let output = output.as_str();
            return Err(match job {
                Job::Install => format!("the setup of {output} still runs"),
                Job::Remove => format!("{output} is still being removed"),
            });
        }
        // Windows takes no driver away while its device is in use, and we
        // are the one who uses it. Whatever the user changes meanwhile must
        // not bring the sound process back.
        if job == Job::Remove {
            self.away = Some(output);
            self.held = cfg.output == output;
            b.keep_off(self.away);
            if self.held {
                b.disable();
            }
        }
        self.setup = Setup::Running { job, output };
        Ok(())
    }

    /// It ended. The loop looks at the devices again and gives the next turn
    /// [`Beat::Again`].
    pub fn setup_ended(&mut self, b: &mut impl Backend, done: &Done) {
        (self.away, self.held) = (None, false);
        b.keep_off(None);
        self.removed = match (done.job, done.result) {
            (Job::Remove, Ok(())) => Some(done.output),
            _ => self.removed.filter(|o| *o != done.output),
        };
        self.setup = match done.result {
            Ok(()) => Setup::None,
            Err(why) => Setup::Failed {
                job: done.job,
                output: done.output,
                why,
            },
        };
    }

    /// A job that did not work is none to speak of once the way out stands
    /// as it should all the same.
    fn settle(&mut self, sound: &Sound) {
        let there = |o: Output| matches!(faults::installed(o, sound), Installed::Yes { .. });
        let gone = |o: Output| *faults::installed(o, sound) == Installed::No;
        let settled = match self.setup {
            Setup::Failed { job, output, .. } => match job {
                Job::Install => there(output),
                Job::Remove => gone(output),
            },
            Setup::None | Setup::Running { .. } => false,
        };
        if settled {
            self.setup = Setup::None;
        }
        self.removed = self.removed.filter(|o| !there(*o));
    }

    pub fn setup(&self) -> &Setup {
        &self.setup
    }

    /// The next moment at which something changes by itself.
    fn next(&self, b: &mut impl Backend, now: Instant) -> Option<Instant> {
        let trouble = self.trouble.iter().flat_map(|t| {
            let patience = faults::patience(&t.fault);
            let down = t.since + patience;
            let told = (!t.told).then_some(t.this + patience + TELL_AFTER);
            std::iter::once(down).chain(told)
        });
        trouble
            .chain(self.listening)
            .chain(self.recovery.decides_at())
            .chain(self.direct.decides_after(now))
            .chain(self.back.map(|t| t + DIRECT_AFTER))
            .chain(if b.is_running() { b.hung_at() } else { None })
            .filter(|at| *at > now)
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::HiddenNotice;
    use hushmic_live::proto::{Device, SetupFault, User};

    const TICK: Duration = Duration::from_secs(5);
    const MOMENT: Duration = Duration::from_millis(100);

    /// A backend that does as the test says, and what was asked of it.
    #[derive(Default)]
    struct Fake {
        sound: Option<Sound>,
        heard: Heard,
        /// Since when it runs.
        started: Option<Instant>,
        now: Option<Instant>,
        starts: u32,
        killed: u32,
        retried: u32,
        asked: u32,
        away: Option<Output>,
        refuses: Option<String>,
        hung_at: Option<Instant>,
        last_sound: u64,
        muted: bool,
        fallback: bool,
        listens: bool,
        active: Option<String>,
        in_use: Option<String>,
    }

    impl Backend for Fake {
        fn sound(&self) -> Option<&Sound> {
            self.sound.as_ref()
        }
        fn heard(&self) -> &Heard {
            &self.heard
        }
        fn is_running(&mut self) -> bool {
            self.started.is_some()
        }
        fn ran(&self) -> Option<Duration> {
            Some(self.now? - self.started?)
        }
        fn hung_at(&self) -> Option<Instant> {
            self.hung_at
        }
        fn ask(&mut self) {
            self.asked += 1;
        }
        fn keep_off(&mut self, way: Option<Output>) {
            self.away = way;
        }
        fn woke(&mut self) {
            self.hung_at = self.hung_at.and(self.now).map(|now| now + TICK);
        }
        fn last_sound(&mut self) -> Option<u64> {
            Some(self.last_sound)
        }
        fn is_muted(&self) -> bool {
            self.muted
        }
        fn active_mic(&self) -> Option<&str> {
            self.active.as_deref()
        }
        fn in_use(&self) -> Option<&str> {
            self.in_use.as_deref()
        }
        fn label(&self, _: &Config, device: &str) -> String {
            device.to_uppercase()
        }
        fn enable(&mut self, cfg: &Config) -> io::Result<()> {
            if self.away == Some(cfg.output) {
                self.disable();
                return Ok(());
            }
            if let Some(e) = self.refuses.clone() {
                self.disable();
                self.heard.fault = Some(Fault::Engine { detail: e.clone() });
                return Err(io::Error::other(e));
            }
            self.choose(cfg);
            if self.started.is_none() {
                self.started = self.now;
                self.starts += 1;
                self.heard = Heard::default();
            }
            Ok(())
        }
        fn disable(&mut self) {
            (self.started, self.hung_at) = (None, None);
            (self.active, self.in_use) = (None, None);
            self.heard = Heard::default();
        }
        fn kill(&mut self) {
            self.killed += 1;
            self.disable();
        }
        fn set_mic_fallback(&mut self, on: bool) {
            self.fallback = on;
        }
        fn listen(&mut self, on: bool) {
            self.listens = on;
        }
        fn retry(&mut self) {
            self.retried += 1;
        }
    }

    impl Fake {
        /// As [`Live`] does.
        fn choose(&mut self, cfg: &Config) {
            let sound = self.sound.clone().unwrap_or_default();
            let there = |m: &String| !self.fallback && has(&sound, m);
            self.active = cfg.mic.clone().filter(there);
            self.in_use = None;
            if self.active.is_none() {
                self.in_use = super::super::live::follow(&sound, None).map(str::to_string);
            }
        }
    }

    /// The main loop around the keeper, as far as the keeper sees it.
    struct World {
        b: Fake,
        k: Keeper,
        lifecycle: Lifecycle,
        why: Start,
        gate: FailureGate,
        generation: u64,
        window: bool,
        cfg: Config,
        now: Instant,
    }

    fn sound(mics: &[&str], default: &str) -> Sound {
        let version = || "3.5.2.0".to_string();
        Sound {
            service: true,
            allowed: true,
            microphones: mics
                .iter()
                .map(|id| Device {
                    id: id.to_string(),
                    ..Device::default()
                })
                .collect(),
            default: (!default.is_empty()).then(|| default.to_string()),
            cable: Installed::Yes { version: version() },
            usb: Installed::Yes { version: version() },
            ..Sound::default()
        }
    }

    fn zoom() -> Vec<User> {
        vec![User {
            pid: 7,
            id: "zoom".into(),
            name: Some("Zoom".into()),
        }]
    }

    impl World {
        fn new() -> World {
            crate::i18n::pin_english();
            let now = Instant::now();
            World {
                b: Fake {
                    sound: Some(sound(&["usb", "array"], "array")),
                    now: Some(now),
                    ..Fake::default()
                },
                k: Keeper::new(),
                lifecycle: Lifecycle::since(0),
                why: Start::Launch,
                gate: FailureGate::new(),
                generation: 0,
                window: false,
                cfg: Config {
                    mic: None,
                    output: Output::VbCable,
                    ..Config::default()
                },
                now,
            }
        }

        /// On, and the process said it is ready.
        fn running() -> World {
            let mut w = World::new();
            w.b.enable(&w.cfg).unwrap();
            w.turn(Beat::Other);
            w.ready();
            assert_eq!(w.turn(Beat::Other), []);
            assert_eq!(w.phase(), Phase::Ready);
            w
        }

        fn ready(&mut self) {
            self.b.heard.microphone = Some("CABLE Output".into());
        }

        /// A turn as the main loop makes it: after a sleep it is one for
        /// [`Beat::Again`].
        fn turn(&mut self, beat: Beat) -> Vec<Tell> {
            self.b.now = Some(self.now);
            let slept = self.k.slept(&mut self.b, self.now);
            let beat = if slept.is_some() { Beat::Again } else { beat };
            let mut l = Loop {
                cfg: &self.cfg,
                now: self.now,
                generation: self.generation,
                window: self.window,
                lifecycle: &mut self.lifecycle,
                why: &mut self.why,
                gate: &mut self.gate,
            };
            let tells = self.k.turn(&mut self.b, &mut l, beat);
            self.generation = u64::from(self.b.starts);
            let running = self.b.is_running();
            self.lifecycle
                .note(self.generation, running, &mut self.why, self.now);
            tells
        }

        fn later(&mut self, time: Duration, beat: Beat) -> Vec<Tell> {
            self.now += time;
            self.turn(beat)
        }

        /// Ticks for that long. What was told.
        fn ticks(&mut self, time: Duration) -> Vec<Tell> {
            let end = self.now + time;
            let mut all = Vec::new();
            while self.now < end {
                all.extend(self.later(TICK, Beat::Tick));
            }
            all
        }

        fn crash(&mut self) -> Vec<Tell> {
            self.b.disable();
            self.later(MOMENT, Beat::Ended)
        }

        fn phase(&mut self) -> Phase {
            let up = self.b.heard.microphone.is_some();
            let running = self.b.is_running();
            let process = self.lifecycle.phase(
                self.cfg.enabled,
                running,
                self.generation,
                Some(up),
                self.now,
            );
            self.k.phase(process, self.now).0
        }

        fn fault(&mut self, f: Fault) {
            self.b.heard.fault = Some(f);
        }

        fn mic(&mut self, id: &str) {
            self.cfg.mic = Some(id.into());
            self.b.enable(&self.cfg).unwrap();
        }
    }

    /// The user turns something while Windows takes the driver away.
    #[test]
    fn no_change_brings_back_what_is_being_taken_away() {
        for on_at_first in [true, false] {
            let mut w = World::running();
            if !on_at_first {
                w.cfg.enabled = false;
                w.b.disable();
                w.later(MOMENT, Beat::Other);
            }
            let cable = Output::VbCable;
            w.k.setup_begins(&mut w.b, &w.cfg, Job::Remove, cable)
                .unwrap();
            // What the loop does for a mode, a microphone, a model.
            w.cfg.enabled = true;
            w.b.enable(&w.cfg).unwrap();
            assert_eq!(w.later(MOMENT, Beat::Tick), []);
            assert!(!w.b.is_running());
            assert_eq!(w.phase(), Phase::Reconnecting);
            // The other way out may be used meanwhile, and is looked after.
            w.cfg.output = Output::UsbMic;
            w.b.enable(&w.cfg).unwrap();
            w.later(MOMENT, Beat::Other);
            assert!(w.b.is_running());
            w.crash();
            assert!(w.b.is_running());
            w.cfg.output = cable;
            w.b.enable(&w.cfg).unwrap();
            assert_eq!(w.later(MOMENT, Beat::Tick), []);
            assert!(!w.b.is_running());
            assert_eq!(w.phase(), Phase::Reconnecting);
            // It did not go: everything goes on as before.
            let failed = Done {
                job: Job::Remove,
                output: cable,
                result: Err(SetupFault::Failed),
            };
            w.k.setup_ended(&mut w.b, &failed);
            w.later(MOMENT, Beat::Again);
            assert!(w.b.is_running());
        }
    }

    /// While there is no order for it, nobody else notices that it hangs.
    #[test]
    fn it_is_asked_at_every_tick() {
        let mut w = World::running();
        w.b.asked = 0;
        w.ticks(TICK * 3);
        assert_eq!(w.b.asked, 3);
        w.later(MOMENT, Beat::Other);
        assert_eq!(w.b.asked, 3);
    }

    /// VB-CABLE is missing for a while; its setup then restarts Windows'
    /// sound, which takes some seconds.
    #[test]
    fn another_fault_gets_its_own_time() {
        let mut w = World::running();
        w.b.sound.as_mut().unwrap().cable = Installed::No;
        assert_eq!(problems(&w.ticks(TICK * 6)), [Problem::Failure]);
        w.b.sound.as_mut().unwrap().service = false;
        assert_eq!(w.later(MOMENT, Beat::Other), []);
        assert_eq!(w.later(Duration::from_secs(4), Beat::Other), []);
        // It worked at no time since.
        assert_eq!(w.phase(), Phase::Down);
        assert_eq!(problems(&w.ticks(TICK * 4)), [Problem::Failure]);
    }

    /// Nothing ran before the first setup, so nothing runs "again" after
    /// it: no such notification, and no word for the window.
    #[test]
    fn what_works_for_the_first_time_is_no_recovery() {
        let setup = |w: &mut World| {
            w.b.sound.as_mut().unwrap().cable = Installed::No;
            w.b.heard.microphone = None;
            assert_eq!(problems(&w.ticks(TICK * 6)), [Problem::Failure]);
            assert_eq!(w.phase(), Phase::Down);
            w.b.sound = Some(sound(&["array"], "array"));
            let mut told = w.later(MOMENT, Beat::Again);
            let coming = w.phase();
            w.ready();
            told.extend(w.ticks(TICK * 4));
            assert_eq!(w.phase(), Phase::Ready);
            (coming, told, w.gate.recoveries())
        };
        let mut w = World::new();
        w.b.enable(&w.cfg).unwrap();
        assert_eq!(setup(&mut w), (Phase::Starting, vec![Tell::Over], 0));
        // From now on it can.
        let (coming, told, recoveries) = setup(&mut w);
        assert_eq!((coming, recoveries), (Phase::Reconnecting, 1));
        assert_eq!(problems(&told), [Problem::Recovered]);
        // Nothing was wrong: nothing is over.
        let mut w = World::new();
        w.b.enable(&w.cfg).unwrap();
        w.ready();
        assert_eq!(w.ticks(TICK), []);
    }

    /// "Your apps hear you again" is not for somebody who is muted.
    #[test]
    fn a_recovery_does_not_unmute_in_words() {
        for (muted, says) in [
            (false, "Your apps hear you again."),
            (true, "You’re still muted."),
        ] {
            let mut w = World::running();
            w.b.muted = muted;
            w.b.sound.as_mut().unwrap().cable = Installed::No;
            assert_eq!(problems(&w.ticks(TICK * 6)), [Problem::Failure]);
            w.b.sound = Some(sound(&["array"], "array"));
            let told = w.later(MOMENT, Beat::Again);
            let told = told.into_iter().chain(w.ticks(TICK * 4));
            let bodies: Vec<String> = told
                .filter_map(|t| match t {
                    Tell::Problem {
                        problem: Problem::Recovered,
                        body,
                        ..
                    } => Some(body),
                    _ => None,
                })
                .collect();
            assert_eq!(bodies, [says], "muted: {muted}");
        }
    }

    /// The other way out needs its driver first. The program in the call
    /// still records the first one once that is there: it does not hear the
    /// user "again".
    #[test]
    fn another_way_out_is_no_recovery() {
        let mut w = World::running();
        w.cfg.output = Output::UsbMic;
        w.b.sound.as_mut().unwrap().usb = Installed::No;
        w.b.heard.microphone = None;
        assert_eq!(problems(&w.ticks(TICK * 6)), [Problem::Failure]);
        w.b.sound.as_mut().unwrap().usb = Installed::Yes {
            version: "0.9.8.1".into(),
        };
        let mut told = w.later(MOMENT, Beat::Again);
        w.ready();
        told.extend(w.ticks(TICK * 4));
        assert_eq!(w.phase(), Phase::Ready);
        assert_eq!((told, w.gate.recoveries()), (vec![Tell::Over], 0));
    }

    /// Nor does it know of the new microphone: that is said once it is there.
    #[test]
    fn who_was_on_the_other_way_out_is_named_once_the_new_one_is_installed() {
        let lost = |tells: &[Tell]| {
            let lost = tells.iter().find_map(|t| match t {
                Tell::Lost { title, .. } => Some(title.replace(['\u{2068}', '\u{2069}'], "")),
                _ => None,
            });
            lost.map(|title| (title, body(tells)))
        };
        let change = |w: &mut World| {
            w.cfg.output = Output::UsbMic;
            w.b.sound.as_mut().unwrap().usb = Installed::No;
            w.b.heard.microphone = None;
            let programs = apps::of_users(&zoom());
            w.k.moved(programs, Output::VbCable, Output::UsbMic);
        };
        let installed = |w: &mut World| {
            w.b.sound.as_mut().unwrap().usb = Installed::Yes {
                version: "0.9.8.1".into(),
            };
            let mut told = w.later(MOMENT, Beat::Again);
            w.b.heard.microphone = Some("Microphone (HushMic)".into());
            told.extend(w.later(MOMENT, Beat::Other));
            told
        };
        let mut w = World::running();
        change(&mut w);
        assert_eq!(lost(&w.ticks(PROVEN)), None, "not there yet");
        assert_eq!(lost(&installed(&mut w)), None, "it may come by itself");
        assert_eq!(
            lost(&w.later(DIRECT_AFTER, Beat::Other)),
            Some((
                "Choose Microphone (HushMic) in your apps".to_string(),
                "Zoom hears nothing from you until then.".to_string()
            ))
        );
        assert_eq!(lost(&w.ticks(PROVEN)), None, "once");

        // The user chose it in the program meanwhile.
        let mut w = World::running();
        change(&mut w);
        installed(&mut w);
        w.b.heard.using = zoom();
        assert_eq!(lost(&w.ticks(PROVEN)), None);

        // The user went back.
        let mut w = World::running();
        change(&mut w);
        w.cfg.output = Output::VbCable;
        w.ready();
        assert_eq!(lost(&w.ticks(PROVEN)), None);
        w.cfg.output = Output::UsbMic;
        installed(&mut w);
        assert_eq!(lost(&w.ticks(PROVEN)), None);
    }

    /// The first process ends before anybody could record HushMic.
    #[test]
    fn one_that_never_worked_does_not_come_back() {
        let mut w = World::new();
        w.b.enable(&w.cfg).unwrap();
        w.later(MOMENT, Beat::Other);
        w.crash();
        assert!(w.b.is_running());
        assert_eq!(w.phase(), Phase::Starting);
        w.ready();
        w.later(MOMENT, Beat::Other);
        w.ticks(PROVEN);
        w.crash();
        assert_eq!(w.phase(), Phase::Reconnecting);
    }

    /// The model's file is gone: `status` and the window say so, before they
    /// speak of the cable.
    #[test]
    fn a_start_that_fails_is_a_fault() {
        let mut w = World::new();
        w.b.sound.as_mut().unwrap().cable = Installed::No;
        w.b.refuses = Some("no model".into());
        assert!(w.b.enable(&w.cfg).is_err());
        // Each try says it, and it is told once.
        let told = w.ticks(TICK * 6);
        assert_eq!(problems(&told), [Problem::Failure]);
        assert!(body(&told).contains("Installing HushMic again may help"));
        let detail = "no model".to_string();
        assert_eq!(w.k.fault(), Some(&Fault::Engine { detail }));
        assert_eq!(w.phase(), Phase::Down);
        w.b.refuses = None;
        w.b.sound = Some(sound(&["array"], "array"));
        w.later(MOMENT, Beat::Again);
        assert!(w.b.is_running());
        w.ready();
        w.later(MOMENT, Beat::Other);
        assert_eq!(w.k.fault(), None);
        assert_eq!(w.phase(), Phase::Ready);
    }

    const NIGHT: Duration = Duration::from_secs(8 * 3600);

    /// The lid is closed in a call, and opened the next morning.
    #[test]
    fn a_night_is_not_the_time_something_was_wrong_for() {
        let mut w = World::running();
        w.mic("usb");
        w.b.heard.using = zoom();
        assert_eq!(w.ticks(TICK * 4), []);
        assert_eq!(w.b.retried, 0);
        // The devices go first, then the computer.
        w.b.sound = Some(sound(&["array"], "array"));
        w.fault(Fault::MicGone);
        assert_eq!(w.later(MOMENT, Beat::Other), []);
        assert_eq!(w.later(NIGHT, Beat::Other), []);
        assert_eq!(w.phase(), Phase::Reconnecting);
        assert_eq!(w.b.retried, 1);
        // The headset takes a second longer than Windows.
        w.b.sound = Some(sound(&["array", "usb"], "array"));
        w.b.heard.fault = None;
        assert_eq!(w.later(MOMENT * 10, Beat::Other), []);
        assert_eq!(w.phase(), Phase::Ready);
        assert_eq!(w.ticks(TICK * 3), []);
        assert_eq!(w.b.retried, 1, "once");
        assert_eq!(w.b.active.as_deref(), Some("usb"));
        // One that is really gone gives way as at any other time.
        w.b.sound = Some(sound(&["array"], "array"));
        assert_eq!(w.later(NIGHT, Beat::Other), []);
        assert_eq!(problems(&w.ticks(TICK * 2)), [Problem::MicFallback]);
    }

    /// It was asked something, and slept before it could answer.
    #[test]
    fn a_process_that_slept_as_well_does_not_hang() {
        let mut w = World::running();
        w.b.hung_at = Some(w.now + TICK);
        assert_eq!(w.later(NIGHT, Beat::Tick), []);
        assert_eq!((w.b.killed, w.b.starts), (0, 1));
        // This one does: it has the time it always has.
        assert_eq!(w.later(TICK - MOMENT, Beat::Other), []);
        assert_eq!(w.b.killed, 0);
        assert_eq!(w.later(MOMENT, Beat::Other), [Tell::Interrupted]);
        assert_eq!((w.b.killed, w.b.starts), (1, 2));
    }

    fn problems(tells: &[Tell]) -> Vec<Problem> {
        tells
            .iter()
            .filter_map(|t| match t {
                Tell::Problem { problem, .. } => Some(*problem),
                _ => None,
            })
            .collect()
    }

    fn body(tells: &[Tell]) -> String {
        tells
            .iter()
            .find_map(|t| match t {
                Tell::Problem { body, .. } | Tell::Moved(body) | Tell::Lost { body, .. } => {
                    Some(body.clone())
                }
                Tell::Interrupted | Tell::Over => None,
            })
            .unwrap_or_default()
            .replace(['\u{2068}', '\u{2069}'], "")
    }

    #[test]
    fn it_starts_and_is_ready_once_programs_can_record_it() {
        let mut w = World::new();
        w.b.enable(&w.cfg).unwrap();
        w.turn(Beat::Other);
        assert_eq!(w.phase(), Phase::Starting);
        w.ready();
        assert_eq!(w.later(MOMENT, Beat::Other), []);
        assert_eq!(w.phase(), Phase::Ready);
        // Another way out: its name comes in a moment.
        w.b.heard.microphone = None;
        w.later(MOMENT, Beat::Other);
        assert_eq!(w.phase(), Phase::Reconnecting);
    }

    #[test]
    fn one_that_never_gets_ready_is_down() {
        let mut w = World::new();
        w.b.enable(&w.cfg).unwrap();
        w.turn(Beat::Other);
        w.later(START_LIMIT, Beat::Tick);
        assert_eq!(w.phase(), Phase::Down);
    }

    #[test]
    fn a_crash_is_mended_at_once_and_a_row_of_them_is_told() {
        let mut w = World::running();
        w.ticks(PROVEN);
        assert_eq!(w.crash(), [Tell::Interrupted]);
        assert_eq!(w.b.starts, 2, "no wait");
        assert_eq!(w.phase(), Phase::Reconnecting);
        w.ready();
        w.later(MOMENT, Beat::Other);
        assert_eq!(w.phase(), Phase::Ready);

        // Again and again: the pauses grow, and it is said once.
        w.crash();
        assert_eq!(w.b.starts, 2, "the next one waits for a tick");
        let mut told = Vec::new();
        for pause in [1, 3, 7] {
            told.extend(w.ticks(TICK * (pause - 1)));
            assert!(!w.b.is_running(), "after {pause} ticks");
            told.extend(w.ticks(TICK));
            assert!(w.b.is_running(), "after {pause} ticks");
            w.ready();
            told.extend(w.crash());
        }
        assert_eq!(problems(&told), [Problem::Flapping]);
        // It stays up: that is said, too.
        while !w.b.is_running() {
            assert_eq!(problems(&w.ticks(TICK)), []);
        }
        w.ready();
        let told = w.ticks(PROVEN * 2);
        assert_eq!(problems(&told), [Problem::Recovered]);
        assert!(body(&told).contains("hear you again"));
        // And the next crash is one of its own.
        let starts = w.b.starts;
        w.crash();
        assert_eq!(w.b.starts, starts + 1);
    }

    #[test]
    fn one_that_cannot_start_says_why_and_is_tried_again() {
        let mut w = World::running();
        w.b.refuses = Some("model file not found".into());
        let told = w.crash();
        assert_eq!(problems(&told), [Problem::Failure]);
        // The error itself is for the log and the diagnostics.
        assert!(body(&told).contains("Installing HushMic again may help"));
        assert_eq!(w.phase(), Phase::Down);
        assert_eq!(w.lifecycle.error(), Some("model file not found"));
        let told = w.ticks(TICK * 20);
        assert_eq!(problems(&told), [], "said once");
        w.b.refuses = None;
        // The user does not want to wait for the next try.
        w.later(MOMENT, Beat::Again);
        assert!(w.b.is_running());
        w.ready();
        assert_eq!(problems(&w.ticks(PROVEN)), [Problem::Recovered]);
        assert_eq!(w.lifecycle.error(), None);
    }

    #[test]
    fn one_that_hangs_is_ended_and_replaced() {
        let mut w = World::running();
        w.ticks(PROVEN);
        let at = w.now + Duration::from_secs(3);
        w.b.hung_at = Some(at);
        w.turn(Beat::Other);
        assert_eq!(w.k.due(), Some(at));
        w.later(Duration::from_secs(2), Beat::Other);
        assert_eq!(w.b.killed, 0);
        w.later(Duration::from_secs(1), Beat::Other);
        assert_eq!((w.b.killed, w.b.starts), (1, 2));
    }

    #[test]
    fn an_engine_that_stands_still_while_somebody_listens_is_replaced() {
        let mut w = World::running();
        // Nobody listens; then somebody does, and it goes on.
        w.ticks(TICK * 10);
        w.b.heard.using = zoom();
        w.b.heard.mic = Some("array".into());
        for _ in 0..10 {
            w.b.last_sound += 5000;
            w.ticks(TICK);
        }
        assert_eq!(w.b.killed, 0);
        // A fault is another story.
        w.fault(Fault::MicBusy { by: None });
        w.ticks(TICK * 10);
        assert_eq!(w.b.killed, 0);
        w.b.heard.fault = None;
        // The loop's other turns do not count.
        for _ in 0..20 {
            w.later(MOMENT, Beat::Other);
        }
        assert_eq!(w.b.killed, 0);
        w.ticks(TICK * 4);
        assert_eq!((w.b.killed, w.b.starts), (1, 2));
    }

    #[test]
    fn what_needs_the_user_is_down_at_once_and_told_once() {
        let mut w = World::running();
        w.b.sound.as_mut().unwrap().cable = Installed::No;
        assert_eq!(w.later(MOMENT, Beat::Other), []);
        assert_eq!(w.phase(), Phase::Down);
        assert_eq!(w.k.fault(), Some(&Fault::CableMissing));
        let due = w.k.due().unwrap();
        assert_eq!(due, w.now + TELL_AFTER);
        w.now = due;
        let told = w.turn(Beat::Other);
        assert_eq!(problems(&told), [Problem::Failure]);
        assert!(body(&told).starts_with("VB-CABLE isn"), "{}", body(&told));
        assert_eq!(w.ticks(TICK * 20), []);
        // Another fault is news.
        w.b.sound.as_mut().unwrap().cable = Installed::Old {
            version: "3.3.1.7".into(),
        };
        let told = w.ticks(TICK * 3);
        assert!(body(&told).contains("3.3.1.7"), "{told:?}");

        // It is there: a moment until the process uses it.
        w.b.heard.microphone = None;
        w.b.sound = Some(sound(&["array"], "array"));
        w.later(MOMENT, Beat::Other);
        assert_eq!((w.phase(), w.k.fault()), (Phase::Reconnecting, None));
        w.ready();
        let told = w.later(MOMENT, Beat::Other);
        assert_eq!(w.phase(), Phase::Ready);
        assert_eq!(problems(&told), [Problem::Recovered]);
        assert_eq!(w.gate.recoveries(), 1);
    }

    /// The process says that the driver is missing until it has looked again:
    /// the window would show for a moment that it does not start.
    #[test]
    fn what_was_said_before_the_way_out_was_installed_is_old() {
        for (way, missing) in [
            (Output::VbCable, Fault::CableMissing),
            (Output::UsbMic, Fault::UsbMissing),
        ] {
            let mut w = World::new();
            (w.window, w.cfg.output) = (true, way);
            let there = |w: &mut World, there: Installed| {
                let sound = w.b.sound.as_mut().unwrap();
                (sound.cable, sound.usb) = (there.clone(), there);
            };
            there(&mut w, Installed::No);
            w.b.enable(&w.cfg).unwrap();
            w.fault(missing.clone());
            w.ticks(TICK * 4);
            assert_eq!((w.phase(), w.k.fault()), (Phase::Down, Some(&missing)));

            let version = "1.0".to_string();
            there(&mut w, Installed::Yes { version });
            assert_eq!(w.later(MOMENT, Beat::Again), []);
            assert_eq!((w.phase(), w.k.fault()), (Phase::Starting, None));
            // It never finds it.
            assert_eq!(w.later(START_LIMIT, Beat::Tick), []);
            assert_eq!((w.phase(), w.k.fault()), (Phase::Down, Some(&missing)));

            // It does, and later it is the first to know that it has gone.
            w.b.heard.fault = None;
            w.ready();
            w.later(MOMENT, Beat::Other);
            assert_eq!((w.phase(), w.k.fault()), (Phase::Ready, None));
            w.ticks(TICK);
            w.fault(missing.clone());
            w.later(MOMENT, Beat::Other);
            assert_eq!((w.phase(), w.k.fault()), (Phase::Down, Some(&missing)));
        }
    }

    /// The first start: its window says what is missing and opens the page to
    /// get it from.
    #[test]
    fn what_the_window_asks_for_is_told_once_it_is_closed() {
        let first = |way: Output, there: Installed| {
            let mut w = World::new();
            (w.window, w.cfg.output) = (true, way);
            let sound = w.b.sound.as_mut().unwrap();
            (sound.cable, sound.usb) = (there.clone(), there);
            w.b.enable(&w.cfg).unwrap();
            let told = problems(&w.ticks(TICK * 20));
            (w, told)
        };
        for way in [Output::VbCable, Output::UsbMic] {
            let (mut w, told) = first(way, Installed::No);
            assert_eq!((told, w.phase()), (vec![], Phase::Down), "{way:?}");
            w.window = false;
            assert_eq!(problems(&w.turn(Beat::Other)), [Problem::Failure]);
            assert_eq!(w.ticks(TICK * 20), []);
            // What else there is to do is news.
            let (_, told) = first(way, Installed::Restart);
            assert_eq!(told, [Problem::Failure], "{way:?}");
        }
        // And so is one that has gone.
        let mut w = World::running();
        w.window = true;
        w.b.sound.as_mut().unwrap().cable = Installed::No;
        assert_eq!(problems(&w.ticks(TICK * 6)), [Problem::Failure]);
    }

    #[test]
    fn what_passes_by_itself_gets_its_time() {
        let mut w = World::running();
        w.fault(Fault::MicBusy {
            by: Some("Teams".into()),
        });
        w.b.heard.using = zoom();
        w.later(MOMENT, Beat::Other);
        assert_eq!(w.phase(), Phase::Reconnecting);
        w.later(Duration::from_secs(3), Beat::Other);
        w.b.heard.fault = None;
        assert_eq!(w.later(MOMENT, Beat::Other), []);
        assert_eq!(w.phase(), Phase::Ready);

        w.fault(Fault::MicBusy {
            by: Some("Teams".into()),
        });
        w.later(MOMENT, Beat::Other);
        w.later(Duration::from_secs(4), Beat::Other);
        assert_eq!(w.phase(), Phase::Down);
        let told = w.ticks(TICK * 2);
        let title = told.iter().find_map(|t| match t {
            Tell::Problem { title, .. } => Some(title.replace(['\u{2068}', '\u{2069}'], "")),
            _ => None,
        });
        assert_eq!(
            title.as_deref(),
            Some("Teams has taken your microphone for itself")
        );
        // "Try again" gives it its time again.
        w.later(MOMENT, Beat::Again);
        assert_eq!((w.phase(), w.b.retried), (Phase::Reconnecting, 1));
    }

    #[test]
    fn a_computer_without_a_microphone_is_told_only_when_one_is_wanted() {
        let mut w = World::running();
        w.b.sound = Some(sound(&[], ""));
        assert_eq!(w.ticks(TICK * 10), []);
        assert_eq!(w.phase(), Phase::Down);
        assert_eq!(w.k.fault(), Some(&Fault::MicGone));
        w.b.heard.using = zoom();
        let told = w.later(MOMENT, Beat::Other);
        assert_eq!(problems(&told), [Problem::Failure]);
    }

    #[test]
    fn a_chosen_microphone_that_goes_has_a_stand_in_until_it_is_back() {
        let mut w = World::running();
        w.mic("usb");
        w.later(MOMENT, Beat::Other);
        // A plug that wiggles.
        w.b.sound = Some(sound(&["array"], "array"));
        w.later(MOMENT, Beat::Other);
        w.b.sound = Some(sound(&["array", "usb"], "array"));
        assert_eq!(w.later(Duration::from_secs(1), Beat::Other), []);
        assert_eq!(w.b.active.as_deref(), Some("usb"));

        w.b.sound = Some(sound(&["array"], "array"));
        w.later(MOMENT, Beat::Other);
        // The service is away in between: not a word about the microphone.
        let known = w.b.sound.clone().unwrap();
        w.b.sound.as_mut().unwrap().service = false;
        w.later(MOMENT, Beat::Other);
        w.b.sound = Some(known);
        w.later(MOMENT, Beat::Other);
        let due = w.k.due().expect("a decision to come");
        w.now = due;
        let told = w.turn(Beat::Other);
        assert_eq!(told[0], Tell::Interrupted);
        assert_eq!(problems(&told), [Problem::MicFallback]);
        assert_eq!(
            body(&told),
            "USB was disconnected. HushMic uses ARRAY for now."
        );
        assert_eq!(w.b.in_use.as_deref(), Some("array"));
        assert_eq!(w.b.starts, 1, "in place");

        w.b.sound = Some(sound(&["array", "usb"], "array"));
        assert_eq!(w.later(MOMENT, Beat::Other), [], "not at once again");
        let told = w.ticks(Duration::from_secs(60));
        assert_eq!(problems(&told), [Problem::MicBack]);
        assert_eq!(
            body(&told),
            "USB is back. HushMic switched back to it from ARRAY."
        );
        assert_eq!(w.b.active.as_deref(), Some("usb"));

        // Windows makes it the default again as soon as it is back. That is
        // one piece of news, not two.
        w.later(Duration::from_secs(60), Beat::Other);
        w.b.sound = Some(sound(&["array"], "array"));
        let told = w.ticks(TICK * 2);
        assert_eq!(problems(&told), [Problem::MicFallback]);
        w.b.heard.using = zoom();
        w.b.sound = Some(sound(&["array", "usb"], "usb"));
        let told = w.ticks(TICK * 3);
        assert_eq!(problems(&told), [Problem::MicBack]);
        assert_eq!(
            body(&told),
            "USB is back. HushMic switched back to it from ARRAY."
        );
        assert!(
            !told.iter().any(|t| matches!(t, Tell::Moved(_))),
            "{told:?}"
        );
    }

    #[test]
    fn without_a_stand_in_the_missing_microphone_is_the_news() {
        let mut w = World::running();
        w.mic("usb");
        w.b.heard.using = zoom();
        w.b.sound = Some(sound(&[], ""));
        let told = w.ticks(TICK * 4);
        assert_eq!(problems(&told), [Problem::Failure]);
        assert_eq!(w.k.fault(), Some(&Fault::MicGone));
    }

    #[test]
    fn another_default_is_told_while_a_program_uses_hushmic() {
        let mut w = World::running();
        let to = |w: &mut World, mics: &[&str], default: &str| {
            w.b.sound = Some(sound(mics, default));
            w.b.choose(&w.cfg);
            w.later(MOMENT, Beat::Other)
        };
        assert_eq!(to(&mut w, &["usb", "array"], "usb"), [], "nobody listens");
        w.b.heard.using = zoom();
        w.later(MOMENT, Beat::Other);
        let told = to(&mut w, &["usb", "array"], "array");
        assert_eq!(
            body(&told),
            "HushMic now cleans ARRAY, the new default microphone (it was USB)."
        );
        let told = to(&mut w, &["usb"], "usb");
        assert_eq!(
            body(&told),
            "ARRAY was disconnected. HushMic uses USB for now."
        );
        assert_eq!(to(&mut w, &["usb"], "usb"), []);
    }

    #[test]
    fn our_window_is_believed_for_a_moment_only() {
        let mut w = World::running();
        w.k.listen(&mut w.b, true, w.now);
        assert!(w.b.listens);
        w.turn(Beat::Other);
        assert_eq!(w.k.due(), Some(w.now + LISTEN_LEASE));
        w.later(Duration::from_secs(1), Beat::Other);
        w.k.listen(&mut w.b, true, w.now);
        w.later(Duration::from_secs(2), Beat::Other);
        assert!(w.b.listens, "it said so again");
        w.later(Duration::from_secs(1), Beat::Other);
        assert!(!w.b.listens, "the window is gone");
        w.k.listen(&mut w.b, true, w.now);
        w.k.listen(&mut w.b, false, w.now);
        assert!(!w.b.listens);
    }

    #[test]
    fn off_nothing_runs_and_nothing_is_told_but_the_state_is_known() {
        let mut w = World::running();
        w.cfg.enabled = false;
        w.b.disable();
        w.b.sound.as_mut().unwrap().cable = Installed::No;
        assert_eq!(w.ticks(TICK * 20), []);
        assert_eq!((w.b.starts, w.phase()), (1, Phase::Off));
        assert_eq!(w.k.fault(), Some(&Fault::CableMissing));
        assert_eq!(w.later(MOMENT, Beat::Again), []);
        assert_eq!(w.b.starts, 1);
    }

    #[test]
    fn the_way_out_in_use_is_let_go_to_be_removed() {
        let mut w = World::running();
        let cable = Output::VbCable;
        w.k.setup_begins(&mut w.b, &w.cfg, Job::Remove, Output::UsbMic)
            .unwrap();
        assert!(w.b.is_running(), "the other one is not in its way");
        let again = w.k.setup_begins(&mut w.b, &w.cfg, Job::Install, cable);
        assert!(again.unwrap_err().contains("usb-mic"));
        let done = |job, output, result| Done {
            job,
            output,
            result,
        };
        w.k.setup_ended(&mut w.b, &done(Job::Remove, Output::UsbMic, Ok(())));

        w.k.setup_begins(&mut w.b, &w.cfg, Job::Remove, cable)
            .unwrap();
        assert!(!w.b.is_running());
        assert_eq!(w.ticks(TICK * 5), []);
        assert_eq!((w.b.starts, w.phase()), (1, Phase::Reconnecting));
        assert_eq!(w.k.fault(), None);
        w.k.setup_ended(&mut w.b, &done(Job::Remove, cable, Ok(())));
        w.b.sound.as_mut().unwrap().cable = Installed::No;
        w.later(MOMENT, Beat::Again);
        assert_eq!((w.b.starts, w.phase()), (2, Phase::Down));
        assert_eq!(w.ticks(TICK * 5), [], "that is what the user wanted");

        // Chosen again later, it is one that is not there like any other.
        for way in [Output::UsbMic, cable] {
            w.cfg.output = way;
            w.later(MOMENT, Beat::Other);
        }
        assert_eq!(problems(&w.ticks(TICK * 5)), [Problem::Failure]);
    }

    #[test]
    fn a_setup_is_shown_until_its_device_is_there() {
        let mut w = World::running();
        w.b.sound.as_mut().unwrap().cable = Installed::No;
        let (job, output) = (Job::Install, Output::VbCable);
        w.k.setup_begins(&mut w.b, &w.cfg, job, output).unwrap();
        assert_eq!(w.ticks(TICK * 5), [], "the user is on it");
        let outputs = |w: &World| w.k.outputs(output, w.b.sound.as_ref(), &w.b.heard);
        assert_eq!(outputs(&w).setup, Setup::Running { job, output });
        let why = SetupFault::Declined;
        let done = Done {
            job,
            output,
            result: Err(why),
        };
        w.k.setup_ended(&mut w.b, &done);
        w.later(MOMENT, Beat::Again);
        assert_eq!(outputs(&w).setup, Setup::Failed { job, output, why });
        // The user got it some other way.
        w.b.sound = Some(Sound {
            cable_microphone: Some("CABLE Output".into()),
            ..sound(&["array"], "array")
        });
        w.b.heard.microphone = None;
        w.later(MOMENT, Beat::Other);
        let o = outputs(&w);
        assert_eq!(o.setup, Setup::None);
        assert_eq!(o.microphone.as_deref(), Some("CABLE Output"));
    }

    /// The user said No, or it did not work: the driver is there as before,
    /// and that is just what is to be said.
    #[test]
    fn a_removal_that_failed_is_shown_until_it_is_gone() {
        let mut w = World::running();
        let (job, output) = (Job::Remove, Output::VbCable);
        w.k.setup_begins(&mut w.b, &w.cfg, job, output).unwrap();
        let again = w.k.setup_begins(&mut w.b, &w.cfg, job, output);
        assert_eq!(again.unwrap_err(), "vb-cable is still being removed");
        let why = SetupFault::Declined;
        let done = Done {
            job,
            output,
            result: Err(why),
        };
        w.k.setup_ended(&mut w.b, &done);
        w.later(MOMENT, Beat::Again);
        assert_eq!(*w.k.setup(), Setup::Failed { job, output, why });
        w.ready();
        w.ticks(TICK);
        assert_eq!(w.phase(), Phase::Ready, "it works as before");
        assert_eq!(*w.k.setup(), Setup::Failed { job, output, why });
        w.b.sound.as_mut().unwrap().cable = Installed::No;
        w.later(MOMENT, Beat::Other);
        assert_eq!(*w.k.setup(), Setup::None);
    }

    #[test]
    fn the_picture_begins_where_a_program_began_to_hear() {
        let mut k = Keeper::new();
        let mut mark = UseMark::default();
        let mut h = Heard::default();
        k.using(&h, &mut mark, 1000);
        // The program itself made the microphone open: it heard all of it.
        h.using = zoom();
        h.mic = Some("array".into());
        assert_eq!(k.using(&h, &mut mark, 2000).len(), 1);
        assert_eq!(mark.mark(), Some(0));
        k.using(&h, &mut mark, 3000);
        assert_eq!(mark.mark(), Some(0), "it stays");
        // It leaves, the microphone stays open for a while, another comes.
        h.using.clear();
        k.using(&h, &mut mark, 4000);
        assert_eq!(mark.mark(), None);
        h.using = zoom();
        k.using(&h, &mut mark, 5000);
        assert_eq!(mark.mark(), Some(5000));
    }

    /// The sound process ends in a call that uses the USB microphone.
    #[test]
    fn who_does_not_come_back_to_the_usb_microphone_is_named() {
        let lost = |tells: &[Tell]| {
            let lost = tells.iter().filter(|t| matches!(t, Tell::Lost { .. }));
            lost.count()
        };
        let mut w = World::running();
        w.cfg.output = Output::UsbMic;
        let there = |w: &mut World| w.b.heard.microphone = Some("Microphone (HushMic)".into());
        there(&mut w);
        w.ticks(PROVEN);
        w.b.heard.using = zoom();
        w.turn(Beat::Other);
        w.crash();
        there(&mut w);
        assert_eq!(lost(&w.later(MOMENT, Beat::Other)), 0);
        assert_eq!(
            w.k.due(),
            Some(w.now + DIRECT_AFTER),
            "no tick is waited for"
        );
        let told = w.later(DIRECT_AFTER, Beat::Other);
        assert_eq!(lost(&told), 1);
        let words = "Zoom hears nothing until then, or another microphone with the noise.";
        assert_eq!(body(&told), words);
        assert_eq!(lost(&w.ticks(PROVEN)), 0, "once");

        // It hangs, and this time the program comes back by itself.
        w.b.heard.using = zoom();
        w.b.hung_at = Some(w.now + MOMENT);
        w.later(MOMENT, Beat::Other);
        assert_eq!(w.b.killed, 1);
        there(&mut w);
        w.later(MOMENT, Beat::Other);
        w.b.heard.using = zoom();
        assert_eq!(lost(&w.ticks(PROVEN)), 0);

        // VB-CABLE stays when the sound process goes.
        w.cfg.output = Output::VbCable;
        w.turn(Beat::Other);
        w.crash();
        w.ready();
        assert_eq!(lost(&w.ticks(PROVEN)), 0);
    }

    #[test]
    fn programs_past_hushmic_are_named_after_a_moment() {
        let mut w = World::running();
        w.b.heard.direct = zoom();
        let direct = |w: &mut World| w.k.direct(&w.cfg, &w.b.heard, w.now);
        assert_eq!(direct(&mut w), []);
        w.turn(Beat::Other);
        w.now = w.k.due().expect("a decision to come");
        assert_eq!(direct(&mut w)[0].app.id, "zoom");
        w.cfg.hidden_notices.push(HiddenNotice {
            app: "zoom".into(),
            name: None,
        });
        assert_eq!(direct(&mut w), []);
        w.cfg.hidden_notices.clear();
        w.cfg.enabled = false;
        assert_eq!(direct(&mut w), []);
    }

    /// Both ways out worked before. What the user has to choose now is said by
    /// whoever changed it: "your apps hear you again" would deny that.
    #[test]
    fn the_other_way_out_is_no_recovery_though_it_worked_before() {
        let mut w = World::running();
        let usb = |w: &mut World| {
            w.cfg.output = Output::UsbMic;
            w.b.heard.microphone = Some("Microphone (HushMic)".into());
            w.b.heard.fault = None;
        };
        let cable = |w: &mut World| {
            w.cfg.output = Output::VbCable;
            w.b.heard.microphone = Some("CABLE Output".into());
            w.b.heard.fault = None;
        };
        usb(&mut w);
        assert_eq!(w.ticks(TICK * 8), [], "it works");
        cable(&mut w);
        assert_eq!(w.ticks(TICK * 8), [], "so does this one");
        let breaks = |w: &mut World| {
            w.b.heard.fault = Some(Fault::CableBusy { by: None });
            assert_eq!(problems(&w.ticks(TICK * 8)), [Problem::Failure]);
        };
        breaks(&mut w);
        usb(&mut w);
        assert_eq!(w.ticks(TICK * 8), [Tell::Over]);
        // The same one again is a recovery, also after that.
        cable(&mut w);
        assert_eq!(w.ticks(TICK * 8), []);
        breaks(&mut w);
        cable(&mut w);
        assert_eq!(problems(&w.ticks(TICK * 8)), [Problem::Recovered]);
    }

    /// In a call with the USB microphone the user looks at VB-CABLE, which is
    /// not installed, and goes back.
    #[test]
    fn a_change_from_the_usb_microphone_and_back_names_who_stays_away() {
        for (returns, words) in [
            (
                false,
                Some("Zoom hears nothing until then, or another microphone with the noise."),
            ),
            (true, None),
        ] {
            let mut w = World::running();
            w.cfg.output = Output::UsbMic;
            w.b.heard.microphone = Some("Microphone (HushMic)".into());
            w.b.heard.using = zoom();
            assert_eq!(w.ticks(TICK * 8), []);

            w.cfg.output = Output::VbCable;
            w.b.sound.as_mut().unwrap().cable = Installed::No;
            (w.b.heard.microphone, w.b.heard.using) = (None, vec![]);
            let programs = apps::of_users(&zoom());
            w.k.moved(programs, Output::UsbMic, Output::VbCable);
            assert_eq!(problems(&w.ticks(TICK * 4)), [Problem::Failure]);

            w.cfg.output = Output::UsbMic;
            w.b.heard.microphone = Some("Microphone (HushMic)".into());
            assert_eq!(w.later(MOMENT, Beat::Other), [Tell::Over], "not \"again\"");
            if returns {
                w.b.heard.using = zoom();
            }
            let told = w.ticks(TICK * 8);
            let text = (!told.is_empty()).then(|| body(&told));
            assert_eq!((text.as_deref(), told.len()), (words, words.iter().len()));
        }
    }
}
