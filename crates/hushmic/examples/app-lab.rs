// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! A rig around the whole app, for a real Windows with VB-CABLE and the
//! usbip-win2 driver. It plugs in a test microphone, starts HushMic without
//! a window and with a home folder of its own, gives it orders on the
//! command line as a user does, and plays the other program that records
//! HushMic's microphone. Each case prints one line per result.
//!
//! ```text
//! app-lab HUSHMIC.EXE [--way usb-mic|vb-cable] [--voice FILE] [--watch] [CASE...]
//!
//! choose     a microphone by its name, until its sound is there
//! begin      how soon and how the sound begins, and that a mute counts from
//!            the first moment on
//! noise      how much of white noise is left, and of a voice (--voice)
//! mute       exact zeros, how soon, and back
//! model      the other model, while a program records
//! kill       the sound process is killed, while a program records
//! hang       it stands still while nobody records, and that is noticed; then
//!            only the thread that takes orders does, and a mute counts
//! unplug     the chosen microphone goes, and comes back
//! default    the microphone is the system default, which moves
//! both       another program records the microphone itself as well
//! other      the other way out and back
//! off        off and on again
//! alone      only the window listens, HushMic is muted and unmuted, and then a
//!            program records: how soon it hears something, both ways out
//! check      `hushmic miccheck` beside a muted call, whatever Windows'
//!            default output is (needs --voice): the call hears nothing.
//!            Only with VB-CABLE, which can be that output
//! level      the first run's level is that of the microphone HushMic takes
//! idle       what the two processes cost while nobody records
//! quit       nothing is left
//! ```
//!
//! The way out is the HushMic microphone unless `--way` says otherwise. Its
//! microphone is unplugged whenever its process ends, so a program has to
//! begin again after `kill`, `hang` and `off`; VB-CABLE's stays.
//!
//! Without a case: all of them, in some eight minutes. `--watch` prints
//! every change of the app's state as it comes. The exit code is the number
//! of results that are not as they should be.

#[cfg(not(windows))]
fn main() {
    eprintln!("app-lab: only on Windows");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    std::process::exit(windows_only::main());
}

