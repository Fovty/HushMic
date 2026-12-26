// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! A rig around the sound process, for a real Windows with VB-CABLE and the
//! usbip-win2 driver. It plugs in a test microphone, starts the sound
//! process, tells it what the app would, and plays the other program that
//! records HushMic. Each case prints one line per result, with its numbers.
//!
//! ```text
//! live-lab [options] CASE...
//!
//! delay            from the microphone to the program: in all, and what
//!                  HushMic adds to it
//! modes            what the program hears of noise in each mode
//! mute             what is left while muted: exact zeros
//! unmute           muted and unmuted while only the window listens: how soon
//!                  a program that begins to record then hears something
//! first            until the first sound after a program begins to record;
//!                  and what the sound process costs while nobody does
//! idle             the latter alone
//! reopen           the program closes and opens the microphone 100 times
//! shared           other programs play into the cable, or keep it; and it is
//!                  taken back from them
//! output           the user changes to the other way out, and back
//! player           what HushMic plays to the user, while Windows' default
//!                  output becomes the cable, and the one in use goes away:
//!                  nothing of it comes out of the cable
//! mic              the microphone goes and comes back; HushMic's own as its
//!                  input
//! off              the USB microphone is switched off in Windows' sound
//!                  settings, and on again
//! stall            Windows switches its effects while it is recorded, and its
//!                  driver stands still for a while
//! hang             a call into a driver never comes back: the sound process
//!                  ends, and the next one is heard
//! service          Windows' sound service restarts (as administrator)
//! held             every processor is held for a moment (as administrator):
//!                  the voice comes no later from then on
//! memory           how much of it the sound process has in use, and needs
//! load SECONDS     gaps, with every processor busy beside it
//! many N           streams opened and closed N times: handles and memory
//! end N            the sound process is told to end N times
//! kill N           the app is killed N times: the sound process ends
//! all              the ones above, as often as they say by themselves
//! tight SECONDS    calls while another program takes all the memory there is:
//!                  only on a computer nobody else needs
//! cable SECONDS    what VB-CABLE does by itself, without HushMic: numbered
//!                  samples go in, and all of them should come out
//! follow SECONDS   what the sound process says on this computer as it is, while
//!                  somebody sets a driver up or takes it away. Needs none
//!
//! --usb            the way out is the USB microphone, not the cable
//! --cable-shared   leave the cable open to others
//! --models DIR     where dpdfnet8_48khz_hr is (default: assets/models)
//! --log            show what the sound process says, as it comes
//! ```

#[cfg(not(windows))]
fn main() {
    eprintln!("live-lab: only on Windows");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    std::process::exit(windows_only::main());
}

