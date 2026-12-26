// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The sound process: orders in, events out, sound in between.
//!
//! Its first thread decides, by the rules in [`crate::flow`], and never asks
//! a driver itself: whatever may hang is on a thread of its own, and too
//! long a silence of one counts as a failure. What the user turns while
//! sound flows (mute above all) takes effect in the thread that reads the
//! orders, before anybody decides anything.

use super::com::{At, Com};
use super::sessions::Sessions;
use super::streams::{self, All, Told, Wanted};
use super::wasapi::now;
use super::worker::{Sign, Worker};
use super::{devices, log, Error};
use crate::flow::{Do, Engine, Flow, Heard, Open, Part, Who};
use crate::proto::{self, Event, Fault, Order, Stats};
use hushmic_engine::view::tap_helper;
use std::fmt::Display;
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, Ordering::*};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Win32::System::Memory::{
    SetProcessWorkingSetSizeEx, QUOTA_LIMITS_HARDWS_MAX_DISABLE, QUOTA_LIMITS_HARDWS_MIN_ENABLE,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, ProcessPowerThrottling, SetProcessInformation, TerminateProcess,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE,
};

/// Exit codes besides 0: a bug, and a driver that does not let go of what
/// the next stream needs. A new process helps against both.
const PANIC: i32 = 101;
pub(super) const STUCK: i32 = 102;

/// Until the first sound of a microphone (a headset may switch over first)
/// or of the cable. Whoever takes longer hangs.
const STREAM: Duration = Duration::from_secs(10);
const LOOK: Duration = Duration::from_secs(10);
/// Windows may look for a driver on the internet, the first time.
const PLUG: Duration = Duration::from_secs(60);
/// Until something that was closed must be gone.
const LEAVE: Duration = Duration::from_secs(5);
const UNPLUG: Duration = Duration::from_secs(20);
/// At the end of the process: for all of them together; and until it ends
/// in any case.
const LAST: Duration = Duration::from_millis(1500);
const HARD: Duration = Duration::from_secs(2);
/// So long for a thread's next round, once it was missed. Those with a
/// stream make one every 100 ms, the USB microphone's every 2 s.
const ROUND: Duration = Duration::from_secs(5);
/// As long as a stream is open, the threads are looked at this often: a call
/// hangs on them. The USB microphone alone waits for `ROUND`.
const PULSE: Duration = Duration::from_secs(1);

/// Memory that is not taken from it. In a call with the larger model and the
/// window's Mic check it has 30 MB in use.
const KEEPS: usize = 48 << 20;

/// `hushmic live-engine`: runs until its input ends or it is told to quit,
/// and ends the process then; it does not come back.
pub fn run() -> i32 {
    log::begin();
    full_speed();
    if let Err(e) = keep_memory(KEEPS) {
        log::say(format_args!("Windows may take memory from it: {e}"));
    }
    // COM stays for as long as one thread is in here: the others come and go.
    let _com = Com::enter();
    let (tell, told) = channel();
    let all = Arc::new(All::new(tell));
    end_with_a_panic(&all);
    match serve(&all, &told) {
        Ok(()) => leave(0),
        // Windows gives no thread: then there is no sound either.
        Err(e) => end(1, format_args!("cannot start: {e}")),
    }
}

pub(super) fn end(code: i32, why: impl Display) -> ! {
    log::say(format_args!("the sound process ends: {why}"));
    leave(code)
}

/// Ends the process here and now. Coming back from `main` would first end
/// all other threads, the one that watches over the end with them, and then
/// let every library say farewell: one that waits for what such a thread
/// held would never be done.
fn leave(code: i32) -> ! {
    log::flush(Duration::from_millis(500));
    // SAFETY: a plain call. It does not come back.
    let _ = unsafe { TerminateProcess(GetCurrentProcess(), code as u32) };
    std::process::abort()
}

/// Whatever thread it is in: half a sound process is worse than none, for
/// the app starts the next one at once.
fn end_with_a_panic(all: &Arc<All>) {
    let controls = Arc::clone(&all.controls);
    // The app's: it leaves a note of the crash.
    let note = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        controls.mute();
        note(info);
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("?");
        end(PANIC, format_args!("thread '{name}' {info}"));
    }));
}

