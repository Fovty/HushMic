// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What this computer's sound devices look like to HushMic, for trying it on
//! a real Windows:
//!
//! ```text
//! devices look                    what the app is told
//! devices list                    what that was made of, all ends
//! devices follow [SECONDS]        the look again at every change
//! devices open ID                 a microphone by its id: which end that is
//! devices switch on|off ID        as the sound settings do
//! devices sessions ID [SECONDS]   who records or plays there, and changes
//! devices stress ID [SECONDS]     watches let go of while streams begin and end there
//! devices who PID...              the names people know these processes by
//! devices check FOLDER            whether that is VB-Audio's package of VB-CABLE
//! devices install FOLDER STATE    sets VB-CABLE up from there; Windows asks
//! devices ours STATE              whether HushMic installed the one that is there
//! devices remove STATE [FOLDER]   takes it away again
//! ```
//!
//! STATE is the folder for HushMic's note that it installed the cable.

#[cfg(windows)]
fn main() {
    use windows_only::*;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let code = match args[..] {
        ["look"] => look(),
        ["list"] => list(),
        ["follow"] => follow(u64::MAX),
        ["follow", s] => follow(s.parse().expect("seconds")),
        ["open", id] => open(id),
        ["who", ref pids @ ..] => who(pids),
        ["sessions", id] => sessions(id, u64::MAX),
        ["sessions", id, s] => sessions(id, s.parse().expect("seconds")),
        ["stress", id] => stress(id, 60),
        ["stress", id, s] => stress(id, s.parse().expect("seconds")),
        ["streams", id, s] => streams(id, s.parse().expect("seconds")),
        ["switch", to @ ("on" | "off"), id] => switch(id, to == "on"),
        ["check", folder] => check(folder),
        ["install", folder, state] => install(folder, state),
        ["ours", state] => ours(state),
        ["remove", state] => remove(state, None),
        ["remove", state, folder] => remove(state, Some(folder)),
        _ => {
            eprintln!("see the top of examples/devices.rs");
            2
        }
    };
    std::process::exit(code);
}

#[cfg(not(windows))]
fn main() {
    eprintln!("this one asks Windows");
}