#[cfg(windows)]
mod windows_only {
    use hushmic_engine::ProAudio;
    use hushmic_live::defaults::Defaults;
    use hushmic_live::ends::{kind, End, Kind, State};
    use hushmic_live::proto::{self, Event, Fault, Mode, Order, Output, Settings, Shared};
    use hushmic_live::win::com::{enumerator, given_text, wide, At, Com};
    use hushmic_live::win::play::Player;
    use hushmic_live::win::wasapi::{now, Capture, Render};
    use hushmic_live::win::worker::{Woken, Worker};
    use hushmic_live::win::{cable, devices, policy, process, Error};
    use hushmic_shm::tap::{TapRing, TapState};
    use hushmic_usbmic::{Identity, Mic, Source};
    use std::collections::VecDeque;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, AtomicUsize, Ordering::*};
    use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
    use std::sync::{Arc, Barrier, Mutex};
    use std::time::{Duration, Instant};
    use windows::core::{w, Owned, PCWSTR};
    use windows::Win32::Foundation::{FILETIME, HANDLE};
    use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
    use windows::Win32::Media::Audio::IMMDevice;
    use windows::Win32::System::Com::CLSCTX_ALL;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
    };
    use windows::Win32::System::Memory::{
        GetProcessWorkingSetSizeEx, QUOTA_LIMITS_HARDWS_MIN_ENABLE,
    };
    use windows::Win32::System::ProcessStatus::{
        EmptyWorkingSet, GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows::Win32::System::Services::*;
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentThread, GetPriorityClass, GetProcessHandleCount,
        GetProcessTimes, GetThreadDescription, GetThreadTimes, OpenThread, SetPriorityClass,
        SetThreadAffinityMask, SetThreadPriority, SuspendThread, WaitForSingleObject,
        CREATE_NO_WINDOW, PROCESS_CREATION_FLAGS, REALTIME_PRIORITY_CLASS,
        THREAD_PRIORITY_TIME_CRITICAL, THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
    };

    const RATE: usize = 48_000;

    fn secs(s: f64) -> Duration {
        Duration::from_secs_f64(s)
    }

    /// Units of 100 ns as milliseconds.
    fn ms(units: i64) -> f64 {
        units as f64 / 10_000.0
    }

    // --- the microphone -------------------------------------------------------------

    /// What the test microphone hears.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Signal {
        Silence,
        /// 1 ms long, see [`CLICKS`].
        Clicks,
        /// At half of full scale, see [`TURN`].
        Sine,
        Noise,
    }

    const SIGNALS: [Signal; 4] = [Signal::Silence, Signal::Clicks, Signal::Sine, Signal::Noise];
    const LEVEL: f64 = 0.5;
    /// From one click to the next, frames: a second, longer than any delay,
    /// and not a whole number of packets. So the clicks lie everywhere in
    /// them, and the middle one takes as long as sound does on average.
    const CLICKS: usize = RATE + 101;
    /// What the sine turns by in one frame: 1,076 Hz. No packet, and no few
    /// of them, holds a whole number of its waves. So the sine shows when
    /// one is missing or came twice.
    const TURN: f64 = 5.381_966 / 240.0;

    #[derive(Default)]
    struct Heard {
        signal: AtomicU8,
        /// The driver stands still for so long, ms.
        stall: AtomicU32,
        /// When each click began.
        clicks: Mutex<VecDeque<i64>>,
    }

    struct Ears {
        heard: Arc<Heard>,
        at: usize,
        random: u32,
    }

    impl Source for Ears {
        fn listened(&mut self, _: bool) {}

        fn fill(&mut self, out: &mut [i16]) {
            let stall = self.heard.stall.swap(0, Relaxed);
            std::thread::sleep(Duration::from_millis(stall.into()));
            // The last sample was heard just now.
            let end = now();
            let frames = out.len();
            let signal = SIGNALS[self.heard.signal.load(Relaxed) as usize];
            for (k, out) in out.iter_mut().enumerate() {
                let v = match signal {
                    Signal::Silence => 0.0,
                    Signal::Clicks => {
                        let k_in = self.at % CLICKS;
                        if k_in == 0 {
                            let age = (frames - k) as i64 * 10_000_000 / RATE as i64;
                            self.heard.clicks.lock().unwrap().push_back(end - age);
                        }
                        f64::from(u8::from(k_in < RATE / 1000))
                    }
                    Signal::Sine => {
                        let turn = (self.at as f64 * TURN).fract();
                        (turn * std::f64::consts::TAU).sin()
                    }
                    Signal::Noise => {
                        self.random ^= self.random << 13;
                        self.random ^= self.random >> 17;
                        self.random ^= self.random << 5;
                        f64::from(self.random as i32) / 2f64.powi(31)
                    }
                };
                *out = (v * LEVEL * 32_767.0).round() as i16;
                self.at += 1;
            }
        }
    }

    struct TestMic {
        heard: Arc<Heard>,
        mic: Option<Mic>,
        id: String,
    }

    impl TestMic {
        fn plug() -> TestMic {
            let mut t = TestMic {
                heard: Arc::default(),
                mic: None,
                id: String::new(),
            };
            t.back();
            // Its settings are still on their way, and a stream that is
            // opened meanwhile dies: what programs do about that is not to
            // be measured here.
            std::thread::sleep(secs(2.0));
            t
        }

        fn back(&mut self) {
            let ears = Ears {
                heard: Arc::clone(&self.heard),
                at: 0,
                random: 0x9E37_79B9,
            };
            let mic = Mic::plug_as(&Identity::test(), Box::new(ears)).expect("a test microphone");
            mic.set_effects(false).expect("its effects off");
            self.id = mic.endpoint().0.to_string();
            self.mic = Some(mic);
        }

        fn away(&mut self) {
            self.mic = None;
        }

        fn hears(&self, signal: Signal) {
            self.heard.signal.store(signal as u8, Relaxed);
            self.heard.clicks.lock().unwrap().clear();
        }
    }

    // --- the program that records -----------------------------------------------------

    /// What came in one packet, and when the program had it.
    struct Piece {
        at: i64,
        sound: Vec<f32>,
        gap: bool,
    }

    /// A program that records a microphone, until it is let go.
    struct Program {
        worker: Worker,
        pieces: Receiver<Piece>,
        started: Instant,
    }

    /// A program that tries again and again has the same to say each time.
    fn say_once(line: String) {
        static LAST: Mutex<String> = Mutex::new(String::new());
        let mut last = LAST.lock().unwrap();
        if *last != line {
            println!("{line}");
            *last = line;
        }
    }

    fn device(id: &str) -> Result<IMMDevice, Error> {
        let name = wide(id);
        // SAFETY: a NUL-terminated id.
        unsafe { enumerator()?.GetDevice(PCWSTR(name.as_ptr())) }
            .at("IMMDeviceEnumerator::GetDevice")
    }

    impl Program {
        fn records(id: &str) -> Program {
            let (tell, pieces) = channel();
            let id = id.to_string();
            let started = Instant::now();
            let worker = Worker::start("program", move |sign| {
                let _com = Com::enter();
                let run = || -> Result<(), Error> {
                    let mut stream = Capture::open(&device(&id)?, true)?;
                    let _pro = ProAudio::enter();
                    stream.start()?;
                    while sign.wait_for(stream.came(), secs(1.0)) != Woken::Stop {
                        stream.read(|p| {
                            let silent = || vec![0.0; p.frames];
                            let _ = tell.send(Piece {
                                at: now(),
                                sound: p.sound.map_or_else(silent, <[f32]>::to_vec),
                                gap: p.gap,
                            });
                        })?;
                    }
                    Ok(())
                };
                if let Err(e) = run() {
                    say_once(format!("(the program that records: {e})"));
                }
            });
            Program {
                worker: worker.expect("a thread"),
                pieces,
                started,
            }
        }

        /// What it hears in that time.
        fn hears(&self, time: Duration) -> Vec<Piece> {
            let end = Instant::now() + time;
            let mut all = Vec::new();
            loop {
                match self
                    .pieces
                    .recv_timeout(end.saturating_duration_since(Instant::now()))
                {
                    Ok(p) => all.push(p),
                    Err(RecvTimeoutError::Timeout) => return all,
                    // It said why.
                    Err(RecvTimeoutError::Disconnected) => {
                        std::thread::sleep(end.saturating_duration_since(Instant::now()));
                        return all;
                    }
                }
            }
        }

        /// Throws away what waits, and that time's too.
        fn skips(&self, time: Duration) {
            self.hears(time);
            while self.pieces.try_recv().is_ok() {}
        }

        /// How long from its start until it hears something.
        fn first_sound(&self, within: Duration) -> Option<Duration> {
            let heard = self.next_sound(within);
            heard.map(|_| self.started.elapsed())
        }

        /// The same from now on.
        fn next_sound(&self, within: Duration) -> Option<Duration> {
            let start = Instant::now();
            let left = || within.saturating_sub(start.elapsed());
            while let Ok(p) = self.pieces.recv_timeout(left()) {
                if p.sound.iter().any(|v| v.abs() > 0.01) {
                    return Some(start.elapsed());
                }
            }
            None
        }

        fn stops(&self) {
            self.worker.stop();
            assert!(self.worker.over_within(secs(5.0)), "its stream hangs");
        }
    }

    impl Drop for Program {
        fn drop(&mut self) {
            self.worker.stop();
            self.worker.over_within(secs(5.0));
        }
    }

    // --- the sound process --------------------------------------------------------------

    struct Sound {
        child: Child,
        input: Option<ChildStdin>,
        events: Receiver<(Instant, Event)>,
        /// All of them so far.
        past: Vec<(Instant, Event)>,
        lines: Arc<Mutex<Vec<String>>>,
        settings: Settings,
        killed: bool,
    }

    /// The sound process knows its own by the name of the program file, and
    /// the program that records must be another one.
    fn hushmic() -> PathBuf {
        let me = std::env::current_exe().expect("a path");
        let dir = me.with_file_name("live-lab-run");
        std::fs::create_dir_all(&dir).expect("a place for the copy");
        let copy = dir.join("hushmic.exe");
        std::fs::copy(&me, &copy).expect("a copy of this program");
        copy
    }

    impl Sound {
        fn start(options: &Options, settings: Settings) -> Sound {
            let mut child = Command::new(&options.hushmic)
                .arg("live-engine")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .creation_flags(CREATE_NO_WINDOW.0)
                .spawn()
                .expect("the sound process");
            let (tell, events) = channel();
            let (out, err) = (child.stdout.take(), child.stderr.take());
            let log = options.log;
            let start = Instant::now();
            std::thread::spawn(move || {
                for line in BufReader::new(out.unwrap()).lines().map_while(Result::ok) {
                    if log {
                        println!("{:8.3} {line}", start.elapsed().as_secs_f64());
                    }
                    match serde_json::from_str(&line) {
                        Ok(e) => {
                            let _ = tell.send((Instant::now(), e));
                        }
                        Err(e) => println!("(no event: {line}: {e})"),
                    }
                }
            });
            let lines: Arc<Mutex<Vec<String>>> = Arc::default();
            let theirs = Arc::clone(&lines);
            std::thread::spawn(move || {
                for line in BufReader::new(err.unwrap()).lines().map_while(Result::ok) {
                    if log {
                        println!("{:8.3} {line}", start.elapsed().as_secs_f64());
                    }
                    theirs.lock().unwrap().push(line);
                }
            });
            let mut sound = Sound {
                input: child.stdin.take(),
                child,
                events,
                past: Vec::new(),
                lines,
                settings,
                killed: false,
            };
            sound.set(|_| {});
            sound
        }

        fn order(&mut self, order: &Order) {
            let line = proto::line(order);
            let input = self.input.as_mut().expect("it was not told to end");
            input.write_all(line.as_bytes()).expect("it listens");
        }

        fn set(&mut self, change: impl FnOnce(&mut Settings)) {
            change(&mut self.settings);
            self.order(&Order::Set(self.settings.clone()));
        }

        /// The first such event from now on, and when it came.
        fn hears(&mut self, within: Duration, what: impl Fn(&Event) -> bool) -> Option<Duration> {
            let start = Instant::now();
            loop {
                let left = within.saturating_sub(start.elapsed());
                let (at, e) = self.events.recv_timeout(left).ok()?;
                self.past.push((at, e.clone()));
                if what(&e) {
                    return Some(at.saturating_duration_since(start));
                }
            }
        }

        fn catch_up(&mut self) {
            self.hears(Duration::ZERO, |_| false);
        }

        fn faults(&mut self) -> Vec<Option<Fault>> {
            self.catch_up();
            let fault = |(_, e): &(Instant, Event)| match e {
                Event::Fault { fault } => Some(fault.clone()),
                _ => None,
            };
            self.past.iter().filter_map(fault).collect()
        }

        fn stats(&mut self) -> proto::Stats {
            self.catch_up();
            let stats = |(_, e): &(Instant, Event)| match e {
                Event::Stats(s) => Some(s.clone()),
                _ => None,
            };
            let last = self.past.iter().rev().find_map(stats);
            last.unwrap_or_default()
        }

        fn forget(&mut self) {
            self.catch_up();
            self.past.clear();
        }

        fn microphone(&mut self) -> Option<String> {
            let ready = |e: &Event| matches!(e, Event::Ready { .. });
            self.hears(secs(40.0), ready)?;
            match &self.past.last()?.1 {
                Event::Ready { microphone } => Some(microphone.clone()),
                _ => None,
            }
        }

        fn handle(&self) -> HANDLE {
            HANDLE(self.child.as_raw_handle())
        }

        fn is_killed(&mut self) {
            self.child.kill().expect("killed");
            self.child.wait().expect("over");
            self.killed = true;
        }

        fn handles(&self) -> u32 {
            let mut n = 0;
            // SAFETY: a live handle, and a place for the number.
            unsafe { GetProcessHandleCount(self.handle(), &mut n) }.expect("a number");
            n
        }

        /// Memory that is its own, MB; and all it has in use.
        fn memory(&self) -> (f64, f64) {
            let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
            let size = size_of_val(&m) as u32;
            let place = (&raw mut m).cast::<PROCESS_MEMORY_COUNTERS>();
            // SAFETY: a live handle, and a place of the size that is named.
            unsafe { GetProcessMemoryInfo(self.handle(), place, size) }.expect("numbers");
            let mb = |b: usize| b as f64 / 1_048_576.0;
            (mb(m.PrivateUsage), mb(m.WorkingSetSize))
        }

        /// What Windows leaves it in any case, MB. 0: it may take all.
        fn keeps(&self) -> f64 {
            let (mut least, mut most, mut flags) = (0, 0, 0);
            // SAFETY: a live handle, and places for the numbers.
            let done = unsafe {
                GetProcessWorkingSetSizeEx(self.handle(), &mut least, &mut most, &mut flags)
            };
            done.ok().expect("numbers");
            match flags & QUOTA_LIMITS_HARDWS_MIN_ENABLE.0 {
                0 => 0.0,
                _ => least as f64 / 1_048_576.0,
            }
        }

        /// Processor time so far.
        fn worked(&self) -> Duration {
            let mut t = [FILETIME::default(); 4];
            let [a, b, kernel, user] = &mut t;
            // SAFETY: a live handle, and four places.
            unsafe { GetProcessTimes(self.handle(), a, b, kernel, user) }.expect("times");
            time(&t[2]) + time(&t[3])
        }

        /// Its threads: the name of each, and its processor time so far.
        fn threads(&self) -> Vec<(u32, String, Duration)> {
            let mut all = Vec::new();
            // SAFETY: handles that are ours, an entry that says its size,
            // and names Windows leaves to us.
            unsafe {
                let list = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0).map(|h| Owned::new(h));
                let list = list.expect("a list");
                let mut entry = THREADENTRY32 {
                    dwSize: size_of::<THREADENTRY32>() as u32,
                    ..Default::default()
                };
                let mut next = Thread32First(*list, &mut entry);
                while next.is_ok() {
                    if entry.th32OwnerProcessID == self.child.id() {
                        let id = entry.th32ThreadID;
                        let rights = THREAD_QUERY_LIMITED_INFORMATION;
                        if let Ok(h) = OpenThread(rights, false, id).map(|h| Owned::new(h)) {
                            let mut t = [FILETIME::default(); 4];
                            let [a, b, kernel, user] = &mut t;
                            let _ = GetThreadTimes(*h, a, b, kernel, user);
                            let name = GetThreadDescription(*h).map(|n| given_text(n));
                            all.push((id, name.unwrap_or_default(), time(&t[2]) + time(&t[3])));
                        }
                    }
                    next = Thread32Next(*list, &mut entry);
                }
            }
            all
        }

        /// Whether it ended by itself within that time, and with what.
        fn ends(&mut self, within: Duration) -> Option<i32> {
            // SAFETY: a live handle.
            unsafe { WaitForSingleObject(self.handle(), within.as_millis() as u32) };
            self.child.try_wait().ok()??.code()
        }
    }

    impl Drop for Sound {
        fn drop(&mut self) {
            if self.killed {
                return;
            }
            self.input = None;
            let start = Instant::now();
            let code = self.ends(secs(5.0));
            if code == Some(0) && start.elapsed() < secs(1.0) {
                return;
            }
            FAILED.fetch_add(1, Relaxed);
            println!(
                "FAIL the sound process ends with {code:?} after {:?}",
                start.elapsed()
            );
            for (_, name, worked) in self.threads() {
                println!("     thread {name:?}, worked for {worked:?}");
            }
            let lines = self.lines.lock().unwrap();
            for line in lines.iter().rev().take(10).rev() {
                println!("     {line}");
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    // --- the cases ------------------------------------------------------------------------

    static FAILED: AtomicUsize = AtomicUsize::new(0);

    #[derive(Clone)]
    struct Options {
        hushmic: PathBuf,
        models: PathBuf,
        output: Output,
        cable_shared: bool,
        log: bool,
    }

    fn settings(options: &Options, mic: Option<String>) -> Settings {
        Settings {
            mic,
            output: options.output,
            cable_shared: options.cable_shared,
            mode: Mode::Bypass,
            attn_db: 100.0,
            raw: true,
            model: options.models.join("dpdfnet8_48khz_hr.onnx"),
            light: Some(options.models.join("dpdfnet2_48khz_hr.onnx")),
            ..Settings::default()
        }
    }

    /// As the app does, it sends the microphone Windows uses by default.
    fn follow(mut options: Options, time: Duration) {
        options.log = true;
        let first = settings(&options, devices::look().default);
        let mut sound = Sound::start(&options, first);
        let start = Instant::now();
        while start.elapsed() < time {
            sound.hears(secs(1.0), |_| false);
            if let Ok(Some(code)) = sound.child.try_wait() {
                return println!("it ended: {code}");
            }
            let mic = devices::look().default;
            if mic != sound.settings.mic {
                sound.set(|s| s.mic = mic);
            }
        }
    }

    struct Rig {
        options: Options,
        mic: TestMic,
        /// The end of HushMic that others record.
        ear: String,
    }

    impl Rig {
        fn new(options: Options) -> Rig {
            Rig {
                options,
                mic: TestMic::plug(),
                ear: String::new(),
            }
        }

        fn settings(&self) -> Settings {
            settings(&self.options, Some(self.mic.id.clone()))
        }

        /// A sound process that is ready.
        fn sound(&mut self) -> Sound {
            let mut sound = Sound::start(&self.options, self.settings());
            let name = sound.microphone().expect("HushMic's microphone");
            self.ear = self.find(&name);
            sound
        }

        fn find(&self, name: &str) -> String {
            if self.options.output == Output::VbCable {
                return cable::find().expect("the cable").record;
            }
            let list = hushmic_live::win::devices::facts().ends;
            let end = list.into_iter().find(|e| e.name == name && e.records);
            end.expect("the USB microphone").id
        }

        /// Waits until programs can record HushMic.
        fn is_there(&self, within: Duration) {
            let start = Instant::now();
            let there = |e: &End| e.id == self.ear && e.state == State::Active;
            while !devices::facts().ends.iter().any(there) && start.elapsed() < within {
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        /// A program that hears HushMic, and how long that took. It opens
        /// the microphone again when that ends. (Windows ends the first
        /// stream of a USB microphone that was just plugged in.)
        fn patient(&self, within: Duration) -> Option<(Program, Duration)> {
            let start = Instant::now();
            while start.elapsed() < within {
                let program = Program::records(&self.ear);
                if program.first_sound(secs(3.0).min(within)).is_some() {
                    return Some((program, start.elapsed()));
                }
            }
            None
        }

        fn result(&mut self, case: &str, good: bool, text: String) {
            FAILED.fetch_add((!good).into(), Relaxed);
            println!("{} {case}: {text}", if good { "ok  " } else { "FAIL" });
        }

        /// Clicks: from the microphone to the program, through HushMic and
        /// straight.
        fn delay(&mut self) {
            self.mic.hears(Signal::Clicks);
            let sound = self.sound();
            self.delay_of(sound, "delay");
        }

        fn delay_of(&mut self, mut sound: Sound, case: &str) {
            let (through, straight) = (Program::records(&self.ear), Program::records(&self.mic.id));
            through.skips(secs(3.0));
            straight.skips(Duration::ZERO);
            self.mic.heard.clicks.lock().unwrap().clear();
            let through = through.hears(secs(12.0));
            let straight = straight.hears(secs(0.5));
            let sent: Vec<i64> = self
                .mic
                .heard
                .clicks
                .lock()
                .unwrap()
                .iter()
                .copied()
                .collect();
            let through = delays(&sent, &through);
            let straight = delays(&sent, &straight);
            let stats = sound.stats();
            let Some((all, own)) = middle(&through).zip(middle(&straight)) else {
                let text = format!(
                    "{} clicks sent, {} came through, {} straight",
                    sent.len(),
                    through.len(),
                    straight.len()
                );
                return self.result(case, false, text);
            };
            drop(sound);
            let cable = self.cable_alone(stats.way_out.starts_with("exclusive"));
            let range = |v: &[f64]| (v[0], v[v.len() - 1]);
            // The microphone's packet is in HushMic's hands after `own`, and
            // `cable` before the program has it the sound went into the
            // cable.
            let ours = all - own - cable;
            // The first and the last may lie outside of what was recorded.
            // A cable with more than usual in it says nothing about HushMic,
            // but the voice is late.
            let good = through.len() + 2 >= straight.len()
                && (0.0..=110.0).contains(&ours)
                && cable < 160.0;
            let text = format!(
                "{ours:.1} ms from the microphone's buffer into the way out ({:.1} of them wait \
                 for the output's clock), {cable:.1} ms through the cable; microphone to program \
                 {all:.1} ms ({:.1} to {:.1}), without HushMic {own:.1} ms ({:.1} to {:.1}); {} \
                 clicks; {}; {}",
                stats.queued_ms,
                range(&through).0,
                range(&through).1,
                range(&straight).0,
                range(&straight).1,
                through.len(),
                stats.way_out,
                stats.mic_format,
            );
            self.result(case, good, text);
        }

        /// What the cable takes from the program that plays to the one that
        /// records, without HushMic. 0 for the USB microphone.
        fn cable_alone(&self, alone: bool) -> f64 {
            if self.options.output != Output::VbCable {
                return 0.0;
            }
            let play = cable::find().expect("the cable").play;
            let sent: Arc<Mutex<Vec<i64>>> = Arc::default();
            let theirs = Arc::clone(&sent);
            let mut at = 0;
            let _other = plays(&play, alone, move |out| {
                for out in out {
                    let k = at % CLICKS;
                    if k == 0 {
                        theirs.lock().unwrap().push(now());
                    }
                    *out = if k < RATE / 1000 { LEVEL as f32 } else { 0.0 };
                    at += 1;
                }
            });
            let program = Program::records(&self.ear);
            program.skips(secs(1.0));
            let heard = program.hears(secs(5.0));
            let sent = sent.lock().unwrap().clone();
            middle(&delays(&sent, &heard)).unwrap_or(f64::NAN)
        }

        /// Exact zeros while muted: at the start, after each mute, and
        /// whatever changes meanwhile.
        fn mute(&mut self) {
            self.mic.hears(Signal::Noise);
            let mut settings = self.settings();
            settings.mode = Mode::Mute;
            let (mut traces, mut muted) = (Vec::new(), 0);
            let start = now();
            let mut look = |when: &str, pieces: Vec<Piece>| {
                for p in &pieces {
                    muted += p.sound.len();
                    let all = p.sound.len();
                    let loud: Vec<usize> = (0..all).filter(|k| p.sound[*k] != 0.0).collect();
                    if let [first, ..] = loud[..] {
                        traces.push(format!(
                            "{when}, {:.3} s: {} of {all} samples, from {first} on, the first {}",
                            ms(p.at - start) / 1e3,
                            loud.len(),
                            p.sound[first]
                        ));
                    }
                }
            };
            // Each begins where another one ended in the middle of the sound.
            // VB-CABLE keeps what was on its way: one that is killed cannot
            // push it out.
            let mut left = 0;
            for k in 0..20 {
                let killed = k % 2 == 1;
                let mut before = self.sound();
                Program::records(&self.ear).first_sound(secs(5.0));
                if killed {
                    before.is_killed();
                }
                drop(before);
                let mut sound = Sound::start(&self.options, settings.clone());
                sound.microphone().expect("HushMic's microphone");
                self.is_there(secs(5.0));
                let pieces = Program::records(&self.ear).hears(secs(0.5));
                if killed {
                    let loud = pieces.iter().flat_map(|p| &p.sound).filter(|v| **v != 0.0);
                    left = left.max(loud.count());
                } else {
                    look("after another one", pieces);
                }
            }
            let mut sound = Sound::start(&self.options, settings);
            sound.microphone().expect("HushMic's microphone");
            self.is_there(secs(5.0));
            let program = Program::records(&self.ear);
            look("at the start", program.hears(secs(3.0)));
            // Another model, another microphone stream, another way out: all
            // of it muted.
            let light = self.options.models.join("dpdfnet2_48khz_hr.onnx");
            sound.set(|s| s.model = light);
            look("another model", program.hears(secs(1.5)));
            sound.set(|s| s.raw = false);
            look("another microphone stream", program.hears(secs(1.5)));
            sound.set(|s| s.cable_shared ^= true);
            look("another way out", program.hears(secs(1.5)));
            // And from sound to none.
            let (mut open, mut until) = (0, Vec::new());
            for _ in 0..20 {
                sound.set(|s| s.mode = Mode::Bypass);
                let pieces = program.hears(secs(0.7));
                open += usize::from(pieces.iter().flat_map(|p| &p.sound).any(|v| v.abs() > 0.1));
                while program.pieces.try_recv().is_ok() {}
                let told = now();
                sound.set(|s| s.mode = Mode::Mute);
                let pieces = program.hears(secs(0.5));
                let last = pieces
                    .iter()
                    .rfind(|p| p.sound.iter().any(|v| *v != 0.0))
                    .map_or(0.0, |p| ms(p.at - told));
                until.push(last);
                // From then on nothing, not even a trace.
                let quiet = pieces.into_iter().filter(|p| ms(p.at - told) > 200.0);
                look("after sound", quiet.collect());
            }
            until.sort_by(f64::total_cmp);
            let faults = sound.faults();
            let good = traces.is_empty() && open == 20 && until[19] < 200.0 && faults.is_empty();
            let text = format!(
                "{} packets of {muted} samples were not all zero ({:.0} ms at most after one that \
                 was killed); heard again after {open} of 20 unmutes; the last sound {:.0} ms \
                 after the order ({:.0} at most); faults {faults:?}",
                traces.len(),
                left as f64 / 48.0,
                until[10],
                until[19]
            );
            self.result("mute", good, text);
            traces.iter().take(20).for_each(|t| println!("     {t}"));
        }

        fn unmute(&mut self) {
            self.mic.hears(Signal::Sine);
            let settings = Settings {
                listen: true,
                ..self.settings()
            };
            let mut took = Vec::new();
            for listened in [0.5, 3.0, 6.0, 9.0] {
                let mut sound = Sound::start(&self.options, settings.clone());
                sound.microphone().expect("HushMic's microphone");
                self.is_there(secs(5.0));
                std::thread::sleep(secs(listened));
                for mode in [Mode::Mute, Mode::Bypass] {
                    sound.set(|s| s.mode = mode);
                    std::thread::sleep(secs(0.4));
                }
                let first = Program::records(&self.ear).first_sound(secs(12.0));
                took.push(first.map_or(f64::INFINITY, |t| t.as_secs_f64() * 1e3));
            }
            let good = took.iter().all(|ms| *ms <= 500.0);
            let text = format!("{took:.0?} ms after 0.5, 3, 6 and 9 s with the window alone");
            self.result("unmute", good, text);
        }

        fn modes(&mut self) {
            self.mic.hears(Signal::Noise);
            let mut sound = self.sound();
            let program = Program::records(&self.ear);
            program.first_sound(secs(5.0));
            let mut level = |mode, gate_db| {
                sound.set(|s| (s.mode, s.gate_db) = (mode, gate_db));
                program.skips(secs(2.0));
                let pieces = program.hears(secs(2.0));
                let sound: Vec<f32> = pieces.into_iter().flat_map(|p| p.sound).collect();
                let power = sound.iter().map(|v| v * v).sum::<f32>() / sound.len().max(1) as f32;
                10.0 * power.log10()
            };
            // The gate's threshold lies above everything there is.
            let plain = level(Mode::Bypass, Some(0.0));
            let clean = level(Mode::Suppress, None);
            let gated = level(Mode::Suppress, Some(0.0));
            let muted = level(Mode::Mute, None);
            let silent = gated == f32::NEG_INFINITY && muted == f32::NEG_INFINITY;
            let good = plain > -30.0 && clean < plain - 40.0 && silent;
            let text = format!(
                "noise of {plain:.0} dBFS, {clean:.0} when it is removed, {gated:.0} with the \
                 noise gate, {muted:.0} muted"
            );
            self.result("modes", good, text);
        }

        fn first(&mut self) {
            self.mic.hears(Signal::Noise);
            let mut sound = self.sound();
            let mut cold = Vec::new();
            for _ in 0..5 {
                let program = Program::records(&self.ear);
                let took = program.first_sound(secs(5.0));
                cold.push(took.map_or(f64::INFINITY, |t| t.as_secs_f64() * 1e3));
                program.skips(secs(1.0));
                program.stops();
                self.closes(&mut sound);
                std::thread::sleep(secs(0.5));
            }
            let program = Program::records(&self.ear);
            program.first_sound(secs(5.0));
            program.stops();
            let program = Program::records(&self.ear);
            let warm = program.first_sound(secs(5.0));
            program.stops();
            cold.sort_by(f64::total_cmp);
            let text = format!(
                "{:.0} ms after the program begins ({:.0} to {:.0}); {:.0} ms when it comes back \
                 soon",
                cold[2],
                cold[0],
                cold[4],
                warm.map_or(f64::INFINITY, |t| t.as_secs_f64() * 1e3)
            );
            self.result("first", cold[4] <= 500.0, text);

            self.closes(&mut sound);
            self.idle(&mut sound);
        }

        /// The microphone stays open for 10 s after the last listener, no
        /// longer.
        fn closes(&mut self, sound: &mut Sound) {
            let closed = |e: &Event| matches!(e, Event::Mic { open: None });
            if sound.hears(secs(15.0), closed).is_none() {
                self.result("closing", false, "the microphone stays open".into());
            }
        }

        /// While nobody listens.
        fn idle(&mut self, sound: &mut Sound) {
            std::thread::sleep(secs(2.0));
            let (before, threads) = (sound.worked(), sound.threads());
            std::thread::sleep(secs(20.0));
            let worked = (sound.worked() - before).as_secs_f64() * 1e3;
            let (own, all) = sound.memory();
            let text = format!(
                "{worked:.0} ms of processor time in 20 s; {own:.0} MB of its own, {all:.0} MB in \
                 use; {} handles",
                sound.handles()
            );
            // Windows counts in steps of 15.6 ms.
            self.result("idle", worked < 100.0, text);
            for (id, name, time) in sound.threads() {
                let before = threads
                    .iter()
                    .find(|t| t.0 == id)
                    .map_or(Duration::ZERO, |t| t.2);
                let more = (time - before).as_secs_f64() * 1e3;
                if more > 5.0 {
                    println!("     {more:.0} ms of it in thread {name:?}");
                }
            }
        }

        fn reopen(&mut self) {
            self.mic.hears(Signal::Sine);
            let mut sound = self.sound();
            Program::records(&self.ear).skips(secs(2.0));
            sound.forget();
            let (mut took, mut silent) = (Vec::new(), 0);
            for k in 0..100 {
                let program = Program::records(&self.ear);
                match program.first_sound(secs(3.0)) {
                    Some(t) => took.push(t.as_secs_f64() * 1e3),
                    None => silent += 1,
                }
                // Some close at once, some stay a moment.
                program.skips(Duration::from_millis(k * 37 % 250));
            }
            took.sort_by(f64::total_cmp);
            let faults = sound.faults();
            let stats = sound.stats();
            let text = format!(
                "100 times: {silent} without sound; {:.0} ms to the first ({:.0} at most); \
                 faults {faults:?}; gaps {}, lost {}",
                middle(&took).unwrap_or(f64::INFINITY),
                took.last().copied().unwrap_or(f64::INFINITY),
                stats.gaps,
                stats.lost,
            );
            let good = silent == 0 && faults.is_empty() && stats.gaps == 0;
            self.result("reopen", good, text);
        }

        /// Other programs and the cable: one that plays a sound into it, one
        /// that takes it for itself.
        fn shared(&mut self) {
            if self.options.output != Output::VbCable {
                return println!("--   shared: about the cable alone");
            }
            let play = cable::find().expect("the cable").play;
            self.mic.hears(Signal::Clicks);
            let sound = self.sound();
            let other = plays(&play, false, |out| out.fill(0.0));
            std::thread::sleep(secs(1.0));
            self.delay_of(sound, "shared, another program plays");
            drop(other);

            self.mic.hears(Signal::Sine);
            let mut sound = self.sound();
            let other = plays(&play, true, |out| out.fill(0.0));
            std::thread::sleep(secs(1.0));
            let program = Program::records(&self.ear);
            let busy = |e: &Event| {
                matches!(
                    e,
                    Event::Fault {
                        fault: Some(Fault::CableBusy { .. })
                    }
                )
            };
            let told = sound.hears(secs(10.0), busy);
            let what = format!("{:?}", sound.faults().last());
            program.skips(secs(2.0));
            drop(other);
            let back = program.next_sound(secs(15.0));
            let way = sound.stats().way_out;
            let text = format!(
                "told after {:?} ({what}); sound {:?} after it let go; then {way}",
                told.map(round),
                back.map(round)
            );
            let good = told.is_some() && back.is_some_and(|t| t < secs(10.5));
            self.result("shared, another program keeps the cable", good, text);
            drop((program, sound));
            self.taken_back(&play);
        }

        /// The user takes the cable back while a program plays into it: that
        /// one plays on, and the voice goes on too. The next time the cable
        /// is HushMic's alone.
        fn taken_back(&mut self, play: &str) {
            let mut sound = self.sound();
            sound.set(|s| s.cable_shared = true);
            let other = plays(play, false, |out| out.fill(0.0));
            let program = Program::records(&self.ear);
            let there = program.first_sound(secs(5.0)).is_some();
            program.skips(secs(1.0));
            sound.forget();
            let lines = sound.lines.lock().unwrap().len();
            let mut check = Check::default();
            for shared in [false, true, false] {
                sound.set(|s| s.cable_shared = shared);
                program.hears(secs(2.0)).iter().for_each(|p| check.see(p));
            }
            let lives = !other.0.is_over();
            sound.catch_up();
            let why = |(_, e): &(Instant, Event)| match e {
                Event::Shared { why } => Some(why.clone()),
                _ => None,
            };
            let why: Vec<Option<Shared>> = sound.past.iter().filter_map(why).collect();
            drop(other);
            program.hears(secs(2.0)).iter().for_each(|p| check.see(p));
            let said = sound.lines.lock().unwrap()[lines..].to_vec();
            let opened = said.iter().filter(|l| l.contains("open: ")).count();
            program.stops();
            self.closes(&mut sound);
            let program = Program::records(&self.ear);
            let again = program.first_sound(secs(5.0)).is_some();
            let alone =
                |e: &Event| matches!(e, Event::Stats(s) if s.way_out.starts_with("exclusive"));
            let alone = sound.hears(secs(3.0), alone).is_some();
            let faults = sound.faults();
            let told = matches!(
                &why[..],
                [
                    Some(Shared::With { by: Some(_) }),
                    Some(Shared::Asked),
                    Some(Shared::With { .. })
                ]
            );
            let breaks = check.breaks.len();
            let good = there
                && lives
                && breaks == 0
                && opened == 0
                && told
                && again
                && alone
                && faults.is_empty();
            let text = format!(
                "the other program plays on: {lives}; {opened} streams opened anew, {breaks} \
                 breaks in the voice; told {why:?}; alone the next time: {alone}; faults \
                 {faults:?}"
            );
            self.result("shared, taken back", good, text);
        }

        fn output(&mut self) {
            self.mic.hears(Signal::Sine);
            let mut sound = self.sound();
            // It is not the first thing the sound process does.
            std::thread::sleep(secs(7.0));
            let chosen = self.options.output;
            let other = match chosen {
                Output::VbCable => Output::UsbMic,
                Output::UsbMic => Output::VbCable,
            };
            for output in [other, chosen, other, chosen] {
                sound.forget();
                let start = Instant::now();
                sound.set(|s| s.output = output);
                let name = sound.microphone();
                let there = start.elapsed();
                self.options.output = output;
                self.ear = name.as_deref().map_or(String::new(), |n| self.find(n));
                let first = self.patient(secs(5.0)).map(|p| p.1);
                let faults = sound.faults();
                let ended = sound.child.try_wait().ok().flatten();
                let text = format!(
                    "{output:?}: {name:?} is there after {:?}; sound {:?} after a program begins \
                     to record it; faults {faults:?}; ended: {ended:?}",
                    round(there),
                    first.map(round)
                );
                let good =
                    name.is_some() && first.is_some() && faults.is_empty() && ended.is_none();
                self.result("output", good, text);
            }
        }

        fn player(&mut self) {
            let cable = cable::find().expect("the cable");
            let real = |e: &End| !matches!(kind(e), Kind::Own(_) | Kind::Virtual);
            let mut real: Vec<End> = devices::facts().ends.into_iter().filter(real).collect();
            real.retain(|e| !e.records && e.state == State::Active);
            let Some(one) = real.first().map(|e| e.id.clone()) else {
                let text = "there is no output besides the cable";
                return self.result("player", false, text.into());
            };
            let outputs = Outputs::now();
            let call = Program::records(&cable.record);
            call.skips(secs(1.0));
            let mut at = 0;
            let sine = move |out: &mut [f32]| {
                for v in out.iter_mut() {
                    let turn = (at as f64 * TURN).fract();
                    *v = 0.1 * (turn * std::f64::consts::TAU).sin() as f32;
                    at += 1;
                }
                out.len()
            };
            outputs.choose(&cable.play);
            let start = Instant::now();
            let player = match Player::start(1, sine) {
                Ok(p) => p,
                Err(e) => return self.result("player", false, e.to_string()),
            };
            let (mut good, mut text) = (true, format!("plays after {:?}", round(start.elapsed())));
            // On which output it is then, and how much of it came out of the
            // cable meanwhile.
            let mut look = |what: &str, plays: bool| {
                let mut heard = call.hears(secs(4.0));
                let before = player.heard();
                heard.extend(call.hears(secs(1.5)));
                let frames = player.heard() - before;
                let loud = heard.iter().flat_map(|p| &p.sound);
                let loud = loud.filter(|v| **v != 0.0).count();
                let on = real.iter().find(|e| peak(&e.id).is_ok_and(|p| p > 0.01));
                let whole = (60_000..84_000).contains(&frames);
                good &= loud == 0 && on.is_some() == plays && whole == plays;
                good &= player.finished() != plays;
                let on = on.map_or("nowhere", |e| &e.name);
                text += &format!(
                    "; {what}: {frames} frames in 1.5 s, {on}, {loud} samples in the cable that \
                     are not zero"
                );
            };
            look("the cable is the default", true);
            outputs.choose(&one);
            look("another one is", true);
            outputs.choose(&cable.play);
            look("the cable again", true);
            let away = Away::now(&one);
            look("the one it plays on is switched off", real.len() > 1);
            drop(away);
            self.result("player", good, text);
        }

        fn mic(&mut self) {
            self.mic.hears(Signal::Sine);
            let mut sound = self.sound();
            let program = Program::records(&self.ear);
            program.first_sound(secs(5.0));
            sound.forget();
            self.mic.away();
            let away = Instant::now();
            let gone = |e: &Event| {
                matches!(
                    e,
                    Event::Fault {
                        fault: Some(Fault::MicGone)
                    }
                )
            };
            let told = sound.hears(secs(5.0), gone);
            program.skips(secs(3.0));
            let quiet = program.hears(secs(1.0));
            let quiet = quiet.iter().flat_map(|p| &p.sound).all(|v| *v == 0.0);
            self.mic.back();
            let gone_for = away.elapsed();
            let back = program.next_sound(secs(15.0));
            sound.hears(secs(2.0), |e| matches!(e, Event::Fault { fault: None }));
            let faults = sound.faults();
            let text = format!(
                "gone for {:.1} s: told after {:?}, exact silence {quiet}, sound {:?} after it is \
                 listed again; faults {faults:?}",
                gone_for.as_secs_f64(),
                told.map(round),
                back.map(round)
            );
            let good = told.is_some()
                && quiet
                && back.is_some_and(|t| t < secs(2.0))
                && faults == [Some(Fault::MicGone), None];
            self.result("mic", good, text);

            // HushMic's own microphone, chosen by mistake: what it plays must
            // not come back in.
            sound.forget();
            let (real, own) = (self.mic.id.clone(), self.ear.clone());
            sound.set(|s| s.mic = Some(own));
            let refused = |e: &Event| {
                matches!(
                    e,
                    Event::Fault {
                        fault: Some(Fault::MicFailed { .. })
                    }
                )
            };
            let told = sound.hears(secs(5.0), refused);
            program.skips(secs(0.5));
            let quiet = program.hears(secs(1.0));
            let quiet = quiet.iter().flat_map(|p| &p.sound).all(|v| *v == 0.0);
            sound.set(|s| s.mic = Some(real));
            let back = program.next_sound(secs(5.0));
            let text = format!(
                "its own microphone as the input: told after {:?}, exact silence {quiet}; sound \
                 {:?} after the real one is chosen again",
                told.map(round),
                back.map(round)
            );
            let good = told.is_some() && quiet && back.is_some_and(|t| t < secs(1.0));
            self.result("mic", good, text);
        }

        /// In a call, and before HushMic runs.
        fn off(&mut self) {
            if self.options.output != Output::UsbMic {
                return println!("--   off: about the USB microphone alone");
            }
            self.mic.hears(Signal::Sine);
            let mut sound = self.sound();
            let program = Program::records(&self.ear);
            program.first_sound(secs(5.0));
            for case in ["off in a call", "off before the start"] {
                let start = Instant::now();
                let away = Away::now(&self.ear);
                if case.ends_with("start") {
                    drop(sound);
                    sound = Sound::start(&self.options, self.settings());
                }
                let fault = Some(Fault::UsbOff);
                let told = sound.hears(secs(45.0), |e| {
                    *e == Event::Fault {
                        fault: fault.clone(),
                    }
                });
                let told = told.map(|_| start.elapsed());
                // Long enough for all that is tried again and again.
                std::thread::sleep(secs(15.0));
                let start = Instant::now();
                drop(away);
                let well = sound.hears(secs(45.0), |e| *e == Event::Fault { fault: None });
                let well = well.map(|_| start.elapsed());
                let first = self.patient(secs(10.0)).map(|p| p.1);
                let faults = sound.faults();
                let text = format!(
                    "told after {:?}; well {:?} after it was switched on; sound {:?} after a \
                     program begins to record it; faults {faults:?}",
                    told.map(round),
                    well.map(round),
                    first.map(round)
                );
                let good = well.is_some() && first.is_some() && faults == [fault, None];
                self.result(case, good, text);
                sound.forget();
            }
        }

        fn stall(&mut self) {
            self.mic.hears(Signal::Sine);
            let mut sound = self.sound();
            let program = Program::records(&self.ear);
            program.next_sound(secs(5.0));
            program.skips(secs(2.0));
            sound.forget();
            let lines = sound.lines.lock().unwrap().len();
            let mut longest = 0;
            for k in 0..10 {
                let mic = self.mic.mic.as_ref().expect("plugged in");
                mic.set_effects(k % 2 == 0).expect("other settings");
                longest = longest.max(longest_silence(&program.hears(secs(2.0))));
            }
            let said = sound.lines.lock().unwrap()[lines..].to_vec();
            let opened = said.iter().filter(|l| l.contains("open: ")).count();
            let faults = sound.faults();
            let longest = longest * 1_000 / RATE;
            let text = format!(
                "Windows' effects switched 10 times: {opened} streams opened anew, {longest} ms of \
                 silence at most; faults {faults:?}"
            );
            let good = longest < 1_000 && faults.is_empty();
            self.result("stall", good, text);

            // Shorter than anybody calls it broken, longer, and longer than
            // it may take to open.
            for time in [1.0, 5.0, 20.0].map(secs) {
                program.next_sound(secs(5.0));
                program.skips(secs(2.0));
                sound.forget();
                let start = Instant::now();
                let stall = time.as_millis() as u32;
                self.mic.heard.stall.store(stall, Relaxed);
                let wrong = |e: &Event| matches!(e, Event::Fault { fault: Some(_) });
                let told = sound.hears(time, wrong);
                program.skips(time.saturating_sub(start.elapsed()) / 2);
                let left = time.saturating_sub(start.elapsed());
                let quiet = longest_silence(&program.hears(left)) as f64 / RATE as f64;
                let back = program.next_sound(secs(20.0));
                sound.hears(secs(2.0), |e| matches!(e, Event::Fault { fault: None }));
                let faults = sound.faults();
                let right = match told {
                    Some(_) => faults.len() == 2 && faults[1].is_none(),
                    None => time < secs(2.0) && faults.is_empty(),
                };
                // Nothing of it may stay as a delay.
                program.skips(secs(4.0));
                sound.forget();
                sound.hears(secs(11.0), |e| matches!(e, Event::Stats(_)));
                let waits = sound.stats().queued_ms;
                let text = format!(
                    "for {time:?}: told after {:?}, {quiet:.1} s of exact silence at its end, \
                     sound {:?} after it goes on; then {waits:.1} ms wait in the queue; faults \
                     {faults:?}",
                    told.map(round),
                    back.map(round)
                );
                let good = right && back.is_some_and(|t| t < secs(3.0)) && waits < 60.0;
                self.result("stall", good, text);
            }
        }

        /// One of its threads stands still in a call. The rig starts the next
        /// process at once, as the app does.
        fn hang(&mut self) {
            self.mic.hears(Signal::Sine);
            let way = match self.options.output {
                Output::VbCable => "hushmic-cable",
                Output::UsbMic => "hushmic-usb",
            };
            for name in ["hushmic-mic", way] {
                let mut sound = self.sound();
                let program = Program::records(&self.ear);
                program.first_sound(secs(5.0));
                program.skips(secs(2.0));
                let thread = sound.threads().into_iter().find(|t| t.1 == name);
                let id = thread.expect("a thread of that name").0;
                // SAFETY: plain calls, and a handle that is ours.
                unsafe {
                    let thread = OpenThread(THREAD_SUSPEND_RESUME, false, id);
                    SuspendThread(*Owned::new(thread.expect("a thread of our child")));
                }
                let start = Instant::now();
                let code = sound.ends(secs(40.0));
                let ended = start.elapsed();
                sound.killed = code.is_some();
                drop((sound, program));
                let _next = self.sound();
                let back = self.patient(secs(10.0)).map(|_| start.elapsed());
                let text = format!(
                    "{name} stands still: the process ended with {code:?} after {:?}; the next one \
                     is heard {:?} after that began",
                    round(ended),
                    back.map(round)
                );
                // See `process::STUCK`.
                let good = code == Some(102) && ended < secs(8.0) && back.is_some();
                self.result("hang", good, text);
            }
        }

        /// The cable keeps what it took while whoever records it stood
        /// still.
        fn held(&mut self) {
            self.mic.hears(Signal::Clicks);
            let sound = self.sound();
            let program = Program::records(&self.ear);
            program.skips(secs(2.0));
            let delay = || {
                self.mic.heard.clicks.lock().unwrap().clear();
                let heard = program.hears(secs(5.0));
                let sent = Vec::from(self.mic.heard.clicks.lock().unwrap().clone());
                middle(&delays(&sent, &heard)).unwrap_or(f64::NAN)
            };
            let before = delay();
            let mut results = Vec::new();
            for (time, times) in [(400, 1), (50, 8)] {
                let time = Duration::from_millis(time);
                let lines = sound.lines.lock().unwrap().len();
                let held = (0..times).all(|_| {
                    let held = hold_every_processor(time);
                    program.skips(secs(1.0));
                    held
                });
                let after = delay();
                let said = sound.lines.lock().unwrap()[lines..].to_vec();
                let seen = said.iter().filter(|l| l.contains("stood still")).count();
                let text = format!(
                    "every processor held {times} times for {time:?}: microphone to program \
                     {before:.1} ms before, {after:.1} ms after; seen {seen} times"
                );
                // The cable alone takes 30 ms more or less from one start to
                // the next.
                results.push((held && after < before + 40.0, text));
            }
            for (good, text) in results {
                self.result("held", good, text);
            }
        }

        fn service(&mut self) {
            self.mic.hears(Signal::Sine);
            let mut sound = self.sound();
            for (names, pause, what) in [
                (&[SOUND][..], 4.0, "the service away"),
                (&[SOUND, DEVICES], 4.0, "both services away"),
                // Quicker than anybody looks.
                (&[SOUND], 0.0, "restarted at once"),
                (&[SOUND], 0.0, "restarted at once"),
                (&[SOUND, DEVICES], 0.0, "both restarted at once"),
                (&[SOUND, DEVICES], 0.0, "both restarted at once"),
            ] {
                let program = Program::records(&self.ear);
                program.first_sound(secs(5.0));
                program.skips(secs(1.0));
                sound.forget();
                let start = Instant::now();
                let stopped = match Stopped::now(names) {
                    Ok(s) => s,
                    Err(e) => return self.result("service", false, format!("{what}: {e}")),
                };
                let gone = |e: &Event| {
                    let fault = Some(Fault::AudioService);
                    matches!(e, Event::Fault { fault: f } if *f == fault)
                };
                let told = sound.hears(secs(pause), gone);
                std::thread::sleep(secs(pause).saturating_sub(start.elapsed()));
                drop(stopped);
                let away = start.elapsed();
                // The program's own stream is dead: it opens another one.
                drop(program);
                let back = self.patient(secs(30.0)).map(|p| p.1);
                let faults = sound.faults();
                let text = format!(
                    "{what} for {:.1} s: told after {:?}; sound {:?} after it runs again; faults \
                     {faults:?}",
                    away.as_secs_f64(),
                    told.map(round),
                    back.map(round)
                );
                let right = match pause > 0.0 {
                    true => faults == [Some(Fault::AudioService), None],
                    false => faults.is_empty(),
                };
                self.result("service", right && back.is_some(), text);
            }
        }

        /// In a call, with the larger model and the window's Mic check.
        fn memory(&mut self) {
            self.mic.hears(Signal::Sine);
            let meter = std::env::temp_dir().join(format!("live-lab-{}", std::process::id()));
            let settings = Settings {
                meter: Some(meter.clone()),
                ..self.settings()
            };
            let mut sound = Sound::start(&self.options, settings);
            let name = sound.microphone().expect("HushMic's microphone");
            self.ear = self.find(&name);
            let program = Program::records(&self.ear);
            let there = program.first_sound(secs(5.0)).is_some();
            let window = TapRing::request(&meter).expect("a request");
            let wait = |time: Duration| {
                let start = Instant::now();
                while start.elapsed() < time {
                    window.heartbeat();
                    program.skips(secs(0.25));
                }
            };
            wait(secs(5.0));
            let (all, keeps) = (sound.memory().1, sound.keeps());
            // What it uses comes back at once.
            // SAFETY: a live handle.
            unsafe { EmptyWorkingSet(sound.handle()) }.expect("its memory taken away");
            wait(secs(10.0));
            let needs = sound.memory().1;
            let served = matches!(window.state(), TapState::Mapped { .. });
            let said = sound.lines.lock().unwrap().clone();
            let said: Vec<&String> = said.iter().filter(|l| l.contains("memory")).collect();
            let text = format!(
                "{all:.0} MB in use, a call needs {needs:.0} of them, and it keeps {keeps:.0}; the \
                 Mic check is served: {served}; said {said:?}"
            );
            let good = there && served && said.is_empty() && keeps > all;
            self.result("memory", good, text);
        }

        fn tight(&mut self, time: Duration) {
            // Otherwise it is the rig that stutters.
            process::keep_memory(64 << 20).expect("memory of its own");
            self.mic.hears(Signal::Sine);
            let mut sound = self.sound();
            let mut eater = Command::new(std::env::current_exe().expect("a path"))
                .arg("eat")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .creation_flags(CREATE_NO_WINDOW.0)
                .spawn()
                .expect("a program that takes memory");
            let mut eaten = String::new();
            let mut out = BufReader::new(eater.stdout.take().expect("a pipe"));
            out.read_line(&mut eaten).expect("all of it taken");
            let (mut first, mut breaks, mut pauses) = (Vec::new(), Vec::new(), 0);
            let (mut call, mut idle) = (f64::INFINITY, f64::INFINITY);
            let start = Instant::now();
            while start.elapsed() < time {
                let program = Program::records(&self.ear);
                let took = program.first_sound(secs(20.0));
                first.push(took.map_or(f64::INFINITY, |t| t.as_secs_f64() * 1e3));
                program.skips(secs(1.0));
                let mut check = Check::default();
                program.hears(secs(14.0)).iter().for_each(|p| check.see(p));
                breaks.push(check.breaks.len());
                pauses += check.pauses.len();
                call = call.min(sound.memory().1);
                program.stops();
                // Long enough for Windows to see that nobody uses it.
                self.closes(&mut sound);
                std::thread::sleep(secs(10.0));
                idle = idle.min(sound.memory().1);
            }
            let (stats, faults) = (sound.stats(), sound.faults());
            drop(eater.stdin.take());
            let _ = eater.wait();
            let text = format!(
                "beside a program with {} of memory: the first sound {first:.0?} ms after a \
                 program begins; {breaks:?} breaks in 14 s each, {pauses} pauses that lost \
                 nothing; HushMic counts {} gaps in the last; it had {call:.0} MB in a call and \
                 {idle:.0} between them; faults {faults:?}",
                eaten.trim(),
                stats.gaps,
            );
            let good = first.iter().all(|t| *t <= 500.0)
                && breaks.iter().all(|b| *b == 0)
                && faults.is_empty();
            self.result("tight", good, text);
        }

        fn load(&mut self, time: Duration) {
            self.mic.hears(Signal::Sine);
            let mut sound = self.sound();
            // The microphone itself too: what is missing there cannot come
            // through HushMic.
            let straight = Program::records(&self.mic.id);
            let Some((program, _)) = self.patient(secs(10.0)) else {
                return self.result("load", false, "the program hears nothing".into());
            };
            program.skips(secs(2.0));
            straight.skips(Duration::ZERO);
            let busy = Busy::start();
            let (before, lines) = (sound.stats(), sound.lines.lock().unwrap().len());
            let worked = sound.worked();
            let (mut check, mut itself) = (Check::default(), Check::default());
            let (start, from) = (Instant::now(), now());
            while start.elapsed() < time {
                program.hears(secs(1.0)).iter().for_each(|p| check.see(p));
                let straight = straight.hears(Duration::ZERO);
                straight.iter().for_each(|p| itself.see(p));
            }
            let (threads, stood) = busy.end();
            let worked = (sound.worked() - worked).as_secs_f64() / start.elapsed().as_secs_f64();
            sound.hears(secs(11.0), |e| matches!(e, Event::Stats(_)));
            let after = sound.stats();
            let said: Vec<String> = sound.lines.lock().unwrap()[lines..].to_vec();
            let tiers = said.iter().filter(|l| l.contains("engine:")).count();
            let (gaps, lost) = (after.gaps - before.gaps, after.lost - before.lost);
            let faults = sound.faults();
            // The cable makes some itself, see `cable`.
            let pauses = check.pauses.len();
            let text = format!(
                "{:.0} s with {threads} busy threads: {} breaks in the sound the program recorded \
                 ({} in its own recording), {pauses} pauses that lost nothing, {} breaks in the \
                 microphone's itself; HushMic counts {gaps} gaps, {lost} lost, {tiers} changes of \
                 the engine; {:.1} ms wait, {:.1} ppm; {:.0} % of one processor; faults \
                 {faults:?}; {}; a processor stood still {} times, {:.0} ms at most",
                start.elapsed().as_secs_f64(),
                check.breaks.len(),
                check.own,
                itself.breaks.len() + itself.pauses.len(),
                after.queued_ms,
                after.drift_ppm,
                worked * 100.0,
                after.way_out,
                stood.len(),
                stood.iter().map(|s| ms(s.1)).fold(0.0, f64::max),
            );
            let cable = self.options.output == Output::VbCable;
            let whole = check.breaks.is_empty() && (cable || pauses == 0);
            // Windows' word that something was lost is not always true. If it
            // is, there is a break.
            let good = whole && gaps == 0 && faults.is_empty();
            self.result("load", good && check.seen > 0, text);
            for (at, frames) in &check.pauses {
                let (at, long) = (ms(at - from) / 1e3, *frames as f64 / 48.0);
                println!("     program: a pause of {long:.1} ms before {at:.3} s");
            }
            for (what, breaks) in [("program", &check.breaks), ("microphone", &itself.breaks)] {
                for b in breaks.iter().take(20) {
                    let near = stood.iter().filter(|s| (0..5_000_000).contains(&(b - s.0)));
                    let near: Vec<f64> = near.map(|s| ms(s.1)).collect();
                    println!(
                        "     {what}: a break after {:.3} s; in the half second before it, \
                         processors stood still {} times, {:.0} ms at most",
                        ms(b - from) / 1e3,
                        near.len(),
                        near.iter().copied().fold(0.0, f64::max)
                    );
                }
            }
            for line in said.iter().take(20) {
                println!("     {line}");
            }
        }

        /// Every sample has a number, and each says how it goes on from the
        /// one before.
        fn cable(&mut self, time: Duration) {
            // They fit into 16 bits, and none is zero.
            const NUMBERS: i64 = 4096;
            let steps = 2.0 * NUMBERS as f32;
            let cable = cable::find().expect("the cable");
            let mut number = 0;
            let _player = plays(&cable.play, !self.options.cable_shared, move |out| {
                for v in out {
                    *v = (number as f32 + 0.5 - NUMBERS as f32 / 2.0) / steps;
                    number = (number + 1) % NUMBERS;
                }
            });
            let program = Program::records(&cable.record);
            program.first_sound(secs(5.0));
            program.skips(secs(2.0));
            let (start, from) = (Instant::now(), now());
            let (mut last, mut zeros, mut all) = (None, 0, 0);
            let (mut jumps, mut pauses) = (Vec::new(), Vec::new());
            while start.elapsed() < time {
                for p in program.hears(secs(1.0)) {
                    let at = ms(p.at - from) / 1e3;
                    all += p.sound.len();
                    for v in p.sound {
                        if v == 0.0 {
                            zeros += 1;
                            continue;
                        }
                        let n = (v * steps).floor() as i64;
                        let on = last
                            .replace(n)
                            .map_or(0, |l| (n - l - 1).rem_euclid(NUMBERS));
                        match (on, std::mem::take(&mut zeros)) {
                            (0, 0) => {}
                            (0, zeros) => pauses.push((at, zeros)),
                            (on, _) if on < NUMBERS / 2 => jumps.push((at, on)),
                            (on, _) => jumps.push((at, on - NUMBERS)),
                        }
                    }
                }
            }
            let text = format!(
                "{all} numbered samples in {:.0} s: {} times some were missing (+) or came again \
                 (-): {:?}; {} pauses that lost nothing: {:?}",
                start.elapsed().as_secs_f64(),
                jumps.len(),
                &jumps[..jumps.len().min(20)],
                pauses.len(),
                &pauses[..pauses.len().min(20)]
            );
            self.result("cable", jumps.is_empty() && all > 0, text);
        }

        /// The streams of the sound process, opened and closed by turning
        /// settings that need other ones; and the program's own.
        fn many(&mut self, times: usize) {
            self.mic.hears(Signal::Sine);
            let mut sound = self.sound();
            let program = Program::records(&self.ear);
            program.first_sound(secs(5.0));
            sound.hears(secs(1.0), |_| false);
            let usb = self.options.output == Output::UsbMic;
            let mut start = Instant::now();
            let mut worst = Duration::ZERO;
            let warm = (times / 10).clamp(1, 50);
            let mut course = Vec::new();
            for k in 0..times + warm {
                if k == warm {
                    start = Instant::now();
                }
                if k >= warm && (k - warm).is_multiple_of((times / 10).max(1)) {
                    course.push((sound.handles(), sound.memory().0));
                }
                let t = Instant::now();
                sound.set(|s| {
                    s.raw ^= true;
                    if !usb {
                        s.cable_shared ^= true;
                    }
                });
                // Both of them say so when they are open.
                let raw = sound.settings.raw;
                let shared = sound.settings.cable_shared && !usb;
                let new = |e: &Event| match e {
                    Event::Stats(s) => {
                        s.mic_format.ends_with(", raw") == raw
                            && !s.mic_format.is_empty()
                            && s.way_out.starts_with("shared") == shared
                            && !s.way_out.is_empty()
                    }
                    _ => false,
                };
                if sound.hears(secs(10.0), new).is_none() {
                    let text = format!("stands still at {k}: {:?}", sound.past.last());
                    return self.result("many", false, text);
                }
                worst = worst.max(t.elapsed());
                if k % 100 == 0 {
                    program.skips(Duration::ZERO);
                }
            }
            let each = start.elapsed().as_secs_f64() * 1e3 / times as f64;
            course.push((sound.handles(), sound.memory().0));
            let faults = sound.faults();
            // The first half may still fill what is kept for the next time.
            let (half, last) = (course[course.len() / 2], course[course.len() - 1]);
            let good = last.0 <= half.0 + 10 && last.1 <= half.1 + 1.0 && faults.is_empty();
            let handles: Vec<String> = course.iter().map(|c| c.0.to_string()).collect();
            let memory: Vec<String> = course.iter().map(|c| format!("{:.1}", c.1)).collect();
            let text = format!(
                "microphone{} opened and closed {times} times, {each:.0} ms each ({:.0} at most); \
                 handles {}; MB {}; faults {faults:?}",
                if usb { "" } else { " and cable" },
                worst.as_secs_f64() * 1e3,
                handles.join(" "),
                memory.join(" "),
            );
            self.result("many", good, text);
        }

        /// Its input ends: at any moment, also while everything starts.
        fn end(&mut self, times: usize) {
            self.mic.hears(Signal::Sine);
            drop(self.sound());
            let _program = Program::records(&self.ear);
            let mut took = Vec::new();
            for k in 0..times {
                let sound = Sound::start(&self.options, self.settings());
                std::thread::sleep(Duration::from_millis(k as u64 * 37 % 600));
                let start = Instant::now();
                drop(sound);
                took.push(start.elapsed().as_secs_f64() * 1e3);
            }
            took.sort_by(f64::total_cmp);
            let (middle, most) = (took[times / 2], took[times - 1]);
            let text =
                format!("told {times} times: it is gone after {middle:.0} ms ({most:.0} at most)");
            self.result("end", most < 1_000.0, text);
        }

        /// The app is killed: at any moment, also while everything starts.
        fn kill(&mut self, times: usize) {
            self.mic.hears(Signal::Sine);
            let settings = proto::line(&Order::Set(self.settings()));
            // The microphone others record has one name, whoever runs.
            drop(self.sound());
            let usb = self.options.output == Output::UsbMic;
            let mut program = Program::records(&self.ear);
            let (mut sounded, mut last, mut ended) = (0, Vec::new(), Vec::new());
            for k in 0..times {
                let mut app = App::start(&self.options.hushmic, &settings);
                if k % 4 == 0 {
                    // While it still starts.
                    program.skips(secs(0.05 * k as f64 % 0.5));
                } else {
                    if usb {
                        // It came with the process, and went with the last.
                        self.is_there(secs(5.0));
                        program = Program::records(&self.ear);
                    }
                    sounded += usize::from(program.next_sound(secs(5.0)).is_some());
                    program.skips(secs(0.037 * k as f64 % 1.0));
                }
                let killed = now();
                app.app.kill().expect("killed");
                let over = app.sound.ends(secs(10.0));
                ended.push(if over {
                    ms(now() - killed)
                } else {
                    f64::INFINITY
                });
                let _ = app.app.wait();
                let after = program.hears(secs(0.4));
                let loud = after.iter().rfind(|p| p.sound.iter().any(|v| *v != 0.0));
                last.push(loud.map_or(0.0, |p| ms(p.at - killed)));
            }
            last.sort_by(f64::total_cmp);
            ended.sort_by(f64::total_cmp);
            let (last, most) = (last[last.len() - 1], ended[ended.len() - 1]);
            let text = format!(
                "the app killed {times} times, {sounded} of them while sound flowed: the last of \
                 it at most {last:.0} ms later; the sound process ended after {:.0} ms ({most:.0} \
                 at most)",
                middle(&ended).unwrap_or_default()
            );
            let good = sounded == times - times.div_ceil(4) && last < 250.0 && most < 500.0;
            self.result("kill", good, text);
        }
    }

    /// The default devices, which come back at the end.
    struct Outputs(Defaults);

    impl Outputs {
        fn now() -> Outputs {
            Outputs(policy::defaults().expect("the default devices"))
        }

        fn choose(&self, output: &str) {
            let play = std::array::from_fn(|_| Some(output.to_string()));
            let record = self.0.record.clone();
            let want = Defaults { play, record };
            policy::give_back(&want, |_| true).expect("another default output");
        }
    }

    impl Drop for Outputs {
        fn drop(&mut self) {
            if let Err(e) = policy::give_back(&self.0, |_| true) {
                println!("(the default outputs are not as they were: {e})");
            }
        }
    }

    /// An output that is switched off for as long as this lives.
    struct Away(String);

    impl Away {
        fn now(id: &str) -> Away {
            policy::switch(id, false).expect("a device that can be switched off");
            Away(id.into())
        }
    }

    impl Drop for Away {
        fn drop(&mut self) {
            if let Err(e) = policy::switch(&self.0, true) {
                println!("(a device is still switched off: {e})");
            }
            // Before others are chosen, Windows must have it back.
            std::thread::sleep(secs(1.0));
        }
    }

    /// How loud an output is just now.
    fn peak(id: &str) -> Result<f32, Error> {
        let device = device(id)?;
        // SAFETY: plain calls on live objects.
        unsafe {
            let meter: IAudioMeterInformation = device
                .Activate(CLSCTX_ALL, None)
                .at("IMMDevice::Activate(IAudioMeterInformation)")?;
            meter
                .GetPeakValue()
                .at("IAudioMeterInformation::GetPeakValue")
        }
    }

    /// This program once more, in the app's place.
    struct App {
        app: Child,
        sound: Process,
    }

    impl App {
        fn start(hushmic: &Path, settings: &str) -> App {
            let mut app = Command::new(std::env::current_exe().expect("a path"))
                .arg("app")
                .arg(hushmic)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .creation_flags(CREATE_NO_WINDOW.0)
                .spawn()
                .expect("the app");
            let input = app.stdin.as_mut().expect("a pipe");
            input.write_all(settings.as_bytes()).expect("it listens");
            let mut line = String::new();
            let mut out = BufReader::new(app.stdout.take().expect("a pipe"));
            out.read_line(&mut line).expect("the process's number");
            let sound = Process::open(line.trim().parse().expect("a number"));
            App { app, sound }
        }
    }

    fn time(t: &FILETIME) -> Duration {
        let units = u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
        Duration::from_nanos(100 * units)
    }

    fn round(t: Duration) -> Duration {
        Duration::from_millis(t.as_millis() as u64)
    }

    fn middle(sorted: &[f64]) -> Option<f64> {
        sorted.get(sorted.len() / 2).copied()
    }

    /// How long each click took, sorted. A click takes less than a second.
    fn delays(sent: &[i64], heard: &[Piece]) -> Vec<f64> {
        let mut all = Vec::new();
        let mut quiet = RATE;
        for p in heard {
            for v in &p.sound {
                if v.abs() > 0.1 {
                    let click = sent.iter().rfind(|s| **s <= p.at);
                    if let Some(s) = click.filter(|_| quiet > RATE / 10) {
                        all.push(ms(p.at - s));
                    }
                    quiet = 0;
                } else {
                    quiet += 1;
                }
            }
        }
        all.sort_by(f64::total_cmp);
        all
    }

    /// Nothing else that runs gets a processor for that long, Windows' sound
    /// service neither. Says whether Windows allowed it.
    fn hold_every_processor(time: Duration) -> bool {
        let count = std::thread::available_parallelism().map_or(1, usize::from);
        let all = Barrier::new(count);
        // SAFETY: plain calls for this process and its own threads.
        unsafe {
            let me = GetCurrentProcess();
            let usual = GetPriorityClass(me);
            // Whoever may not have it gets less, and is not told.
            let _ = SetPriorityClass(me, REALTIME_PRIORITY_CLASS);
            let held = GetPriorityClass(me) == REALTIME_PRIORITY_CLASS.0;
            std::thread::scope(|s| {
                for k in (0..count).filter(|_| held) {
                    let all = &all;
                    s.spawn(move || {
                        let me = GetCurrentThread();
                        SetThreadAffinityMask(me, 1 << k);
                        let _ = SetThreadPriority(me, THREAD_PRIORITY_TIME_CRITICAL);
                        all.wait();
                        let start = Instant::now();
                        while start.elapsed() < time {
                            std::hint::spin_loop();
                        }
                    });
                }
            });
            let _ = SetPriorityClass(me, PROCESS_CREATION_FLAGS(usual));
            held
        }
    }

    /// Exact zeros in a row, frames.
    fn longest_silence(heard: &[Piece]) -> usize {
        let samples = heard.iter().flat_map(|p| &p.sound);
        let runs = samples.scan(0, |run, v| {
            *run = if *v == 0.0 { *run + 1 } else { 0 };
            Some(*run)
        });
        runs.max().unwrap_or(0)
    }

    /// Finds every break in a sine: what comes next follows from the two
    /// samples before.
    #[derive(Default)]
    struct Check {
        last: [f64; 2],
        seen: usize,
        since: usize,
        /// Exact zeros since the last other sample.
        zeros: usize,
        /// When the program had the packets with them.
        breaks: Vec<i64>,
        /// Silence after which the sine goes on where it stopped: when, and
        /// how many samples.
        pauses: Vec<(i64, usize)>,
        /// Those the program's own recording is to blame for.
        own: usize,
    }

    impl Check {
        fn see(&mut self, p: &Piece) {
            let turn = 2.0 * (std::f64::consts::TAU * TURN).cos();
            // Level with the sine's own steps of 0.07: a missing sample is
            // seen, the queue's slow corrections are not.
            let fits = |[a, b]: [f64; 2], v: f64| (v - turn * b + a).abs() < 0.01;
            self.own += usize::from(p.gap);
            for v in &p.sound {
                let v = f64::from(*v);
                self.seen += 1;
                self.since += 1;
                if v == 0.0 && self.zeros < RATE / 10 {
                    self.zeros += 1;
                    continue;
                }
                // The sine itself has a zero now and then.
                let (zeros, mut last, mut whole) = (self.zeros, self.last, true);
                for _ in 0..zeros {
                    whole &= fits(last, 0.0);
                    last = [last[1], 0.0];
                }
                whole &= fits(last, v);
                if !whole {
                    last = self.last;
                    if zeros > 0 && fits(last, v) {
                        self.pauses.push((p.at, zeros));
                    } else if self.seen > 2 && self.since > RATE / 50 {
                        self.breaks.push(p.at);
                        self.since = 0;
                    }
                }
                self.last = [last[1], v];
                self.zeros = 0;
            }
        }
    }

    /// Threads that keep every processor busy; and one more on each, as
    /// urgent as the sound's, that wakes every millisecond. When that one is
    /// late, the computer itself stood still: a virtual one does while its
    /// host has other things to do.
    struct Busy {
        on: Arc<AtomicBool>,
        threads: usize,
        stood: Receiver<(i64, i64)>,
    }

    impl Busy {
        fn start() -> Busy {
            let threads = std::thread::available_parallelism().map_or(16, |n| n.get());
            let on = Arc::new(AtomicBool::new(true));
            let (tell, stood) = channel();
            for k in 0..threads {
                let busy = Arc::clone(&on);
                std::thread::spawn(move || {
                    let mut x = 1u64;
                    while busy.load(Relaxed) {
                        x = std::hint::black_box(x.wrapping_mul(6_364_136_223_846_793_005) + 1);
                    }
                });
                let (watch, tell) = (Arc::clone(&on), tell.clone());
                std::thread::spawn(move || {
                    // SAFETY: a plain call for this thread.
                    unsafe { SetThreadAffinityMask(GetCurrentThread(), 1 << k) };
                    let _pro = ProAudio::enter();
                    let mut last = now();
                    while watch.load(Relaxed) {
                        std::thread::sleep(Duration::from_millis(1));
                        let t = now();
                        // The engine may have it for up to 3 ms. The cable
                        // wants more every 5 ms.
                        if ms(t - last) > 5.0 {
                            let _ = tell.send((last, t - last));
                        }
                        last = t;
                    }
                });
            }
            Busy { on, threads, stood }
        }

        /// How many threads they were, and when and how long a processor
        /// stood still.
        fn end(self) -> (usize, Vec<(i64, i64)>) {
            self.on.store(false, Relaxed);
            (self.threads, self.stood.iter().collect())
        }
    }

    /// A program that plays into the cable, until it is let go.
    struct Plays(Worker);

    impl Drop for Plays {
        fn drop(&mut self) {
            self.0.stop();
            assert!(self.0.over_within(secs(5.0)), "its stream hangs");
        }
    }

    fn plays(id: &str, alone: bool, mut make: impl FnMut(&mut [f32]) + Send + 'static) -> Plays {
        let id = id.to_string();
        let (tell, plays) = channel();
        let worker = Worker::start("other", move |sign| {
            let _com = Com::enter();
            let mut run = |tell: &Sender<()>| -> Result<(), Error> {
                let device = device(&id)?;
                let mut stream = match alone {
                    true => Render::alone(&device),
                    false => Render::beside(&device),
                }?;
                let _pro = ProAudio::enter();
                stream.silence()?;
                stream.start()?;
                let _ = tell.send(());
                while sign.wait_for(stream.wants(), secs(1.0)) != Woken::Stop {
                    stream.fill(&mut make)?;
                }
                Ok(())
            };
            if let Err(e) = run(&tell) {
                println!("(the program that plays: {e})");
            }
        });
        let _ = plays.recv_timeout(secs(5.0));
        Plays(worker.expect("a thread"))
    }

    struct Process(Owned<HANDLE>);

    impl Process {
        fn open(pid: u32) -> Process {
            use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
            // SAFETY: a plain call; the handle is ours.
            let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) };
            // SAFETY: as above.
            Process(unsafe { Owned::new(h.expect("the sound process")) })
        }

        fn ends(&self, within: Duration) -> bool {
            // SAFETY: a live handle.
            unsafe { WaitForSingleObject(*self.0, within.as_millis() as u32).0 == 0 }
        }
    }

    // --- Windows' sound service ---------------------------------------------------------

    /// The one that runs the sound, and the one that knows the devices.
    const SOUND: PCWSTR = w!("Audiosrv");
    const DEVICES: PCWSTR = w!("AudioEndpointBuilder");

    /// They run again when this goes.
    struct Stopped(&'static [PCWSTR]);

    impl Stopped {
        fn now(names: &'static [PCWSTR]) -> windows::core::Result<Stopped> {
            let stopped = Stopped(names);
            for name in names {
                let (_manager, service) = service(*name)?;
                let mut status = SERVICE_STATUS::default();
                // SAFETY: a live handle, and a place for the answer.
                unsafe { ControlService(*service, SERVICE_CONTROL_STOP, &mut status) }?;
                becomes(&service, SERVICE_STOPPED);
            }
            Ok(stopped)
        }
    }

    impl Drop for Stopped {
        fn drop(&mut self) {
            for name in self.0.iter().rev() {
                let Ok((_manager, service)) = service(*name) else {
                    continue;
                };
                // SAFETY: a live handle.
                if let Err(e) = unsafe { StartServiceW(*service, None) } {
                    println!("(cannot start the service: {e})");
                }
                becomes(&service, SERVICE_RUNNING);
            }
        }
    }

    fn service(name: PCWSTR) -> windows::core::Result<(Owned<SC_HANDLE>, Owned<SC_HANDLE>)> {
        let rights = SERVICE_STOP | SERVICE_START | SERVICE_QUERY_STATUS;
        // SAFETY: plain calls; the handles are ours.
        unsafe {
            let manager = Owned::new(OpenSCManagerW(None, None, SC_MANAGER_CONNECT)?);
            let service = Owned::new(OpenServiceW(*manager, name, rights)?);
            Ok((manager, service))
        }
    }

    fn becomes(service: &Owned<SC_HANDLE>, state: SERVICE_STATUS_CURRENT_STATE) {
        let start = Instant::now();
        let mut status = SERVICE_STATUS::default();
        while start.elapsed() < secs(20.0) {
            // SAFETY: a live handle, and a place for the answer.
            let asked = unsafe { QueryServiceStatus(**service, &mut status) };
            if asked.is_ok() && status.dwCurrentState == state {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        println!("(a service does not get where it should)");
    }

    // --- the start ------------------------------------------------------------------------

    /// Plays the app for `kill`: starts the sound process, hands on what it
    /// is told, and says its number.
    fn app(hushmic: &str) -> i32 {
        let mut child = Command::new(hushmic)
            .arg("live-engine")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .expect("the sound process");
        println!("{}", child.id());
        let (mut out, mut err) = (child.stdout.take(), child.stderr.take());
        std::thread::spawn(move || std::io::copy(out.as_mut()?, &mut std::io::sink()).ok());
        std::thread::spawn(move || std::io::copy(err.as_mut()?, &mut std::io::sink()).ok());
        let mut input = child.stdin.take().expect("a pipe");
        for line in std::io::stdin().lines().map_while(Result::ok) {
            input
                .write_all(format!("{line}\n").as_bytes())
                .expect("it listens");
        }
        drop(input);
        i32::from(child.wait().is_err())
    }

    /// Takes all the memory that is left, and uses it round after round until
    /// its input ends.
    fn eat() -> i32 {
        std::thread::spawn(|| {
            let _ = std::io::stdin().read(&mut [0]);
            std::process::exit(0);
        });
        const BLOCK: usize = 32 << 20;
        let mut all: Vec<Vec<u8>> = Vec::new();
        let mut full = false;
        loop {
            let mut left = MEMORYSTATUSEX {
                dwLength: size_of::<MEMORYSTATUSEX>() as u32,
                ..Default::default()
            };
            // SAFETY: a place that says its size.
            unsafe { GlobalMemoryStatusEx(&mut left) }.expect("numbers");
            // Not the last that Windows can promise: others would fail, not
            // wait.
            let more = left.ullAvailPhys > BLOCK as u64 && left.ullAvailPageFile > 128 << 20;
            let mut block = Vec::new();
            if more && block.try_reserve_exact(BLOCK).is_ok() {
                block.resize(BLOCK, 1);
                all.push(block);
                // Windows takes it from the others then.
                let _ = process::keep_memory((all.len() + 1) * BLOCK);
            } else if !full {
                full = true;
                println!("{} MB", (all.len() * BLOCK) >> 20);
            }
            for page in all.iter_mut().flat_map(|b| b.iter_mut().step_by(4096)) {
                *std::hint::black_box(page) = 2;
            }
        }
    }

    /// What "all" does, and how often where that can be said.
    const ALL: [(&str, u64); 20] = [
        ("delay", 0),
        ("modes", 0),
        ("mute", 0),
        ("unmute", 0),
        ("first", 0),
        ("reopen", 0),
        ("shared", 0),
        ("output", 0),
        ("player", 0),
        ("mic", 0),
        ("off", 0),
        ("stall", 0),
        ("hang", 0),
        ("service", 0),
        ("held", 0),
        ("memory", 0),
        ("end", 100),
        ("kill", 20),
        ("many", 1000),
        ("load", 300),
    ];
    /// "first" ends with this one.
    const IDLE: (&str, u64) = ("idle", 0);
    const FOLLOW: (&str, u64) = ("follow", 60);
    const CABLE: (&str, u64) = ("cable", 300);
    const TIGHT: (&str, u64) = ("tight", 120);

    pub fn main() -> i32 {
        let args: Vec<String> = std::env::args().skip(1).collect();
        match args.first().map(String::as_str) {
            Some("live-engine") => return process::run(),
            Some("app") => return app(&args[1]),
            Some("eat") => return eat(),
            _ => {}
        }
        let models = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/models");
        let mut options = Options {
            hushmic: PathBuf::new(),
            models: models.into(),
            output: Output::VbCable,
            cable_shared: false,
            log: false,
        };
        let mut cases: Vec<(&str, u64)> = Vec::new();
        let mut args = args.into_iter().peekable();
        while let Some(a) = args.next() {
            match a.as_str() {
                "--usb" => options.output = Output::UsbMic,
                "--cable-shared" => options.cable_shared = true,
                "--log" => options.log = true,
                "--models" => options.models = args.next().unwrap_or_default().into(),
                "all" => cases.extend(ALL),
                a => {
                    let mut known = ALL.into_iter().chain([IDLE, FOLLOW, CABLE, TIGHT]);
                    let Some((case, times)) = known.find(|c| c.0 == a) else {
                        eprintln!("{a}? See the top of examples/live-lab.rs");
                        return 2;
                    };
                    let number = args.next_if(|a| times > 0 && a.parse::<u64>().is_ok());
                    let number = number.and_then(|n| n.parse().ok());
                    cases.push((case, number.unwrap_or(times)));
                }
            }
        }
        // COM stays as long as this thread does.
        let _com = Com::enter();
        options.hushmic = hushmic();
        let mut rig = None;
        for (case, n) in cases {
            if case == FOLLOW.0 {
                follow(options.clone(), Duration::from_secs(n));
                continue;
            }
            let rig = rig.get_or_insert_with(|| Rig::new(options.clone()));
            match case {
                "delay" => rig.delay(),
                "modes" => rig.modes(),
                "mute" => rig.mute(),
                "unmute" => rig.unmute(),
                "first" => rig.first(),
                "idle" => {
                    let mut sound = rig.sound();
                    rig.idle(&mut sound);
                }
                "reopen" => rig.reopen(),
                "shared" => rig.shared(),
                "output" => rig.output(),
                "player" => rig.player(),
                "mic" => rig.mic(),
                "off" => rig.off(),
                "stall" => rig.stall(),
                "hang" => rig.hang(),
                "service" => rig.service(),
                "held" => rig.held(),
                "memory" => rig.memory(),
                "tight" => rig.tight(Duration::from_secs(n)),
                "load" => rig.load(Duration::from_secs(n)),
                "cable" => rig.cable(Duration::from_secs(n)),
                "many" => rig.many(n as usize),
                "end" => rig.end(n as usize),
                _ => rig.kill(n as usize),
            }
        }
        i32::from(FAILED.load(Relaxed) > 0)
    }
}