/// A process without a window is one that can wait, Windows thinks: on
/// battery it gets the slow cores, and its timers come late.
fn full_speed() {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        StateMask: 0,
    };
    let size = size_of_val(&state) as u32;
    // SAFETY: this process, and a value of the size that is named.
    let done = unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw const state).cast(),
            size,
        )
    };
    if let Err(e) = done {
        log::say(format_args!(
            "may run slower on battery: SetProcessInformation: {:#010x}",
            e.code().0
        ));
    }
}

/// When there is little memory, Windows takes some from programs that rest,
/// and brings it back from the disk: the first word of a call waits for
/// that. This much it leaves to this process. The window's Mic check can
/// lock its part of it then, too.
pub fn keep_memory(bytes: usize) -> Result<(), Error> {
    let flags = QUOTA_LIMITS_HARDWS_MIN_ENABLE | QUOTA_LIMITS_HARDWS_MAX_DISABLE;
    // SAFETY: this process, and plain numbers.
    unsafe { SetProcessWorkingSetSizeEx(GetCurrentProcess(), bytes, 2 * bytes, flags) }
        .at("SetProcessWorkingSetSizeEx")
}

fn thread(name: &str, work: impl FnOnce() + Send + 'static) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new().name(name.into()).spawn(work)
}

fn serve(all: &Arc<All>, told: &Receiver<Told>) -> std::io::Result<()> {
    let (say, events) = channel();
    let (order, orders) = channel();
    let theirs = Arc::clone(all);
    thread("hushmic-events", move || write_events(events, &theirs))?;
    let theirs = Arc::clone(all);
    thread("hushmic-engine", move || streams::build(orders, &theirs))?;
    let theirs = Arc::clone(all);
    let _watch = devices::Watch::start(move |sound| {
        theirs.tell(Heard::Devices {
            service: sound.service,
        });
    });
    let theirs = Arc::clone(all);
    thread("hushmic-orders", move || read_orders(&theirs))?;

    let mut host = Host::new(all, say, order);
    let mut flow = Flow::new();
    let clock = Clock::start();
    loop {
        let wake = flow.wake().map(|t| clock.when(t));
        let told = match wake.into_iter().chain(host.due()).min() {
            None => told.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(at) => told.recv_timeout(at.saturating_duration_since(Instant::now())),
        };
        let mut heard = vec![told.ok().and_then(|t| host.hear(t))];
        heard.extend(host.late().into_iter().map(Some));
        for heard in heard {
            for todo in flow.step(heard, clock.now()) {
                if todo == Do::End {
                    host.end();
                    return Ok(());
                }
                host.carry_out(todo);
            }
        }
        host.serve_tap();
    }
}

/// The clock of [`Flow`]: it began long before the process.
struct Clock(Instant);

const BEGUN: u64 = 1_000_000;

impl Clock {
    fn start() -> Clock {
        Clock(Instant::now())
    }

    fn now(&self) -> u64 {
        BEGUN + self.0.elapsed().as_millis() as u64
    }

    fn when(&self, time: u64) -> Instant {
        self.0 + Duration::from_millis(time.saturating_sub(BEGUN))
    }
}

fn read_orders(all: &All) {
    let mut input = BufReader::new(std::io::stdin());
    let mut line = Vec::new();
    loop {
        line.clear();
        if !matches!(input.read_until(b'\n', &mut line), Ok(n) if n > 0) {
            break;
        }
        match serde_json::from_slice(&line) {
            Ok(Order::Quit) => break,
            Ok(order) => {
                if let Order::Set(s) = &order {
                    all.controls.set(s.mode, s.attn_db, s.gate_db, now());
                }
                all.tell(Heard::Order(order));
            }
            Err(e) => {
                // It may have been the word to be silent.
                all.controls.mute();
                log::say(format_args!("an order it does not know: {e}"));
            }
        }
    }
    // Told to, or the app is gone. Not a sound from here on.
    all.controls.mute();
    all.tell(Heard::Order(Order::Quit));
    std::thread::sleep(HARD);
    end(0, "a driver does not let go");
}

fn write_events(events: Receiver<Event>, all: &All) {
    let mut out = std::io::stdout();
    for event in events {
        let line = proto::line(&event);
        if out
            .write_all(line.as_bytes())
            .and_then(|()| out.flush())
            .is_err()
        {
            // The app is gone.
            all.controls.mute();
            return all.tell(Heard::Order(Order::Quit));
        }
    }
}

/// What a thread is there for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Look,
    Mic,
    Cable,
    Usb,
}

const PLACES: [Place; 4] = [Place::Look, Place::Mic, Place::Cable, Place::Usb];