#[cfg(windows)]
mod windows_only {
    use hushmic::appstate::{AppState, Phase};
    use hushmic::files::decode::Decoder;
    use hushmic::miccheck::keepalive::KeepAlive;
    use hushmic::miccheck::probe::{target, LevelProbe, ProbeState};
    use hushmic::watch::Feed;
    use hushmic_live::defaults::{Defaults, ROLES};
    use hushmic_live::ends::{kind, End, Kind, State};
    use hushmic_live::proto::Output;
    use hushmic_live::win::com::{enumerator, wide, At, Com};
    use hushmic_live::win::wasapi::{Capture, Render};
    use hushmic_live::win::worker::{Woken, Worker};
    use hushmic_live::win::{devices, policy, Error};
    use hushmic_usbmic::{Identity, Mic, Source};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicU8, Ordering::*};
    use std::sync::mpsc::{channel, Receiver};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use windows::core::PCWSTR;
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32NextW, Thread32Next, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS, TH32CS_SNAPTHREAD, THREADENTRY32,
    };
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, GetThreadTimes, OpenProcess, OpenThread, SuspendThread, TerminateProcess,
        CREATE_NO_WINDOW, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
        THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
    };

    const RATE: usize = 48_000;
    const CASES: [&str; 17] = [
        "choose", "begin", "noise", "mute", "model", "kill", "hang", "unplug", "default", "both",
        "other", "off", "alone", "check", "level", "idle", "quit",
    ];

    fn secs(s: f64) -> Duration {
        Duration::from_secs_f64(s)
    }

    fn ms(t: Duration) -> f64 {
        t.as_secs_f64() * 1000.0
    }

    // --- the microphone -----------------------------------------------------

    #[derive(Clone, Copy, PartialEq)]
    enum Signal {
        /// 1 kHz at half of full scale.
        Sine,
        Noise,
        Voice,
    }

    #[derive(Default)]
    struct Heard {
        signal: AtomicU8,
        voice: Vec<f32>,
    }

    struct Ears {
        heard: Arc<Heard>,
        at: usize,
        random: u32,
    }

    impl Source for Ears {
        fn listened(&mut self, _: bool) {}

        fn fill(&mut self, out: &mut [i16]) {
            let signal = self.heard.signal.load(Relaxed);
            for out in out {
                let v = if signal == Signal::Sine as u8 {
                    (self.at as f32 / 48.0 * std::f32::consts::TAU).sin() / 2.0
                } else if signal == Signal::Noise as u8 {
                    self.random ^= self.random << 13;
                    self.random ^= self.random >> 17;
                    self.random ^= self.random << 5;
                    (self.random as i32 as f64 / 2f64.powi(33)) as f32
                } else {
                    self.heard.voice[self.at % self.heard.voice.len()]
                };
                *out = (v * 32_767.0) as i16;
                self.at = (self.at + 1) % (RATE * 3600);
            }
        }
    }

    struct TestMic {
        heard: Arc<Heard>,
        mic: Option<Mic>,
        id: String,
        name: String,
    }

    impl TestMic {
        fn plug(voice: Vec<f32>) -> TestMic {
            let signal = AtomicU8::default();
            let mut t = TestMic {
                heard: Arc::new(Heard { signal, voice }),
                mic: None,
                id: String::new(),
                name: String::new(),
            };
            t.back();
            // Shortly after a microphone's settings have changed Windows ends
            // its streams, also one that was opened since. That is over when
            // one stays.
            for _ in 0..5 {
                let program = Program::records(&t.id, false);
                program.hears(secs(1.0));
                if !program.hears(secs(0.2)).is_empty() {
                    break;
                }
            }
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
            (self.id, self.name) = (mic.endpoint().0.into(), mic.endpoint().1.into());
            self.mic = Some(mic);
        }

        fn away(&mut self) {
            self.mic = None;
        }

        fn hears(&self, signal: Signal) {
            self.heard.signal.store(signal as u8, Relaxed);
        }
    }

    // --- the program that records -------------------------------------------

    struct Program {
        worker: Worker,
        pieces: Receiver<Vec<f32>>,
        started: Instant,
    }

    impl Program {
        /// `raw`: without Windows' effects, where the device can do that.
        fn records(id: &str, raw: bool) -> Program {
            let (tell, pieces) = channel();
            let id = id.to_string();
            let started = Instant::now();
            let worker = Worker::start("program", move |sign| {
                let _com = Com::enter();
                let run = || -> Result<(), Error> {
                    let name = wide(&id);
                    // SAFETY: a NUL-terminated id.
                    let device = unsafe { enumerator()?.GetDevice(PCWSTR(name.as_ptr())) };
                    let device = device.at("IMMDeviceEnumerator::GetDevice")?;
                    let mut stream = Capture::open(&device, raw)?;
                    stream.start()?;
                    while sign.wait_for(stream.came(), secs(1.0)) != Woken::Stop {
                        stream.read(|p| {
                            let silent = || vec![0.0; p.frames];
                            let _ = tell.send(p.sound.map_or_else(silent, <[f32]>::to_vec));
                        })?;
                    }
                    Ok(())
                };
                if let Err(e) = run() {
                    println!("(the program that records: {e})");
                }
            });
            Program {
                worker: worker.expect("a thread"),
                pieces,
                started,
            }
        }

        /// What it hears in that time.
        fn hears(&self, time: Duration) -> Vec<f32> {
            let end = Instant::now() + time;
            let mut all = Vec::new();
            while let Some(left) = end.checked_duration_since(Instant::now()) {
                match self.pieces.recv_timeout(left) {
                    Ok(p) => all.extend(p),
                    Err(_) => std::thread::sleep(left.min(secs(0.01))),
                }
            }
            all
        }

        /// How long until it hears something that is `so`, from now on.
        fn until(&self, within: Duration, so: impl Fn(&[f32]) -> bool) -> Option<Duration> {
            let begun = Instant::now();
            while begun.elapsed() < within {
                if self.pieces.recv_timeout(within).is_ok_and(|p| so(&p)) {
                    return Some(begun.elapsed());
                }
            }
            None
        }

        /// How long after its start it hears the sine and goes on hearing it:
        /// the first 30 ms of a new stream into VB-CABLE have holes.
        fn first_sound(&self) -> Option<Duration> {
            let mut since = None;
            while self.started.elapsed() < secs(15.0) {
                let Ok(p) = self.pieces.recv_timeout(secs(1.0)) else {
                    continue;
                };
                let now = self.started.elapsed();
                if !loud(&p) || longest_quiet(&p) > 0.0 {
                    since = None;
                } else if now - *since.get_or_insert(now) > secs(0.05) {
                    return since;
                }
            }
            None
        }

        fn catches_up(&self) {
            while self.pieces.try_recv().is_ok() {}
        }
    }

    impl Drop for Program {
        fn drop(&mut self) {
            self.worker.stop();
            self.worker.over_within(secs(5.0));
        }
    }

    fn loud(p: &[f32]) -> bool {
        p.iter().any(|v| v.abs() > 0.1)
    }

    fn zero(p: &[f32]) -> bool {
        !p.is_empty() && p.iter().all(|v| *v == 0.0)
    }

    /// dBFS.
    fn level(sound: &[f32]) -> f64 {
        let sum: f64 = sound.iter().map(|v| f64::from(*v).powi(2)).sum();
        10.0 * (sum / sound.len().max(1) as f64 + 1e-12).log10()
    }

    /// The longest stretch without the sine, in ms; 0: none of a whole one.
    /// Less than 20 ms of sound do not end it: when a stream into VB-CABLE
    /// breaks off, some ms of it are heard once more a little later.
    fn longest_quiet(sound: &[f32]) -> f64 {
        const ONE: usize = RATE / 1000;
        let (mut quiet, mut all) = (0, Vec::<(usize, usize)>::new());
        for (k, v) in sound.iter().enumerate() {
            quiet = if v.abs() > 0.02 { 0 } else { quiet + 1 };
            if quiet < ONE {
                continue;
            }
            let begin = k + 1 - quiet;
            match all.last_mut() {
                Some((_, end)) if begin < *end + 20 * ONE => *end = k,
                _ => all.push((begin, k)),
            }
        }
        let longest = all.iter().map(|(begin, end)| end + 1 - begin).max();
        longest.unwrap_or(0) as f64 / ONE as f64
    }

    // --- Windows' default devices --------------------------------------------

    /// The outputs that are there, and which devices Windows has as its
    /// defaults. Puts all of it back.
    struct Outputs {
        all: Vec<End>,
        chosen: Defaults,
    }

    impl Outputs {
        fn now() -> Outputs {
            Outputs {
                all: there(),
                chosen: policy::defaults().expect("the default devices"),
            }
        }

        /// One after the other: when the last one goes, Windows takes the
        /// one before it.
        fn choose(&self, ids: &[&str]) {
            for id in ids {
                let want = Defaults {
                    play: [0; ROLES].map(|_| Some(id.to_string())),
                    record: self.chosen.record.clone(),
                };
                policy::give_back(&want, |_| true).expect("another default output");
            }
        }

        fn choose_microphone(&self, id: &str) {
            let want = Defaults {
                play: self.chosen.play.clone(),
                record: [0; ROLES].map(|_| Some(id.to_string())),
            };
            policy::give_back(&want, |_| true).expect("another default microphone");
        }
    }

    impl Drop for Outputs {
        fn drop(&mut self) {
            let end = Instant::now() + secs(10.0);
            loop {
                let there = there();
                let off = |e: &&End| !there.iter().any(|t| t.id == e.id);
                let off: Vec<_> = self.all.iter().filter(off).collect();
                for e in &off {
                    let _ = policy::switch(&e.id, true);
                }
                let _ = policy::give_back(&self.chosen, |_| true);
                if off.is_empty() && policy::defaults().as_ref() == Ok(&self.chosen) {
                    return;
                }
                if Instant::now() > end {
                    println!("NOT PUT BACK: {off:?} are off, {:?}", policy::defaults());
                    return;
                }
                std::thread::sleep(secs(0.2));
            }
        }
    }

    fn there() -> Vec<End> {
        let on = |e: &End| !e.records && e.state == State::Active;
        devices::facts().ends.into_iter().filter(on).collect()
    }

    /// A program that has a stream open on an output and plays nothing, as a
    /// browser does: HushMic cannot have the cable for itself then.
    fn plays_silence(id: &str) -> Worker {
        let id = id.to_string();
        let (tell, plays) = channel();
        let worker = Worker::start("browser", move |sign| {
            let _com = Com::enter();
            let run = || -> Result<(), Error> {
                let mut stream = Render::to_ears(&devices::output(&id)?, 2)?;
                let mut silence = |out: &mut [f32]| out.fill(0.0);
                stream.fill(&mut silence)?;
                stream.start()?;
                let _ = tell.send(());
                while sign.wait_for(stream.wants(), secs(1.0)) != Woken::Stop {
                    stream.fill(&mut silence)?;
                }
                Ok(())
            };
            if let Err(e) = run() {
                println!("(the program that plays silence: {e})");
            }
        });
        plays.recv().expect("it plays its silence");
        worker.expect("a thread")
    }

    // --- HushMic ------------------------------------------------------------

    struct App {
        exe: PathBuf,
        home: PathBuf,
        child: Child,
        feed: Feed,
    }

    impl App {
        fn start(exe: PathBuf) -> App {
            let home = std::env::temp_dir().join(format!("app-lab-{}", std::process::id()));
            std::fs::create_dir_all(&home).expect("a home folder");
            let log = std::fs::File::create(home.join("stderr")).expect("a log");
            let child = App::command(&exe, &home)
                .arg("--headless")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(log)
                .spawn()
                .expect("HushMic starts");
            let feed = Feed::connect(home.join("run").join("hushmic-control.sock"), || {});
            App {
                exe,
                home,
                child,
                feed,
            }
        }

        fn command(exe: &PathBuf, home: &PathBuf) -> Command {
            let mut c = Command::new(exe);
            c.env("HUSHMIC_HOME", home).creation_flags(CREATE_NO_WINDOW);
            c
        }

        /// `hushmic WORDS`: its exit code and all it says.
        fn says(&self, words: &[&str]) -> (i32, String) {
            let out = App::command(&self.exe, &self.home).args(words).output();
            let out = out.expect("the command runs");
            let text = [out.stdout, out.stderr].concat();
            let text = String::from_utf8_lossy(&text).trim_end().to_string();
            (out.status.code().unwrap_or(-1), text)
        }

        fn does(&self, words: &[&str]) -> String {
            let (code, text) = self.says(words);
            assert_eq!(code, 0, "hushmic {words:?}: {text}");
            text
        }

        /// How long until its state is `so`.
        fn until(&self, within: Duration, so: impl Fn(&AppState) -> bool) -> Option<Duration> {
            let begun = Instant::now();
            while begun.elapsed() < within {
                if self.feed.latest().is_some_and(|s| so(&s)) {
                    return Some(begun.elapsed());
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            None
        }

        /// The sound process: the app's only child here.
        fn sound_process(&self) -> Option<u32> {
            let mut children = children(self.child.id()).into_iter();
            children.find_map(|(pid, name)| (name == "hushmic.exe").then_some(pid))
        }

        fn crash_notes(&self) -> usize {
            let logs = std::fs::read_dir(self.home.join("state").join("logs"));
            let names = logs.into_iter().flatten().flatten().map(|e| e.file_name());
            let notes = names.filter(|n| n.to_string_lossy().starts_with("crash-"));
            notes.count()
        }
    }

    impl Drop for App {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = std::fs::remove_dir_all(&self.home);
        }
    }

    fn open(pid: u32, rights: u32) -> Option<OwnedHandle> {
        // SAFETY: a plain call; the handle is ours if there is one.
        let h = unsafe { OpenProcess(rights, 0, pid) };
        (!h.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(h) })
    }

    /// The processes it started that still run.
    fn children(pid: u32) -> Vec<(u32, String)> {
        // SAFETY: a new list, closed with the value.
        let list = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        let list = unsafe { OwnedHandle::from_raw_handle(list) };
        // SAFETY: plain data; it says its size.
        let mut p: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        p.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut all = Vec::new();
        // SAFETY: an open list and room for an entry.
        while unsafe { Process32NextW(list.as_raw_handle(), &mut p) } != 0 {
            if p.th32ParentProcessID == pid {
                let name = String::from_utf16_lossy(&p.szExeFile);
                let name = name.split('\0').next().unwrap_or_default().to_string();
                all.push((p.th32ProcessID, name));
            }
        }
        all
    }

    fn open_thread(id: u32, rights: u32) -> Option<OwnedHandle> {
        // SAFETY: a plain call; the handle is ours if there is one.
        let h = unsafe { OpenThread(rights, 0, id) };
        (!h.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(h) })
    }

    /// The threads of a process; the one it began with is the first.
    fn threads(pid: u32) -> Vec<OwnedHandle> {
        // SAFETY: a new list, closed with the value.
        let list = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        let list = unsafe { OwnedHandle::from_raw_handle(list) };
        // SAFETY: plain data; it says its size.
        let mut t: THREADENTRY32 = unsafe { std::mem::zeroed() };
        t.dwSize = size_of::<THREADENTRY32>() as u32;
        let mut all = Vec::new();
        // SAFETY: an open list and room for an entry.
        while unsafe { Thread32Next(list.as_raw_handle(), &mut t) } != 0 {
            let rights = THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION;
            let of_it = t.th32OwnerProcessID == pid;
            let Some(h) = of_it.then(|| open_thread(t.th32ThreadID, rights)).flatten() else {
                continue;
            };
            // SAFETY: plain data, an open handle, and four places.
            let mut times: [FILETIME; 4] = unsafe { std::mem::zeroed() };
            let [made, a, b, c] = &mut times;
            unsafe { GetThreadTimes(h.as_raw_handle(), made, a, b, c) };
            all.push((made.dwHighDateTime, made.dwLowDateTime, h));
        }
        all.sort_by_key(|(high, low, _)| (*high, *low));
        all.into_iter().map(|(_, _, h)| h).collect()
    }

    fn hold(threads: &[OwnedHandle]) {
        for t in threads {
            // SAFETY: an open handle with this right.
            unsafe { SuspendThread(t.as_raw_handle()) };
        }
    }

    /// Processor time so far, and memory that is its own in MB.
    fn costs(pid: u32) -> (Duration, f64) {
        let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION).expect("the process");
        let nothing = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let [mut a, mut b, mut kernel, mut user] = [nothing; 4];
        // SAFETY: an open handle, and four places.
        unsafe { GetProcessTimes(h.as_raw_handle(), &mut a, &mut b, &mut kernel, &mut user) };
        let time = |t: FILETIME| {
            let units = u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
            Duration::from_nanos(100 * units)
        };
        // SAFETY: plain data, and a place of the size that is named.
        let mut m: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
        let size = size_of_val(&m) as u32;
        let place = (&raw mut m).cast::<PROCESS_MEMORY_COUNTERS>();
        unsafe { K32GetProcessMemoryInfo(h.as_raw_handle(), place, size) };
        (
            time(kernel) + time(user),
            m.PrivateUsage as f64 / 1_048_576.0,
        )
    }

    // --- the cases ------------------------------------------------------------

    /// What there is beside a mic check. A call has HushMic's microphone from
    /// the beginning, and HushMic has the cable for itself, unless it says
    /// otherwise.
    #[derive(Clone, Copy, Default)]
    struct Beside<'a> {
        /// Windows' default output, in words.
        default: &'a str,
        /// It and, before it, those Windows takes when it goes.
        chosen: &'a [&'a str],
        /// It goes while the check plays.
        goes: bool,
        shared: bool,
        /// Another program has the cable open.
        open: bool,
        /// The call begins while the check plays.
        late: bool,
    }

    impl std::fmt::Display for Beside<'_> {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "the default is {}", self.default)?;
            for (is, what) in [
                (self.shared, ", the cable is shared"),
                (self.open, ", another program has the cable open"),
                (self.late, ", the call begins later"),
            ] {
                f.write_str(if is { what } else { "" })?;
            }
            Ok(())
        }
    }

    struct Lab {
        app: App,
        mic: TestMic,
        way: Output,
        /// HushMic's microphone there, for other programs.
        own: String,
        bad: i32,
    }

    impl Lab {
        /// One result; `good`: it is as it should be.
        fn say(&mut self, good: bool, text: String) {
            println!("{}{text}", if good { "" } else { "NOT GOOD: " });
            self.bad += i32::from(!good);
        }

        /// How long something took, and the most it may.
        fn took(&mut self, what: &str, time: Option<Duration>, most: f64) {
            match time {
                Some(t) => self.say(ms(t) <= most, format!("{what}: {:.0} ms", ms(t))),
                None => self.say(false, format!("{what}: never")),
            }
        }

        fn records(&self) -> Program {
            Program::records(&self.own, false)
        }

        /// The process of the way out ended, and another one runs: until
        /// programs can record HushMic again.
        fn comes_back(&mut self) {
            if self.way == Output::UsbMic {
                let there =
                    |s: &AppState| s.engine.phase == Phase::Ready && s.outputs.microphone.is_some();
                // The last word of the one before.
                self.app.until(secs(0.5), |s| !there(s));
                let back = self.app.until(secs(10.0), there);
                self.took("the microphone is there again", back, 3000.0);
            }
        }

        /// The chosen microphone hears the sine, and it comes out as it is.
        fn plain(&self) {
            self.mic.hears(Signal::Sine);
            self.app.does(&["mode", "bypass"]);
        }

        fn run(&mut self, case: &str) {
            println!("--- {case}");
            match case {
                "choose" => self.choose(),
                "begin" => self.begin(),
                "noise" => self.noise(),
                "mute" => self.mute(),
                "model" => self.model(),
                "kill" => self.kill(),
                "hang" => self.hang(),
                "unplug" => self.unplug(),
                "default" => self.default(),
                "both" => self.both(),
                "other" => self.other(),
                "off" => self.off(),
                "alone" => self.alone(),
                "check" => self.check(),
                "level" => self.level(),
                "idle" => self.idle(),
                _ => self.quit(),
            }
        }

        /// What a program heard soon after it began to record: all of it.
        /// VB-CABLE leaves out some 10 ms then, now and again: in 5 of 110
        /// with a sine played into it and no HushMic. So there the sound
        /// process is asked for its own count, which it tells every 10 s.
        fn unbroken(&mut self, program: &Program, heard: &[f32]) {
            const ITS_OWN: f64 = 12.0;
            let quiet = longest_quiet(heard);
            let (mut good, mut text) = (quiet < 1.0, String::new());
            if !good {
                program.hears(secs(11.0));
                let (_, all) = self.app.says(&["--doctor"]);
                let counted = all.lines().find(|l| l.contains("since sound flows"));
                text = format!("; {}", counted.unwrap_or("nothing counted").trim());
                good = self.way == Output::VbCable
                    && quiet < ITS_OWN
                    && text.contains(": 0 gaps, 0 lost");
            }
            self.say(good, format!("then: longest quiet {quiet:.1} ms{text}"));
        }

        fn choose(&mut self) {
            let name = self.mic.name.clone();
            let said = self.app.does(&["config", "set", "mic", &name]);
            self.say(said == format!("mic = {name}"), format!("it says: {said}"));
            self.plain();
            std::thread::sleep(secs(1.0));
            let program = self.records();
            let first = program.first_sound();
            self.took("first sound after a program records", first, 500.0);
            let heard = program.hears(secs(3.0));
            let text = format!("3 s: {:.1} dBFS", level(&heard));
            self.say(level(&heard) > -12.0, text);
            self.unbroken(&program, &heard);
            let using = |s: &AppState| s.apps.using.iter().any(|a| a.id == "app-lab");
            let seen = self.app.until(secs(3.0), using);
            self.say(seen.is_some(), "HushMic says which program records".into());
            let status = self.app.does(&["status"]);
            println!("{status}");
        }

        /// The microphone stays open for 10 s after the last program let go.
        fn begin(&mut self) {
            self.plain();
            for (what, pause) in [("closed", 12.0), ("open", 1.0), ("closed", 12.0)] {
                std::thread::sleep(secs(pause));
                let program = self.records();
                let first = program.first_sound();
                self.took(&format!("{what} before: first sound"), first, 500.0);
                let heard = program.hears(secs(1.0));
                self.unbroken(&program, &heard);
            }
            std::thread::sleep(secs(12.0));
            self.app.does(&["mode", "mute"]);
            let heard = self.records().hears(secs(1.5));
            let left = heard.iter().filter(|v| **v != 0.0).count();
            // VB-CABLE keeps the last sample it took over while a program
            // recorded and begins its next stream with that one, whatever was
            // played in between.
            let its_own = usize::from(self.way == Output::VbCable);
            let text = format!(
                "muted meanwhile: {} samples, {left} are not zero ({its_own} may be the cable's)",
                heard.len()
            );
            self.say(left <= its_own && heard.len() > RATE, text);
        }

        fn noise(&mut self) {
            let program = self.records();
            let mut heard = Vec::new();
            for (signal, mode) in [
                (Signal::Noise, "bypass"),
                (Signal::Noise, "suppress"),
                (Signal::Voice, "bypass"),
                (Signal::Voice, "suppress"),
            ] {
                if signal == Signal::Voice && self.mic.heard.voice.is_empty() {
                    continue;
                }
                self.mic.hears(signal);
                self.app.does(&["mode", mode]);
                program.hears(secs(2.0));
                heard.push(level(&program.hears(secs(4.0))));
            }
            let text = format!("white noise: {:.1} dBFS, cleaned {:.1}", heard[0], heard[1]);
            self.say(heard[0] - heard[1] > 25.0, text);
            if let [_, _, raw, clean] = heard[..] {
                let text = format!("a voice in noise: {raw:.1} dBFS, cleaned {clean:.1}");
                self.say(raw - clean < 12.0 && clean > -45.0, text);
            }
        }

        fn mute(&mut self) {
            self.plain();
            let program = self.records();
            program.first_sound();
            program.hears(secs(0.5));
            for (word, what) in [("mute", "silent"), ("bypass", "audible")] {
                program.catches_up();
                let begun = Instant::now();
                self.app.does(&["mode", word]);
                let told = begun.elapsed();
                let so = |p: &[f32]| if word == "mute" { zero(p) } else { loud(p) };
                program.until(secs(3.0), so);
                let text = format!("{what} after `hushmic mode {word}` was typed");
                self.took(&text, Some(begun.elapsed()), 400.0);
                println!("(the command itself: {:.0} ms)", ms(told));
                if word == "mute" {
                    program.hears(secs(0.2));
                    let rest = program.hears(secs(3.0));
                    let left = rest.iter().filter(|v| **v != 0.0).count();
                    let text = format!("muted: {} samples, {left} are not zero", rest.len());
                    self.say(left == 0 && rest.len() > 2 * RATE, text);
                }
            }
        }

        fn model(&mut self) {
            self.plain();
            let program = self.records();
            program.first_sound();
            program.hears(secs(0.5));
            for model in ["light", "quality"] {
                self.app.does(&["config", "set", "model", model]);
                let quiet = longest_quiet(&program.hears(secs(3.0)));
                let text = format!("to the {model} model: longest quiet {quiet:.0} ms");
                self.say(quiet < 300.0, text);
            }
        }

        fn kill(&mut self) {
            self.plain();
            let program = self.records();
            program.first_sound();
            program.hears(secs(0.5));
            let notes = self.app.crash_notes();
            let old = self.app.sound_process().expect("a sound process");
            let h = open(old, PROCESS_TERMINATE).expect("it can be ended");
            // SAFETY: an open handle.
            unsafe { TerminateProcess(h.as_raw_handle(), 5) };
            if self.way == Output::VbCable {
                let quiet = longest_quiet(&program.hears(secs(6.0)));
                let text = format!("the sound process was killed: {quiet:.0} ms without sound");
                self.say(quiet < 3000.0, text);
            } else {
                self.comes_back();
                let first = self.records().first_sound();
                self.took("a program records again: first sound", first, 500.0);
            }
            let new = self.app.sound_process();
            self.say(new.is_some_and(|n| n != old), "another one runs".into());
            let there = self.app.crash_notes() - notes;
            self.say(there == 1, format!("{there} crash note"));
        }

        fn hang(&mut self) {
            self.plain();
            let old = self.app.sound_process().expect("a sound process");
            hold(&threads(old));
            let begun = Instant::now();
            let another = |lab: &Lab, old| lab.app.sound_process().is_some_and(|n| n != old);
            while !another(self, old) && begun.elapsed() < secs(30.0) {
                std::thread::sleep(secs(0.05));
            }
            // Asked every 5 s, and 5 s to answer; 5 s more if the one before
            // it ended within 30 s, as after `kill`.
            let noticed = another(self, old).then(|| begun.elapsed());
            self.took("it hangs: another one runs", noticed, 16_000.0);
            self.comes_back();
            let program = self.records();
            let first = program.first_sound();
            self.took("a program records: first sound", first, 1000.0);

            let old = self.app.sound_process().expect("a sound process");
            hold(&threads(old)[..1]);
            // It owes an answer now.
            self.app.does(&["config", "set", "attn_limit", "50"]);
            program.catches_up();
            let begun = Instant::now();
            self.app.does(&["mode", "mute"]);
            program.until(secs(9.0), zero);
            self.took("mute meanwhile", Some(begun.elapsed()), 400.0);
            while !another(self, old) && begun.elapsed() < secs(30.0) {
                std::thread::sleep(secs(0.05));
            }
            self.say(another(self, old), "another one runs again".into());
            self.comes_back();
            self.app.does(&["config", "set", "attn_limit", "100"]);
        }

        fn unplug(&mut self) {
            self.plain();
            let program = self.records();
            program.first_sound();
            self.mic.away();
            let away = self.app.until(secs(10.0), |s| s.mic.fallback);
            self.took("another microphone stands in", away, 3000.0);
            println!("{}", self.app.does(&["status"]));
            let begun = Instant::now();
            self.mic.back();
            println!("(plugged in again after {:.0} ms)", ms(begun.elapsed()));
            program.catches_up();
            let back = program.until(secs(15.0), loud);
            self.took("its sound is back", back, 8000.0);
            let own = self.app.until(secs(3.0), |s| !s.mic.fallback);
            self.say(own.is_some(), "it is the chosen one again".into());
        }

        /// The microphone is Windows' default, then HushMic's own is: that
        /// one it never records.
        fn default(&mut self) {
            let before = policy::defaults().expect("the default devices");
            self.plain();
            let choose = |id: &str| {
                let mut wanted = before.clone();
                wanted.record = std::array::from_fn(|_| Some(id.to_string()));
                let all = |_: &str| true;
                policy::give_back(&wanted, all).expect("a default device");
            };
            self.app.does(&["config", "set", "mic", "default"]);
            let id = self.mic.id.clone();
            choose(&id);
            let program = self.records();
            let heard = program.first_sound();
            self.took("the default microphone is heard", heard, 3000.0);
            let own = self.own.clone();
            choose(&own);
            std::thread::sleep(secs(1.5));
            let heard = program.hears(secs(1.0));
            let text = format!(
                "HushMic's own is the default now: {:.1} dBFS",
                level(&heard)
            );
            self.say(loud(&heard), text);
            let same = |s: &AppState| s.mic.active.as_ref() == Some(&id);
            let kept = self.app.until(secs(1.0), same);
            self.say(kept.is_some(), "the microphone from before stays".into());
            drop(program);
            let all = |_: &str| true;
            policy::give_back(&before, all).expect("the defaults from before");
            let name = self.mic.name.clone();
            self.app.does(&["config", "set", "mic", &name]);
        }

        /// Each with Windows' effects and without, and each before the other.
        fn both(&mut self) {
            self.plain();
            let words = |raw| if raw { "raw" } else { "as usual" };
            for (ours, theirs) in [(false, false), (false, true), (true, false), (true, true)] {
                self.app
                    .does(&["config", "set", "raw", if ours { "on" } else { "off" }]);
                for first in ["HushMic", "the other program"] {
                    // Until HushMic has let go of the microphone.
                    std::thread::sleep(secs(11.0));
                    let id = self.mic.id.clone();
                    let (us, other) = if first == "HushMic" {
                        let us = self.records();
                        us.first_sound();
                        (us, Program::records(&id, theirs))
                    } else {
                        let other = Program::records(&id, theirs);
                        other.first_sound();
                        (self.records(), other)
                    };
                    std::thread::sleep(secs(1.0));
                    us.catches_up();
                    other.catches_up();
                    let heard = [us, other].map(|p| {
                        let heard = p.hears(secs(1.5));
                        (level(&heard), longest_quiet(&heard))
                    });
                    let good = heard.iter().all(|(db, quiet)| *db > -12.0 && *quiet < 1.0);
                    let [ours, theirs] =
                        [(ours, heard[0]), (theirs, heard[1])].map(|(raw, (db, quiet))| {
                            format!("{} {db:.1} dBFS, longest quiet {quiet:.0} ms", words(raw))
                        });
                    let text = format!("{first} first: HushMic {ours}; the other {theirs}");
                    self.say(good, text);
                }
            }
            self.app.does(&["config", "set", "raw", "off"]);
        }

        /// Another way out: how long until it is there.
        fn way_out(&self, way: Output) -> Option<Duration> {
            self.app.does(&["config", "set", "output", way.as_str()]);
            self.app.until(secs(40.0), |s| {
                s.outputs.chosen == way
                    && s.engine.phase == Phase::Ready
                    && s.outputs.microphone.is_some()
            })
        }

        /// The microphone other programs find there.
        fn microphone(way: Output) -> String {
            let ends = devices::facts().ends;
            let end = ends.iter().find(|e| e.records && kind(e) == Kind::Own(way));
            end.expect("its device").id.clone()
        }

        fn other(&mut self) {
            self.plain();
            let (here, there) = (self.way, other(self.way));
            for (way, sound) in [(there, 1000.0), (here, 500.0)] {
                let name = way.as_str();
                // The cable is there already.
                let most = match way {
                    Output::UsbMic => 10_000.0,
                    Output::VbCable => 3000.0,
                };
                let ready = self.way_out(way);
                self.way = way;
                self.took(&format!("{name} is there"), ready, most);
                println!("{}", self.app.does(&["output"]));
                std::thread::sleep(secs(1.0));
                let program = Program::records(&Lab::microphone(way), false);
                self.took("first sound", program.first_sound(), sound);
                program.hears(secs(1.0));
                let heard = program.hears(secs(3.0));
                self.unbroken(&program, &heard);
            }
        }

        fn off(&mut self) {
            self.plain();
            let program = self.records();
            program.first_sound();
            let said = self.app.does(&["mode", "off"]);
            println!("{said}");
            std::thread::sleep(secs(1.0));
            self.say(
                self.app.sound_process().is_none(),
                "no sound process".into(),
            );
            program.catches_up();
            let heard = program.hears(secs(1.0));
            self.say(
                zero(&heard) || heard.is_empty(),
                "programs hear nothing".into(),
            );
            let begun = Instant::now();
            self.app.does(&["mode", "bypass"]);
            self.comes_back();
            let on = match self.way {
                Output::VbCable => program.until(secs(10.0), loud),
                Output::UsbMic => self.records().first_sound(),
            };
            let on = on.map(|_| begun.elapsed());
            self.took("on again, until it is heard", on, 2000.0);
        }

        /// The window shows the level: the microphone is open, and nobody takes
        /// its sound. What a program hears later must not wait for all that was
        /// said meanwhile.
        fn alone(&mut self) {
            self.plain();
            // As the window does, it asks the HushMic of this home folder.
            std::env::set_var("HUSHMIC_HOME", &self.app.home);
            for way in [other(self.way), self.way] {
                let name = way.as_str();
                let there = self.way_out(way);
                self.way = way;
                self.took(&format!("{name} is there"), there, 10_000.0);
                // Ten seconds after the last program the microphone is closed.
                std::thread::sleep(secs(12.0));
                let window = KeepAlive::start(Instant::now());
                std::thread::sleep(secs(9.0));
                for mode in ["mute", "bypass"] {
                    self.app.does(&["mode", mode]);
                    std::thread::sleep(secs(0.4));
                }
                let program = Program::records(&Lab::microphone(way), false);
                self.took(
                    &format!("{name}, after 9 s with the window alone: first sound"),
                    program.first_sound(),
                    500.0,
                );
                let heard = program.hears(secs(2.0));
                self.unbroken(&program, &heard);
                drop(window);
            }
        }

        /// A replay is for the user's ears: a call that is muted hears nothing
        /// of it, whichever output Windows has as its default.
        fn check(&mut self) {
            if self.mic.heard.voice.is_empty() || self.way != Output::VbCable {
                return println!("(it needs --voice, and VB-CABLE)");
            }
            self.mic.hears(Signal::Voice);
            let outputs = Outputs::now();
            let id = |e: &End| e.id.clone();
            let cable = |e: &&End| kind(e) == Kind::Own(Output::VbCable);
            let real = |e: &&End| !matches!(kind(e), Kind::Own(_) | Kind::Virtual);
            let cable = outputs.all.iter().find(cable).map(id).expect("the cable");
            let reals: Vec<_> = outputs.all.iter().filter(real).map(id).collect();
            let (first, others) = reals.split_first().expect("a real output");
            println!("({} real outputs)", reals.len());
            let mut before: Vec<&str> = others.iter().map(|o| &**o).collect();
            before.extend([&*cable, first]);
            let plain = Beside {
                default: "a real output",
                chosen: &[first],
                ..Beside::default()
            };
            let into = Beside {
                default: "the cable",
                chosen: &[first, &cable],
                ..plain
            };
            let goes = Beside {
                default: "a real output that goes",
                chosen: &before,
                goes: true,
                ..plain
            };
            for b in [
                plain,
                into,
                Beside {
                    shared: true,
                    ..into
                },
                Beside { open: true, ..into },
                goes,
                Beside {
                    shared: true,
                    ..goes
                },
                Beside { late: true, ..into },
            ] {
                self.check_beside(&b, &outputs, &cable);
            }
            self.app.does(&["config", "set", "cable_shared", "off"]);
            self.app.does(&["mode", "suppress"]);
        }

        fn check_beside(&mut self, b: &Beside, outputs: &Outputs, cable: &str) {
            let shared = if b.shared { "on" } else { "off" };
            self.app.does(&["config", "set", "cable_shared", shared]);
            let mode = if b.late { "mute" } else { "suppress" };
            self.app.does(&["mode", mode]);
            outputs.choose(b.chosen);
            // HushMic keeps the cable for ten seconds after a call.
            std::thread::sleep(secs(if b.open { 12.0 } else { 1.0 }));
            let other = b.open.then(|| plays_silence(cable));
            std::thread::sleep(secs(1.0));
            let mut call = (!b.late).then(|| self.records());
            if let Some(call) = &call {
                call.until(secs(10.0), loud);
            }
            let (exe, home) = (self.app.exe.clone(), self.app.home.clone());
            let check = std::thread::spawn(move || {
                let out = App::command(&exe, &home).arg("miccheck").output();
                let out = out.expect("the command runs");
                let text = [out.stdout, out.stderr].concat();
                let text = String::from_utf8_lossy(&text).trim_end().to_string();
                (out.status.code(), text)
            });
            // It has recorded and plays the original: the user mutes HushMic.
            std::thread::sleep(secs(6.5));
            self.app.does(&["mode", "mute"]);
            if let Some(call) = &call {
                call.hears(secs(0.5));
            }
            let first = b.chosen.last().expect("an output");
            if b.goes {
                policy::switch(first, false).expect("the output goes off");
            }
            let call = call.get_or_insert_with(|| self.records());
            call.catches_up();
            let mut heard = Vec::new();
            while !check.is_finished() {
                heard.extend(call.hears(secs(0.1)));
            }
            let default = policy::defaults().ok().and_then(|d| d.play[0].clone());
            if b.goes {
                policy::switch(first, true).expect("the output goes on");
            }
            if let Some(o) = other {
                self.say(!o.is_over(), "the other program still has the cable".into());
                o.stop();
                o.over_within(secs(5.0));
            }
            let (code, text) = check.join().expect("an end");
            let sound = heard.iter().filter(|v| **v != 0.0).count();
            let ends = code == Some(0) && text.contains("you heard");
            // (one is VB-CABLE's own, where a stream begins)
            let silent = sound <= usize::from(b.late) && heard.len() > 5 * RATE;
            self.say(
                ends && silent,
                format!(
                    "{b}: the check ends with {code:?}, a muted call hears {sound} samples in {:.1} s that are not zero",
                    heard.len() as f64 / RATE as f64
                ),
            );
            if !ends {
                println!("{text}");
            }
            if b.goes {
                let falls = default.as_deref() == Some(cable);
                self.say(falls, "then Windows had the cable as its default".into());
            }
        }

        /// Also while Windows' default is HushMic's own microphone, which it
        /// never takes.
        fn level(&mut self) {
            self.plain();
            self.app.does(&["config", "set", "mic", "default"]);
            let defaults = Outputs::now();
            for (what, id) in [
                ("the test microphone", self.mic.id.clone()),
                ("HushMic's own", self.own.clone()),
            ] {
                defaults.choose_microphone(&id);
                std::thread::sleep(secs(1.5));
                let mic = target(&self.app.feed.latest().expect("a state"));
                let same = |m: &String| m.eq_ignore_ascii_case(&self.mic.id);
                let ours = mic.as_ref().is_some_and(same);
                let probe = LevelProbe::start(mic, Arc::new(|_| {}));
                std::thread::sleep(secs(1.5));
                let state = probe.state();
                self.say(
                    ours && matches!(state, ProbeState::Live(l) if l > 0.5),
                    format!("Windows' default is {what}: the test microphone's level, {state:?}"),
                );
            }
            drop(defaults);
            let name = self.mic.name.clone();
            self.app.does(&["config", "set", "mic", &name]);
        }

        fn idle(&mut self) {
            // Ten seconds after the last program the microphone is closed.
            std::thread::sleep(secs(12.0));
            let sound = self.app.sound_process().expect("a sound process");
            let both = [("app", self.app.child.id()), ("sound process", sound)];
            let before = both.map(|(_, pid)| costs(pid).0);
            std::thread::sleep(secs(15.0));
            let mut memory = 0.0;
            for ((name, pid), before) in both.into_iter().zip(before) {
                let (time, mb) = costs(pid);
                memory += mb;
                let of = 100.0 * (time - before).as_secs_f64() / 15.0;
                let text = format!("{name}: {of:.2} % of a processor, {mb:.0} MB");
                self.say(of < 0.5, text);
            }
            self.say(memory <= 120.0, format!("both: {memory:.0} MB"));
            // A console host would be one.
            let more = children(sound);
            let text = format!("the sound process has no process beside it: {more:?}");
            self.say(more.is_empty(), text);
        }

        fn quit(&mut self) {
            let sound = self.app.sound_process();
            let begun = Instant::now();
            let (code, said) = self.app.says(&["quit"]);
            let took = begun.elapsed();
            self.say(code == 0, format!("quit: {said}, exit {code}"));
            self.took("until it is gone", Some(took), 3000.0);
            let left = sound.is_some_and(|p| {
                let h = open(p, PROCESS_QUERY_LIMITED_INFORMATION);
                h.is_some() && self.app.sound_process().is_some()
            });
            self.say(!left, "no sound process is left".into());
            // The command waits for the last thing the app does, not for the
            // end of its process.
            let mut ended = None;
            while ended.is_none() && begun.elapsed() < secs(3.0) {
                ended = self.app.child.try_wait().ok().flatten();
                std::thread::sleep(secs(0.01));
            }
            let good = ended.is_some_and(|e| e.success());
            self.say(good, format!("the app ended: {ended:?}"));
            let log = std::fs::read_to_string(self.app.home.join("stderr")).unwrap_or_default();
            println!("--- its log\n{}", log.trim_end());
        }
    }

    fn other(way: Output) -> Output {
        match way {
            Output::UsbMic => Output::VbCable,
            Output::VbCable => Output::UsbMic,
        }
    }

    fn voice(file: &str) -> Vec<f32> {
        let mut d = Decoder::open(file.as_ref(), None).expect("a sound file");
        assert_eq!(d.info().rate as usize, RATE, "it has to have 48 kHz");
        let mut all = Vec::new();
        while let Some(channels) = d.next_block().expect("its sound") {
            all.extend_from_slice(&channels[0]);
        }
        all
    }

    /// Prints what matters here of every new state.
    fn watch(home: &std::path::Path) {
        let socket = home.join("run").join("hushmic-control.sock");
        std::thread::spawn(move || {
            let begun = Instant::now();
            let (wake, woken) = channel();
            let feed = Feed::connect(socket, move || {
                let _ = wake.send(());
            });
            let mut last = String::new();
            while woken.recv().is_ok() {
                let Some(s) = feed.latest() else { continue };
                let now = format!(
                    "{:?} {:?}, fault {:?}, way out {} {:?}, microphone {:?}{}, used by {}",
                    s.mode,
                    s.engine.phase,
                    s.engine.fault,
                    s.outputs.chosen.as_str(),
                    s.outputs.microphone,
                    s.mic.active,
                    if s.mic.fallback { " (stand-in)" } else { "" },
                    s.apps.using.len()
                );
                if now != last {
                    println!("{:9.3} {now}", begun.elapsed().as_secs_f64());
                    last = now;
                }
            }
        });
    }

    pub fn main() -> i32 {
        let mut words = std::env::args().skip(1);
        let (mut exe, mut file, mut cases) = (None, None, Vec::new());
        let (mut watches, mut way) = (false, Output::UsbMic);
        while let Some(w) = words.next() {
            match w.as_str() {
                "--way" => {
                    let w = words.next().unwrap_or_default();
                    let mut ways = [Output::UsbMic, Output::VbCable].into_iter();
                    way = ways.find(|o| o.as_str() == w).expect("usb-mic or vb-cable");
                }
                "--voice" => file = words.next(),
                "--watch" => watches = true,
                c if CASES.contains(&c) => cases.push(w),
                _ => exe = Some(PathBuf::from(w)),
            }
        }
        let Some(exe) = exe.filter(|e| e.is_file()) else {
            let cases = CASES.join("|");
            eprintln!(
                "app-lab HUSHMIC.EXE [--way usb-mic|vb-cable] [--voice FILE] [--watch] [{cases}]"
            );
            return 2;
        };
        if cases.is_empty() {
            cases = CASES.map(String::from).to_vec();
        }
        let _com = Com::enter();
        let mic = TestMic::plug(file.as_deref().map(voice).unwrap_or_default());
        // Its settings are still on their way.
        std::thread::sleep(secs(2.0));
        let app = App::start(exe);
        if watches {
            watch(&app.home);
        }
        let mut lab = Lab {
            app,
            mic,
            way,
            own: String::new(),
            bad: 0,
        };
        let ready = |s: &AppState| s.engine.phase == Phase::Ready;
        let up = lab.app.until(secs(20.0), ready);
        lab.took("HushMic is ready", up, 3000.0);
        lab.way_out(way).expect("its way out");
        lab.own = Lab::microphone(way);
        // Every case has the test microphone.
        let name = lab.mic.name.clone();
        if cases[0] != "choose" {
            lab.app.does(&["config", "set", "mic", &name]);
        }
        for case in &cases {
            lab.run(case);
        }
        match lab.bad {
            0 => println!("--- all is as it should be"),
            n => println!("--- {n} NOT GOOD"),
        }
        lab.bad
    }
}