#[cfg(windows)]
mod windows_only {
    use hushmic_live::ends::{kind, Sound, State};
    use hushmic_live::proto::SetupFault;
    use hushmic_live::win::com::{given_text, At, Com, Given};
    use hushmic_live::win::programs::Programs;
    use hushmic_live::win::sessions::Sessions;
    use hushmic_live::win::{cable, devices, policy, privacy, Error};
    use std::fmt::Display;
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::Command;
    use std::sync::mpsc::{channel, RecvTimeoutError};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    use windows::Win32::Media::Audio::{IAudioClient, IMMDevice, AUDCLNT_SHAREMODE_SHARED};
    use windows::Win32::System::Com::CLSCTX_ALL;
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    /// The second of the minute, to compare with what other programs print.
    fn now() -> f64 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        (now.unwrap_or_default().as_millis() % 60_000) as f64 / 1000.0
    }

    fn done<T, E: Display>(r: Result<T, E>) -> i32 {
        match r {
            Ok(_) => {
                println!("ok");
                0
            }
            Err(e) => {
                println!("{e}");
                1
            }
        }
    }

    fn print(s: &Sound) {
        println!("  sound service: {}", s.service);
        for m in &s.microphones {
            let default = s.default.as_ref() == Some(&m.id);
            println!(
                "  {}{} [{}] {}{}",
                m.name,
                if default { ", the default" } else { "" },
                m.format,
                m.id,
                if m.is_virtual { ", virtual" } else { "" },
            );
        }
        if s.default_is_ours {
            println!("  the default is HushMic's own");
        }
        println!("  allowed: {}", s.allowed);
        println!(
            "  cable: {:?}, programs list {:?}",
            s.cable, s.cable_microphone
        );
        println!("  its formats: {:?}", s.cable_formats);
        println!("  usb: {:?}, programs list {:?}", s.usb, s.usb_microphone);
    }

    pub fn look() -> i32 {
        let t = Instant::now();
        let s = devices::look();
        println!("after {:.1} ms:", t.elapsed().as_secs_f64() * 1000.0);
        print(&s);
        println!("  privacy: {:?}", privacy::denied());
        println!("  found: {:?}", cable::find());
        println!("  defaults: {:?}", policy::defaults());
        0
    }

    pub fn list() -> i32 {
        let f = devices::facts();
        for e in &f.ends {
            let way = if e.records { "records" } else { "plays" };
            println!("{way} {:?} {} {}", e.state, e.name, e.id);
            println!(
                "    counts as {:?}, form {:?}, {:?}, stable {:?}",
                e.records.then(|| kind(e)),
                e.form,
                e.format,
                e.stable
            );
            if e.state != State::Gone {
                let line = e.line.iter().map(|d| match &d.says {
                    Some(name) => format!("{} \"{name}\"", d.instance),
                    None => d.instance.clone(),
                });
                println!("    on {}", line.collect::<Vec<_>>().join(" < "));
            }
        }
        for d in &f.devices {
            let version = d.version.as_deref().unwrap_or("no driver");
            println!(
                "device {} {:?} {version}, problem {}{}",
                d.instance,
                d.hardware.first(),
                d.problem,
                if d.needs_restart {
                    ", wants a restart"
                } else {
                    ""
                }
            );
        }
        println!("cable: {:?}", cable::state());
        0
    }

    pub fn follow(seconds: u64) -> i32 {
        let watch = devices::Watch::start(move |s| {
            println!("{:6.3} s", now());
            print(&s);
        });
        std::thread::sleep(Duration::from_secs(seconds));
        let t = Instant::now();
        drop(watch);
        println!("let go in {:?}", t.elapsed());
        0
    }

    pub fn who(pids: &[&str]) -> i32 {
        let _com = Com::enter();
        let mut programs = Programs::default();
        for pid in pids {
            let t = Instant::now();
            let who = programs.who(pid.parse().expect("a number"), "");
            println!("{pid}: {who:?} after {:?}", t.elapsed());
        }
        0
    }

    pub fn sessions(id: &str, seconds: u64) -> i32 {
        let watch = Sessions::watch(id, move |users| {
            let ours = if users.ours { " and HushMic" } else { "" };
            println!("{:6.3} s {:?}{ours}", now(), users.others);
        });
        if let Err(e) = &watch {
            println!("{e}");
            return 1;
        }
        std::thread::sleep(Duration::from_secs(seconds));
        0
    }

    /// A pause for that turn of that thread: up to 30 ms, and seldom the
    /// same for two of them.
    fn pause(thread: u64, turn: u64) -> Duration {
        Duration::from_micros((thread * 7_919 + turn * 11_213) % 30_000)
    }

    /// Watches of a microphone, opened and let go of while the streams of
    /// another program (this one once more) begin and end there, a hundred
    /// in a second. That is when Windows' own code can wait for itself for
    /// ever, if somebody lets go of the last session manager of a device.
    ///
    /// Six at a time are too much for Windows for another reason: each
    /// leaves some 200 KB behind in the kernel's memory until this program
    /// ends (build 26200). Without more memory the streams fail after a few
    /// minutes, and the exit code is 1; what counts is that no watch hangs.
    /// One watch, or a thousand one after the other, leave nothing.
    pub fn stress(id: &str, seconds: u64) -> i32 {
        let me = std::env::current_exe().expect("this program");
        let streams = Command::new(me)
            .args(["streams", id, &seconds.to_string()])
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn();
        let end = Instant::now() + Duration::from_secs(seconds);
        let (done, turns) = channel();
        for thread in 0..6 {
            let (id, done) = (id.to_string(), done.clone());
            std::thread::spawn(move || {
                for turn in 0.. {
                    if Instant::now() >= end {
                        return;
                    }
                    let (tell, told) = channel();
                    let watch = Sessions::watch(&id, move |users| drop(tell.send(users)));
                    let _ = told.recv();
                    std::thread::sleep(pause(thread, turn));
                    drop(watch);
                    // Its thread has ended when nobody can tell any more.
                    while told.recv().is_ok() {}
                    let _ = done.send(());
                }
            });
        }
        drop(done);
        let mut watches = 0;
        let ended = loop {
            match turns.recv_timeout(Duration::from_secs(20)) {
                Ok(()) => watches += 1,
                Err(e) => break e,
            }
        };
        let stuck = ended == RecvTimeoutError::Timeout;
        println!("{watches} watches{}", if stuck { ", STUCK" } else { "" });
        let streams = streams.and_then(|mut s| s.wait());
        i32::from(stuck || !streams.is_ok_and(|s| s.success()))
    }

    /// The other program of [`stress`].
    pub fn streams(id: &str, seconds: u64) -> i32 {
        let end = Instant::now() + Duration::from_secs(seconds);
        let threads = (0..4).map(|thread| {
            let id = id.to_string();
            std::thread::spawn(move || -> Result<u64, Error> {
                let _com = Com::enter()?;
                let device = devices::endpoint(&id)?;
                let mut done = 0;
                while Instant::now() < end {
                    stream(&device, pause(thread, done))?;
                    done += 1;
                }
                Ok(done)
            })
        });
        let threads: Vec<_> = threads.collect();
        let mut code = 0;
        for one in threads {
            match one.join().expect("no panic") {
                Ok(done) => println!("{done} streams"),
                Err(e) => {
                    println!("{e}");
                    code = 1;
                }
            }
        }
        code
    }

    fn stream(device: &IMMDevice, time: Duration) -> Result<(), Error> {
        // SAFETY: plain calls on live objects, with the format Windows gave.
        unsafe {
            let client: IAudioClient = device
                .Activate(CLSCTX_ALL, None)
                .at("IMMDevice::Activate(IAudioClient)")?;
            let format = client.GetMixFormat().at("IAudioClient::GetMixFormat")?;
            let _own = Given::new(format);
            client
                .Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 2_000_000, 0, format, None)
                .at("IAudioClient::Initialize")?;
            client.Start().at("IAudioClient::Start")?;
            std::thread::sleep(time);
            client.Stop().at("IAudioClient::Stop")
        }
    }

    pub fn open(id: &str) -> i32 {
        let _com = Com::enter();
        let t = Instant::now();
        let r = devices::endpoint(id);
        println!("after {:?}", t.elapsed());
        done(r.and_then(|device| {
            // SAFETY: a plain call on a live object, and the text is ours.
            let own = unsafe {
                device
                    .GetId()
                    .at("IMMDevice::GetId")
                    .map(|id| given_text(id))
            };
            own.map(|own| println!("{own}"))
        }))
    }

    pub fn switch(id: &str, on: bool) -> i32 {
        done(policy::switch(id, on))
    }

    pub fn check(folder: &str) -> i32 {
        let t = Instant::now();
        let r = cable::check(Path::new(folder));
        println!("after {:?}", t.elapsed());
        done(r)
    }

    pub fn install(folder: &str, state: &str) -> i32 {
        setup(|| cable::install(Path::new(folder), Path::new(state)))
    }

    pub fn remove(state: &str, folder: Option<&str>) -> i32 {
        setup(|| cable::remove(folder.map(Path::new), Path::new(state)))
    }

    pub fn ours(state: &str) -> i32 {
        println!("{}", cable::is_ours(Path::new(state)));
        0
    }

    fn setup(run: impl FnOnce() -> Result<(), SetupFault>) -> i32 {
        println!("{:6.3} s, the cable: {:?}", now(), cable::state());
        println!("  defaults: {:?}", policy::defaults());
        let t = Instant::now();
        let r = run();
        println!("{:6.3} s, after {:.1?}: {r:?}", now(), t.elapsed());
        println!("  the cable: {:?}", cable::state());
        println!("  defaults: {:?}", policy::defaults());
        i32::from(r.is_err())
    }
}