impl Place {
    /// What it means when nothing comes back from there.
    fn silent(self) -> Fault {
        let detail = "its driver does not answer".to_string();
        match self {
            Place::Look => Fault::AudioService,
            Place::Mic => Fault::MicFailed { detail },
            Place::Cable | Place::Usb => Fault::OutputFailed { detail },
        }
    }

    fn answer(self, n: u64, fault: Fault) -> Heard {
        match self {
            Place::Look | Place::Usb => Heard::Found(n, Err(fault)),
            Place::Mic | Place::Cable => Heard::Opened(n, Err(fault)),
        }
    }
}

/// A thread that has something open, or is about to.
struct Running {
    n: u64,
    worker: Worker,
    /// Until then it must have said how it went.
    due: Option<Instant>,
    says: String,
    priority: bool,
    pulse: Pulse,
}

/// Whether a thread that goes round and round still does.
#[derive(Default)]
struct Pulse {
    /// How many rounds it had made at the last look.
    beats: u32,
    /// None: more than at the look before. Otherwise until when it has time
    /// for the next one.
    until: Option<Instant>,
}

impl Pulse {
    /// It has made so many rounds, `now`. False: it stands still.
    fn look(&mut self, beats: u32, now: Instant) -> bool {
        if beats != self.beats {
            self.beats = beats;
            self.until = None;
            return true;
        }
        match self.until {
            // This look comes late too: the computer slept, and nobody made
            // a round.
            Some(until) if now > until + ROUND / 2 => self.until = Some(now + ROUND),
            Some(until) => return now < until,
            None => self.until = Some(now + ROUND),
        }
        true
    }
}

/// Keeps the threads, and carries out what [`Flow`] decides.
struct Host {
    all: Arc<All>,
    events: Sender<Event>,
    engines: Sender<(u64, Engine)>,
    runs: [Option<Running>; PLACES.len()],
    /// When the threads were looked at.
    looked: Instant,
    /// Told to end, and until when they have to.
    leaving: Vec<(Place, Worker, Instant)>,
    watches: [Option<Sessions>; 3],
    /// Whether the microphone is wanted, and who serves the window's Mic
    /// check meanwhile.
    mic: bool,
    tap: Option<Helper>,
    /// Gaps and losses before the sound that flows now.
    before: (u64, u64),
}

