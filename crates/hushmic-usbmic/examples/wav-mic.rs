// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! A microphone for tests: a USB microphone that plays a WAV file or a test
//! signal in a loop. Programs see it as "Microphone (HushMic Test
//! Microphone)". It can go away and come back, fall silent, have a clock
//! that is off, and stall, at set times or when told to.
//!
//! Needs the usbip-win2 driver. `wav-mic --help` says the rest.

#[cfg(not(windows))]
fn main() {
    eprintln!("wav-mic: only on Windows");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    std::process::exit(windows_only::main());
}

#[cfg(windows)]
mod windows_only {
    use hushmic_usbmic::{Identity, Mic, Source};
    use std::collections::VecDeque;
    use std::io::ErrorKind;
    use std::net::UdpSocket;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use windows::Win32::System::WindowsProgramming::QueryInterruptTimePrecise;

    const HELP: &str = "\
wav-mic [what it hears] [who it is] [--at SECONDS COMMAND]...
wav-mic tell COMMAND    tells the one that runs

What it hears (default: --sine 440)
  --wav FILE       48 kHz, the first channel, in a loop; from its start each
                   time a program opens the microphone
  --sine HZ
  --clicks         1 ms long, one at every full half second of Windows'
                   interrupt time (QueryInterruptTimePrecise): another program
                   knows from that when a click went in
  --noise          white noise
  --level DB       of the test signals, dBFS peak (default -12)

Who it is
  --name NAME      default: HushMic Test Microphone
  --own            HushMic's own microphone instead of a test microphone
  --exact          without Windows' own effects. Windows 11 filters every
                   microphone (\"Voice Clarity\"), for calls heavily; only raw
                   streams get what is played here as it is
  --keep           plugs itself in again when something took it away, as
                   HushMic does; tries every 2 s, from the start on

Commands
  away             unplug it
  back             plug it in again
  silence, sound   hear nothing, hear it again
  drift PPM        its clock runs this much too fast (0: exact)
  stall MS         answer nothing for so long
  status           how it goes
  quit             unplug it and end

--at SECONDS COMMAND   do it so many seconds after the start, e.g.
                       --at 5 away --at 8 back --at 20 \"drift 300\" --at 60 quit
--requests             at the end, print what Windows asked the device";

    /// Where a running one takes commands.
    const TELL: (&str, u16) = ("127.0.0.1", 48759);

    enum Signal {
        Wav(Arc<Vec<i16>>),
        Sine(f64),
        Clicks,
        Noise,
    }

    /// What the sound thread and the commands share.
    #[derive(Default)]
    struct Now {
        silent: AtomicBool,
        stall_ms: AtomicU32,
        listened: AtomicBool,
        /// Samples asked for.
        samples: AtomicU64,
    }

    struct Sound {
        signal: Arc<Signal>,
        level: f64,
        now: Arc<Now>,
        /// Samples since the start, or since the file began.
        at: u64,
        /// Interrupt time of sample 0, for the clicks.
        zero: Option<u64>,
        random: u32,
    }

    /// Ticks of 100 ns.
    const HALF_SECOND: u64 = 5_000_000;

    impl Source for Sound {
        fn listened(&mut self, on: bool) {
            self.now.listened.store(on, Relaxed);
            if on {
                self.at = 0;
                self.zero = None;
            }
        }

        fn fill(&mut self, out: &mut [i16]) {
            let stall = self.now.stall_ms.swap(0, Relaxed);
            if stall > 0 {
                std::thread::sleep(Duration::from_millis(stall.into()));
            }
            let peak = 32767.0 * 10f64.powf(self.level / 20.0);
            let time = |samples: u64| samples * 10_000_000 / 48_000;
            if let Signal::Clicks = *self.signal {
                // The last sample is the newest: it was "recorded" now.
                // SAFETY: only reads the clock.
                let newest = unsafe { QueryInterruptTimePrecise() };
                let zero = newest.saturating_sub(time(self.at + out.len() as u64));
                // Held as long as it is exact to 2 ms, so that a click is
                // never cut in two.
                if self.zero.is_none_or(|z| z.abs_diff(zero) > 20_000) {
                    self.zero = Some(zero);
                }
            }
            for s in &mut *out {
                *s = match &*self.signal {
                    Signal::Wav(all) => all[(self.at % all.len() as u64) as usize],
                    Signal::Sine(hz) => {
                        // In step after hours, too.
                        let turn = (self.at as f64 * hz / 48_000.0).fract();
                        (peak * (turn * std::f64::consts::TAU).sin()) as i16
                    }
                    Signal::Clicks => {
                        let t = self.zero.unwrap_or(0) + time(self.at);
                        if t % HALF_SECOND < 10_000 {
                            peak as i16
                        } else {
                            0
                        }
                    }
                    Signal::Noise => {
                        self.random ^= self.random << 13;
                        self.random ^= self.random >> 17;
                        self.random ^= self.random << 5;
                        (peak * (f64::from(self.random as i32) / 2f64.powi(31))) as i16
                    }
                };
                self.at += 1;
            }
            self.now.samples.fetch_add(out.len() as u64, Relaxed);
            if self.now.silent.load(Relaxed) {
                out.fill(0);
            }
        }
    }

    struct Options {
        signal: Arc<Signal>,
        level: f64,
        who: Identity,
        plan: VecDeque<(Duration, String)>,
        requests: bool,
        exact: bool,
        keep: bool,
    }

    fn wav(file: &str) -> Result<Signal, String> {
        let mut r = hound::WavReader::open(file).map_err(|e| format!("{file}: {e}"))?;
        let f = r.spec();
        if f.sample_rate != 48_000 {
            return Err(format!(
                "{file}: {} Hz, and only 48000 Hz will do",
                f.sample_rate
            ));
        }
        let step = f.channels.into();
        let all: Result<Vec<i16>, _> = match f.sample_format {
            hound::SampleFormat::Float => r
                .samples::<f32>()
                .step_by(step)
                .map(|s| s.map(|s| (s * 32767.0) as i16))
                .collect(),
            hound::SampleFormat::Int => {
                let shift = |s: i32| match f.bits_per_sample {
                    n if n > 16 => (s >> (n - 16)) as i16,
                    n => (s << (16 - n)) as i16,
                };
                r.samples::<i32>()
                    .step_by(step)
                    .map(|s| s.map(shift))
                    .collect()
            }
        };
        match all {
            Ok(all) if !all.is_empty() => Ok(Signal::Wav(Arc::new(all))),
            Ok(_) => Err(format!("{file}: no sound in it")),
            Err(e) => Err(format!("{file}: {e}")),
        }
    }

    fn options(args: &[String]) -> Result<Options, String> {
        let mut o = Options {
            signal: Arc::new(Signal::Sine(440.0)),
            level: -12.0,
            who: Identity::test(),
            plan: VecDeque::new(),
            requests: false,
            exact: false,
            keep: false,
        };
        let mut args = args.iter();
        while let Some(a) = args.next() {
            let mut next = || args.next().cloned().ok_or(format!("{a} what?"));
            let number = |s: String| s.parse::<f64>().map_err(|_| format!("{a} {s}?"));
            match a.as_str() {
                "--wav" => o.signal = Arc::new(wav(&next()?)?),
                "--sine" => o.signal = Arc::new(Signal::Sine(number(next()?)?)),
                "--clicks" => o.signal = Arc::new(Signal::Clicks),
                "--noise" => o.signal = Arc::new(Signal::Noise),
                "--level" => o.level = number(next()?)?.min(0.0),
                "--name" => o.who.name = next()?,
                "--own" => o.who = Identity::default(),
                "--at" => {
                    let when = Duration::from_secs_f64(number(next()?)?.max(0.0));
                    o.plan.push_back((when, next()?));
                }
                "--requests" => o.requests = true,
                "--exact" => o.exact = true,
                "--keep" => o.keep = true,
                a => return Err(format!("{a}? See wav-mic --help")),
            }
        }
        o.plan.make_contiguous().sort_by_key(|(when, _)| *when);
        Ok(o)
    }

    struct Bench {
        o: Options,
        now: Arc<Now>,
        mic: Option<Mic>,
        ppm: i32,
        start: Instant,
    }

    impl Bench {
        fn plug(&mut self) -> Result<String, String> {
            if self.mic.is_some() {
                return Err("it is there".into());
            }
            let sound = Sound {
                signal: self.o.signal.clone(),
                level: self.o.level,
                now: self.now.clone(),
                at: 0,
                zero: None,
                random: 0x9E37_79B9,
            };
            let t = Instant::now();
            let mic = Mic::plug_as(&self.o.who, Box::new(sound)).map_err(|e| e.to_string())?;
            mic.set_effects(!self.o.exact).map_err(|e| e.to_string())?;
            mic.set_drift(self.ppm);
            let (id, name) = mic.endpoint();
            let ms = t.elapsed().as_millis();
            let said = format!("plugged in after {ms} ms: {name} {id}");
            self.mic = Some(mic);
            Ok(said)
        }

        fn unplug(&mut self) -> Result<String, String> {
            let mic = self.mic.take().ok_or("it is not there")?;
            let asked = mic.unplug();
            if self.o.requests {
                for (setup, answered) in asked {
                    let hex: Vec<String> = setup.iter().map(|b| format!("{b:02X}")).collect();
                    let end = if answered { "" } else { " refused" };
                    println!("{}{end}", hex.join(" "));
                }
            }
            Ok("unplugged".into())
        }

        fn status(&self) -> String {
            let Some(mic) = &self.mic else {
                return "away".into();
            };
            let c = mic.counts();
            format!(
                "{} {} | alive {} | listened {} | samples {} | gaps {} | restarts {} | {}drift {} ppm",
                mic.endpoint().1,
                mic.endpoint().0,
                mic.alive(),
                self.now.listened.load(Relaxed),
                self.now.samples.load(Relaxed),
                c.gaps,
                c.restarts,
                if self.now.silent.load(Relaxed) { "silent | " } else { "" },
                self.ppm,
            )
        }

        /// None: the end.
        fn obey(&mut self, command: &str) -> Option<Result<String, String>> {
            let mut words = command.split_whitespace();
            let (what, how) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
            let ok = || Ok("ok".to_string());
            Some(match (what, how.parse::<i32>()) {
                ("away", _) => self.unplug(),
                ("back", _) => self.plug(),
                ("silence", _) => {
                    self.now.silent.store(true, Relaxed);
                    ok()
                }
                ("sound", _) => {
                    self.now.silent.store(false, Relaxed);
                    ok()
                }
                ("drift", Ok(ppm)) => {
                    self.ppm = ppm;
                    if let Some(m) = &self.mic {
                        m.set_drift(ppm);
                    }
                    ok()
                }
                ("stall", Ok(ms)) if ms > 0 => {
                    self.now.stall_ms.store(ms as u32, Relaxed);
                    ok()
                }
                ("status", _) => Ok(self.status()),
                ("quit", _) => {
                    let _ = self.unplug();
                    return None;
                }
                _ => Err(format!("{command:?}? See wav-mic --help")),
            })
        }

        fn say(&self, text: &str) {
            println!("{:8.3} {text}", self.start.elapsed().as_secs_f64());
        }
    }

    fn run(o: Options) -> Result<(), String> {
        let ear = UdpSocket::bind(TELL).map_err(|e| format!("another wav-mic runs? {e}"))?;
        let mut b = Bench {
            o,
            now: Arc::default(),
            mic: None,
            ppm: 0,
            start: Instant::now(),
        };
        let said = match b.plug() {
            Err(e) if b.o.keep => e,
            r => r?,
        };
        b.start = Instant::now();
        b.say(&said);
        let mut listened = false;
        // With --keep: when to try again, and what went wrong last.
        let mut again = (b.o.keep && b.mic.is_none()).then(Instant::now);
        let mut wrong = said;
        loop {
            if b.o
                .plan
                .front()
                .is_some_and(|(t, _)| b.start.elapsed() >= *t)
            {
                let (_, command) = b.o.plan.pop_front().expect("looked at just now");
                let Some(r) = b.obey(&command) else {
                    b.say("quit");
                    return Ok(());
                };
                b.say(&format!("{command}: {}", r.unwrap_or_else(|e| e)));
            }
            let mut word = [0; 200];
            let _ = ear.set_read_timeout(Some(Duration::from_millis(50)));
            if let Ok((n, from)) = ear.recv_from(&mut word) {
                let command = String::from_utf8_lossy(&word[..n]).into_owned();
                let r = b.obey(&command);
                let end = r.is_none();
                let said = r.unwrap_or(Ok("bye".into())).unwrap_or_else(|e| e);
                let _ = ear.send_to(said.as_bytes(), from);
                b.say(&format!("{command}: {said}"));
                if end {
                    return Ok(());
                }
            }
            if b.now.listened.load(Relaxed) != listened {
                listened = !listened;
                b.say(if listened {
                    "somebody listens"
                } else {
                    "nobody listens"
                });
            }
            if b.mic.as_ref().is_some_and(|m| !m.alive()) {
                b.say("the device is gone, though nobody told it to go");
                b.mic = None;
                again = b.o.keep.then(Instant::now);
            }
            if again.is_some_and(|t| t <= Instant::now()) {
                match b.plug() {
                    Ok(said) => {
                        b.say(&said);
                        again = None;
                    }
                    Err(e) => {
                        if e != wrong {
                            b.say(&e);
                        }
                        wrong = e;
                        again = Some(Instant::now() + Duration::from_secs(2));
                    }
                }
            }
        }
    }

    fn tell(command: &str) -> Result<String, String> {
        let nobody = "no wav-mic runs";
        let mouth = UdpSocket::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
        // Plugging in can take a while.
        let _ = mouth.set_read_timeout(Some(Duration::from_secs(40)));
        mouth
            .send_to(command.as_bytes(), TELL)
            .map_err(|_| nobody)?;
        let mut said = [0; 1000];
        match mouth.recv(&mut said) {
            Ok(n) => Ok(String::from_utf8_lossy(&said[..n]).into_owned()),
            Err(e) if e.kind() == ErrorKind::ConnectionReset => Err(nobody.into()),
            Err(e) => Err(format!("no answer: {e}")),
        }
    }

    pub fn main() -> i32 {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let r = match args.first().map(String::as_str) {
            Some("--help" | "-h") => {
                println!("{HELP}");
                Ok(())
            }
            Some("tell") => tell(&args[1..].join(" ")).map(|said| println!("{said}")),
            _ => options(&args).and_then(run),
        };
        match r {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("wav-mic: {e}");
                1
            }
        }
    }
}