struct Helper {
    instance: u64,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl Host {
    fn new(all: &Arc<All>, events: Sender<Event>, engines: Sender<(u64, Engine)>) -> Host {
        Host {
            all: Arc::clone(all),
            events,
            engines,
            runs: [const { None }; PLACES.len()],
            looked: Instant::now(),
            leaving: Vec::new(),
            watches: [None, None, None],
            mic: false,
            tap: None,
            before: (0, 0),
        }
    }

    /// When [`Host::late`] has something to do.
    fn due(&self) -> Option<Instant> {
        let runs = self.runs.iter().flatten();
        let runs = runs.map(|r| r.due.unwrap_or(self.look_again()));
        runs.chain(self.leaving.iter().map(|(.., due)| *due)).min()
    }

    fn look_again(&self) -> Instant {
        let stream = |p: Place| self.runs[p as usize].is_some();
        let flows = stream(Place::Mic) || stream(Place::Cable);
        self.looked + if flows { PULSE } else { ROUND }
    }

    /// Notes what is about the threads themselves, and hands on the rest.
    fn hear(&mut self, told: Told) -> Option<Heard> {
        let heard = match told {
            Told::Heard(heard) => heard,
            Told::Runs { n, says, priority } => {
                if let Some(r) = self.runs.iter_mut().flatten().find(|r| r.n == n) {
                    log::say(format_args!("open: {says}"));
                    (r.says, r.priority) = (says, priority);
                }
                return None;
            }
        };
        match &heard {
            Heard::Opened(n, Ok(())) => self.answered(*n, true),
            Heard::Found(n, Ok(_)) => self.answered(*n, true),
            Heard::Opened(n, Err(_)) | Heard::Found(n, Err(_)) | Heard::Ended(n, _) => {
                self.answered(*n, false)
            }
            _ => {}
        }
        Some(heard)
    }

    fn answered(&mut self, n: u64, well: bool) {
        let place = PLACES.into_iter().find(|p| {
            let r = &self.runs[*p as usize];
            r.as_ref().is_some_and(|r| r.n == n)
        });
        match (place, well) {
            (Some(place @ (Place::Mic | Place::Cable | Place::Usb)), true) => {
                if let Some(r) = &mut self.runs[place as usize] {
                    r.due = None;
                }
            }
            // It is about to end, or has.
            (Some(place), _) => self.close(place),
            (None, _) => {}
        }
    }

    /// Whoever took too long, as if it had said so itself.
    fn late(&mut self) -> Vec<Heard> {
        let now = Instant::now();
        if now >= self.look_again() {
            self.look_at_threads(now);
        }
        let mut heard = Vec::new();
        for place in PLACES {
            let run = &mut self.runs[place as usize];
            if let Some(r) = run.take_if(|r| r.due.is_some_and(|due| due <= now)) {
                log::say(format_args!("{place:?}: no answer, given up"));
                r.worker.give_up();
                heard.push(place.answer(r.n, place.silent()));
            }
        }
        self.leaving.retain(|(place, worker, due)| {
            if worker.is_over() {
                return false;
            }
            if *due <= now {
                log::say(format_args!("{place:?}: does not end, given up"));
                worker.give_up();
            }
            *due > now
        });
        heard
    }

    fn carry_out(&mut self, todo: Do) {
        match todo {
            Do::Open(n, Open::Engine(engine)) => {
                let _ = self.engines.send((n, engine));
            }
            Do::Open(n, Open::Watch(who, endpoint)) => self.watch(n, who, &endpoint),
            Do::Open(n, Open::Look) => {
                self.start(Place::Look, n, LOOK, move |_, _, all| streams::look(n, all));
            }
            Do::Open(n, Open::Mic { id, raw, not }) => {
                if !self.mic {
                    self.mic = true;
                    self.before = self.counted();
                }
                let want = Wanted { id, raw, not };
                self.start(Place::Mic, n, STREAM, move |sign, _, all| {
                    streams::microphone(sign, n, want, all)
                });
            }
            Do::Open(n, Open::Cable { play, exclusive }) => {
                self.start(Place::Cable, n, STREAM, move |sign, before, all| {
                    streams::cable(sign, n, &play, exclusive, before, all)
                });
            }
            Do::Open(n, Open::Usb) => {
                self.start(Place::Usb, n, PLUG, move |sign, before, all| {
                    streams::usb(sign, n, before, all)
                });
            }
            Do::Close(Part::Watch(who)) => self.watches[who as usize] = None,
            Do::Close(Part::Mic) => {
                self.mic = false;
                self.close(Place::Mic);
            }
            Do::Close(Part::Cable) => self.close(Place::Cable),
            Do::Close(Part::Usb) => self.close(Place::Usb),
            Do::Say(event) => self.say(event),
            Do::Stats => self.say(Event::Stats(self.stats())),
            Do::End => {} // see `serve`
        }
    }

    fn say(&self, event: Event) {
        let _ = self.events.send(event);
    }

    /// `work` gets the threads that were there for the same thing before,
    /// and may not have ended yet.
    fn start(
        &mut self,
        place: Place,
        n: u64,
        limit: Duration,
        work: impl FnOnce(&Sign, &[Worker], &Arc<All>) + Send + 'static,
    ) {
        self.close(place);
        let before = self.leaving.iter().filter(|(p, ..)| *p == place);
        let before: Vec<Worker> = before.map(|(_, w, _)| w.clone()).collect();
        let all = Arc::clone(&self.all);
        let name = format!("hushmic-{place:?}").to_lowercase();
        match Worker::start(&name, move |sign| work(sign, &before, &all)) {
            Ok(worker) => {
                self.runs[place as usize] = Some(Running {
                    n,
                    worker,
                    due: Some(Instant::now() + limit),
                    says: String::new(),
                    priority: false,
                    pulse: Pulse::default(),
                });
            }
            // Not at once: the next try must not come before the others had
            // their turn.
            Err(e) => {
                log::say(format_args!("{place:?}: {e}"));
                self.all.tell(place.answer(n, place.silent()));
            }
        }
    }

    fn close(&mut self, place: Place) {
        let Some(r) = self.runs[place as usize].take() else {
            return;
        };
        r.worker.stop();
        let time = if place == Place::Usb { UNPLUG } else { LEAVE };
        self.leaving.push((place, r.worker, Instant::now() + time));
    }

    fn watch(&mut self, n: u64, who: Who, endpoint: &str) {
        let all = Arc::clone(&self.all);
        let watch = Sessions::watch(endpoint, move |users| {
            all.tell(Heard::Users {
                n,
                others: users.others,
                ours: users.ours,
            })
        });
        let opened = match watch {
            Ok(watch) => {
                self.watches[who as usize] = Some(watch);
                Ok(())
            }
            Err(e) => Err(Fault::OutputFailed {
                detail: e.to_string(),
            }),
        };
        self.all.tell(Heard::Opened(n, opened));
    }

    fn run(&self, place: Place) -> Option<&Running> {
        let run = self.runs[place as usize].as_ref();
        run.filter(|r| r.due.is_none())
    }

    fn counted(&self) -> (u64, u64) {
        let n = &self.all.numbers;
        (n.gaps.load(Relaxed), n.lost.load(Relaxed))
    }

    fn stats(&self) -> Stats {
        let mic = self.run(Place::Mic);
        let out = self.run(Place::Cable).or(self.run(Place::Usb));
        let says = |r: Option<&Running>| r.map(|r| r.says.clone()).unwrap_or_default();
        let numbers = &self.all.numbers;
        let flows = mic.is_some() && out.is_some();
        let flowing = |v: f32| if flows { v } else { 0.0 };
        let (gaps, lost) = self.counted();
        Stats {
            mic_format: says(mic),
            way_out: says(out),
            queued_ms: flowing(numbers.queued.load(Relaxed) as f32 / 48.0),
            drift_ppm: flowing(f32::from_bits(numbers.drift.load(Relaxed))),
            gaps: gaps - self.before.0,
            lost: lost - self.before.1,
            priority: mic.into_iter().chain(out).all(|r| r.priority),
        }
    }

    /// A stream that stands still hangs in a call, together with its end of
    /// the voice. Another process helps, nothing else.
    fn look_at_threads(&mut self, now: Instant) {
        self.looked = now;
        for place in [Place::Mic, Place::Cable, Place::Usb] {
            let open = self.runs[place as usize].as_mut();
            let Some(r) = open.filter(|r| r.due.is_none()) else {
                continue;
            };
            if !r.pulse.look(r.worker.beats(), now) {
                end(STUCK, format_args!("{place:?} hangs in its driver"));
            }
        }
    }

    /// The window's Mic check is served while the microphone is wanted. The
    /// helper looks for its requests four times a second: not when nobody
    /// listens.
    fn serve_tap(&mut self) {
        let want = self.all.tap().filter(|_| self.mic);
        let serves = self.tap.as_ref().map(|h| h.instance);
        if want.as_ref().map(|t| t.instance) == serves {
            return;
        }
        if let Some(old) = self.tap.take() {
            old.stop.store(true, Release);
            old.thread.thread().unpark();
            let _ = old.thread.join(); // it waits for nobody but the clock
        }
        let Some(want) = want else {
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        let (theirs, instance) = (Arc::clone(&stop), want.instance);
        let serve = move || tap_helper(&want.request, &want.slot, want.instance, &theirs);
        self.tap = thread("hushmic-tap", serve).ok().map(|thread| Helper {
            instance,
            stop,
            thread,
        });
    }

    fn end(mut self) {
        self.all.controls.mute();
        self.mic = false;
        self.serve_tap();
        PLACES.into_iter().for_each(|p| self.close(p));
        let until = Instant::now() + LAST;
        for (place, worker, _) in &self.leaving {
            if !worker.over_within(until.saturating_duration_since(Instant::now())) {
                log::say(format_args!("{place:?}: did not end"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{Mode, Settings};
    use hushmic_shm::tap::TapRing;
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    /// A thread is given up only when it had the time for a round and made
    /// none: not when it has just begun, and not when the computer slept.
    #[test]
    fn a_thread_that_stands_still() {
        let (start, s) = (Instant::now(), Duration::from_secs);
        // One that begins, looked at before its first round, and after.
        let mut p = Pulse::default();
        assert!(p.look(0, start) && p.until == Some(start + ROUND));
        assert!(p.look(0, start + s(1)) && p.look(0, start + s(4)));
        assert!(p.look(1, start + s(5)) && p.until.is_none());
        // It hangs from here on.
        assert!(p.look(1, start + s(10)) && p.look(1, start + s(14)));
        assert!(!p.look(1, start + s(15)));

        // The computer slept for an hour, and nobody made a round.
        let mut p = Pulse::default();
        assert!(p.look(7, start) && p.look(7, start + s(1)));
        let awake = start + s(3600);
        assert!(p.look(7, awake) && p.look(7, awake + s(4)));
        assert!(!p.look(7, awake + s(5)));
        assert!(p.look(8, awake + s(5)));
    }

    /// Without it Windows refuses that: more than a program has by itself.
    #[test]
    fn what_the_mic_check_reads_stays_in_memory() {
        let meter = std::env::temp_dir().join(format!("hushmic-{}", std::process::id()));
        keep_memory(KEEPS).unwrap();
        assert!(TapRing::request(&meter).unwrap().pin());
    }

    /// This test program once more, for one test alone.
    fn again(test: &str) -> Child {
        let me = std::env::current_exe().unwrap();
        let name = format!("win::process::tests::{test}");
        Command::new(me)
            .args([&name, "--exact", "--ignored", "--nocapture"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .unwrap()
    }

    #[test]
    #[ignore = "the others start it"]
    fn the_sound_process() {
        run();
    }

    #[test]
    #[ignore = "the others start it"]
    fn one_with_a_bug() {
        end_with_a_panic(&Arc::new(All::new(channel().0)));
        thread("hushmic-mic", || panic!("as planned")).unwrap();
        std::thread::sleep(Duration::from_secs(60));
    }

    /// Its cable opens, some sound flows, and then a call never comes back.
    #[test]
    #[ignore = "the others start it"]
    fn one_whose_driver_hangs() {
        let mut host = Host::new(&Arc::new(All::new(channel().0)), channel().0, channel().0);
        host.start(Place::Cable, 1, STREAM, |sign, _, _| {
            for _ in 0..20 {
                sign.rest(Duration::from_millis(100));
                sign.beat();
            }
            std::thread::sleep(Duration::from_secs(600));
        });
        host.answered(1, true);
        loop {
            let due = host.due().expect("the next look");
            assert!(due <= Instant::now() + PULSE, "a call hangs on it");
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            assert!(host.late().is_empty());
        }
    }

    /// How it ended, and its log.
    fn end_of(mut child: Child) -> (Option<i32>, String) {
        let code = child.wait().unwrap().code();
        let mut log = String::new();
        child.stderr.unwrap().read_to_string(&mut log).unwrap();
        (code, log)
    }

    fn order(child: &mut Child, line: &str) {
        let input = child.stdin.as_mut().unwrap();
        input.write_all(line.as_bytes()).unwrap();
    }

    #[test]
    fn it_ends_with_its_input() {
        let mut child = again("the_sound_process");
        child.stdin = None;
        assert_eq!(end_of(child), (Some(0), String::new()));
    }

    #[test]
    fn a_line_it_cannot_read_does_not_end_it() {
        let mut child = again("the_sound_process");
        order(&mut child, "{\"set\":\n");
        order(&mut child, &proto::line(&Order::Quit));
        let (code, log) = end_of(child);
        assert_eq!(code, Some(0));
        assert!(log.starts_with("hushmic: an order it does not know: "));
    }

    #[test]
    fn an_engine_that_cannot_run_is_told() {
        let mut child = again("the_sound_process");
        let settings = Settings {
            mode: Mode::Suppress,
            model: "no-such-model.onnx".into(),
            ..Settings::default()
        };
        order(&mut child, &proto::line(&Order::Set(settings)));
        // The test harness writes there, too.
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut events = lines.filter_map(|l| serde_json::from_str(&l.unwrap()).ok());
        let told = events.any(|e| {
            matches!(
                e,
                Event::Fault {
                    fault: Some(Fault::Engine { .. })
                }
            )
        });
        assert!(told);
        child.stdin = None;
        let (code, log) = end_of(child);
        assert_eq!(code, Some(0));
        assert!(log.contains("no-such-model.onnx"), "{log}");
    }

    /// The app starts the next one at once: a call is without a voice for
    /// `PULSE`, `ROUND` and `PULSE` at most.
    #[test]
    fn a_driver_that_hangs_ends_it() {
        let (code, log) = end_of(again("one_whose_driver_hangs"));
        assert_eq!(code, Some(STUCK), "{log}");
        assert!(log.contains("Cable hangs in its driver"), "{log}");
    }

    /// In whatever thread.
    #[test]
    fn a_panic_ends_it() {
        let (code, log) = end_of(again("one_with_a_bug"));
        assert_eq!(code, Some(PANIC));
        let says = "hushmic: the sound process ends: thread 'hushmic-mic' panicked at";
        assert!(log.contains(says) && log.contains("as planned"), "{log}");
    }
}
