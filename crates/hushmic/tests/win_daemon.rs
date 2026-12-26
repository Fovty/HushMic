// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! HushMic on Windows from the outside: the real program without a window,
//! with a sound process that does what the test wants and a file that says
//! which sound devices there are. No sound, no driver, no other program.
//! (Without debug assertions only a build with `test-seams` listens to that:
//! any other would take the real devices.)
#![cfg(all(windows, any(debug_assertions, feature = "test-seams")))]

#[path = "../src/win/fake.rs"]
mod fake;

use fake::{until, Fake};
use hushmic::appstate::{AppState, Phase};
use hushmic::watch::Feed;
use hushmic::win::keeper::LISTEN_LEASE;
use hushmic_live::ends::Sound;
use hushmic_live::proto::{Device, Event, Fault, Installed, Mode, Output, User};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MICROPHONE: &str = "Microphone (HushMic)";
const CABLE: &str = "CABLE Output (VB-Audio Virtual Cable)";

fn mic(id: &str, name: &str) -> Device {
    Device {
        id: id.into(),
        name: name.into(),
        format: "48000 Hz, 1 ch, 16 bit".into(),
        ..Device::default()
    }
}

fn yes(version: &str) -> Installed {
    Installed::Yes {
        version: version.into(),
    }
}

/// Two microphones, the first one Windows' default, and both ways to the
/// apps.
fn computer() -> Sound {
    Sound {
        service: true,
        microphones: vec![mic("{laptop}", "Laptop"), mic("{headset}", "Headset")],
        default: Some("{laptop}".into()),
        allowed: true,
        cable: yes("3.5.2.0"),
        cable_microphone: Some(CABLE.into()),
        usb: yes("0.9.8.1"),
        ..Sound::default()
    }
}

/// HushMic as it runs.
struct App {
    process: Child,
    feed: Feed,
    fake: Fake,
}

impl App {
    /// `config`: the settings file. `how`: what its sound process is like.
    fn start(name: &str, how: &str, sound: &Sound, config: &str) -> App {
        App::start_as(&["--headless"], name, how, sound, config)
    }

    /// `args`: the switches it is started with.
    fn start_as(args: &[&str], name: &str, how: &str, sound: &Sound, config: &str) -> App {
        let to = |home: &Path| std::fs::File::create(home.join("stderr")).unwrap().into();
        App::start_printing(args, name, how, sound, config, to)
    }

    /// `to`: where what it prints goes. ([`App::said`] knows only a file.)
    fn start_printing(
        args: &[&str],
        name: &str,
        how: &str,
        sound: &Sound,
        config: &str,
        to: impl FnOnce(&Path) -> Stdio,
    ) -> App {
        let fake = Fake::new(&format!("app-{name}"));
        let home = fake.dir().join("home");
        std::fs::create_dir_all(home.join("config")).unwrap();
        std::fs::write(home.join("config/config.toml"), config).unwrap();
        let models = home.join("models");
        std::fs::create_dir_all(&models).unwrap();
        for id in ["dpdfnet8_48khz_hr", "dpdfnet2_48khz_hr"] {
            std::fs::write(hushmic::controller::model_file(&models, id), b"").unwrap();
        }
        put(&home, sound);
        let mut program = vec![std::env::current_exe().unwrap().display().to_string()];
        program.extend(fake.args(how));
        let process = command(&home)
            .args(args)
            .env(
                "HUSHMIC_TEST_LIVE_ENGINE",
                serde_json::to_string(&program).unwrap(),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(to(&home))
            .spawn()
            .unwrap();
        let feed = Feed::connect(home.join("run").join("hushmic-control.sock"), || {});
        let app = App {
            process,
            feed,
            fake,
        };
        app.until("it runs", |_| true);
        app
    }

    fn home(&self) -> PathBuf {
        self.fake.dir().join("home")
    }

    fn state(&self) -> Arc<AppState> {
        self.feed.latest().expect("no state yet")
    }

    #[track_caller]
    fn until(&self, what: &str, so: impl Fn(&AppState) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let state = self.feed.latest();
            if state.as_ref().is_some_and(|s| so(s)) {
                return;
            }
            assert!(
                Instant::now() < end,
                "never happened: {what}\n{state:#?}\n{}",
                self.said()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// What it wrote to its log.
    fn said(&self) -> String {
        std::fs::read_to_string(self.home().join("stderr")).unwrap_or_default()
    }

    fn sound(&self, sound: &Sound) {
        put(&self.home(), sound);
    }

    fn cli(&self, args: &[&str]) -> (i32, String) {
        cli(&self.home(), args)
    }

    #[track_caller]
    fn ok(&self, args: &[&str]) -> String {
        let (code, text) = self.cli(args);
        assert_eq!(code, 0, "{args:?}: {text}");
        text
    }

    fn sound_process(&self) -> u32 {
        let starts = std::fs::read_to_string(self.fake.dir().join("starts")).unwrap();
        starts.lines().last().unwrap().parse().unwrap()
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// `hushmic ARGS`: its exit code and all it says.
fn cli(home: &Path, args: &[&str]) -> (i32, String) {
    let out = command(home).args(args).output().unwrap();
    let text = [out.stdout, out.stderr].concat();
    (
        out.status.code().unwrap(),
        String::from_utf8(text).unwrap().trim_end().to_string(),
    )
}

fn put(home: &Path, sound: &Sound) {
    // Moved into place: never seen half written.
    let new = home.join("sound.new");
    std::fs::write(&new, serde_json::to_vec(sound).unwrap()).unwrap();
    std::fs::rename(new, home.join("sound.json")).unwrap();
}

fn command(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_hushmic"));
    c.env("HUSHMIC_HOME", home)
        .env("HUSHMIC_LANG", "en")
        .env("HUSHMIC_MODEL_DIR", home.join("models"))
        .env("HUSHMIC_TEST_SOUND", home.join("sound.json"));
    c
}

/// A process of this number runs.
fn runs(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };
    // SAFETY: the handle is checked, used once and closed.
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return false;
        }
        let r = WaitForSingleObject(h, 0);
        CloseHandle(h);
        r == WAIT_TIMEOUT
    }
}

fn zoom() -> User {
    User {
        pid: 4,
        id: "zoom".into(),
        name: Some("Zoom".into()),
    }
}

fn ready(s: &AppState) -> bool {
    s.engine.phase == Phase::Ready
}

#[test]
fn it_starts_does_what_it_is_told_and_ends() {
    let app = App::start("simple", "good", &computer(), "");
    app.until("ready", ready);
    let told = app.fake.last();
    assert_eq!(told.mic.as_deref(), Some("{laptop}"));
    assert_eq!((told.output, told.mode), (Output::UsbMic, Mode::Suppress));
    assert!(told
        .model
        .to_string_lossy()
        .ends_with("dpdfnet8_48khz_hr.onnx"));
    assert!(told.meter.is_some(), "no place for the level");
    let s = app.state();
    assert_eq!(s.daemon.platform, hushmic::appstate::Platform::Windows);
    assert_eq!(s.outputs.microphone.as_deref(), Some(MICROPHONE));
    assert!(s.engine.meter.is_some() && s.engine.fault.is_none());

    assert_eq!(app.ok(&["mode", "mute"]), "mute");
    until("it is mute", || app.fake.last().mode == Mode::Mute);
    assert_eq!(app.ok(&["toggle", "mute"]), "suppress");
    until("it is not", || app.fake.last().mode == Mode::Suppress);
    assert!(app
        .ok(&["config", "set", "model", "light"])
        .contains("light"));
    until("the other model", || {
        let model = app.fake.last().model;
        model.to_string_lossy().contains("dpdfnet2")
    });
    assert_eq!(app.fake.starts(), 1, "all of it by the same process");

    // Off, and on again.
    let first = app.sound_process();
    assert_eq!(app.ok(&["mode", "off"]), "off");
    until("it is gone", || !runs(first));
    app.until("off", |s| s.engine.phase == Phase::Off);
    assert_eq!(app.ok(&["mode", "bypass"]), "bypass");
    app.until("ready again", ready);
    assert_eq!(app.fake.last().mode, Mode::Bypass, "from its first word on");

    let second = app.sound_process();
    assert_eq!(app.ok(&["quit"]), "stopped");
    until("nothing is left", || !runs(second));
    assert_eq!(app.cli(&["status"]).0, 2);
}

/// As the setup starts it again after an update.
#[test]
fn who_was_muted_is_never_heard() {
    let app = App::start_as(&["--headless", "mute"], "muted", "good", &computer(), "");
    app.until("ready", ready);
    assert_eq!(app.ok(&["mode"]), "mute");
    let told = app.fake.told();
    assert!(!told.is_empty() && told.iter().all(|s| s.mode == Mode::Mute));
    assert_eq!(app.ok(&["toggle", "mute"]), "suppress");
    until("it is heard", || app.fake.last().mode == Mode::Suppress);
}

/// The microphone by its name, its own settings by its id, and the fallback
/// when it goes.
#[test]
fn a_chosen_microphone_goes_and_comes_back() {
    let app = App::start("mic", "good", &computer(), "");
    app.until("ready", ready);
    assert_eq!(
        app.ok(&["config", "set", "mic", "headset"]),
        "mic = Headset"
    );
    until("it is taken", || {
        app.fake.last().mic.as_deref() == Some("{headset}")
    });
    assert_eq!(
        app.ok(&["config", "set", "attn_limit", "12"]),
        "attn_limit = 12 (saved for Headset; the defaults stay 100)"
    );
    until("weaker", || app.fake.last().attn_db == 12.0);
    let devices = app.ok(&["devices"]);
    assert_eq!(devices, "  Laptop\t{laptop}\n* Headset\t{headset}");

    // A program uses it; then the headset is unplugged.
    app.fake.say(&Event::Using { by: vec![zoom()] });
    app.until("Zoom", |s| s.apps.using.len() == 1);
    let mut without = computer();
    without.microphones.pop();
    app.sound(&without);
    app.until("another one stands in", |s| s.mic.fallback);
    until("which is the laptop's", || {
        app.fake.last().mic.as_deref() == Some("{laptop}")
    });
    assert_eq!(app.fake.last().attn_db, 100.0, "with its own settings");
    let status = app.ok(&["status"]);
    assert!(
        status.contains("mic: Laptop (fallback; Headset is unplugged)"),
        "{status}"
    );
    app.sound(&computer());
    app.until("it is back", |s| !s.mic.fallback);
    until("and used", || {
        app.fake.last().mic.as_deref() == Some("{headset}")
    });
    assert_eq!(app.fake.starts(), 1);
}

/// The settings hold a name that was written by hand, or the id the
/// microphone had before Windows gave it a lasting one.
#[test]
fn a_microphone_is_found_by_its_name_and_by_its_old_id() {
    let mut s = computer();
    s.microphones[1].also = Some("{before}".into());
    for (name, written) in [("name", "Headset"), ("old-id", "{before}")] {
        let app = App::start(name, "good", &s, &format!("mic = '{written}'\n"));
        app.until("ready", ready);
        assert_eq!(app.fake.told()[0].mic.as_deref(), Some("{headset}"));
        let config = app.home().join("config").join("config.toml");
        let saved = || std::fs::read_to_string(&config).unwrap_or_default();
        until("it is saved", || saved().contains("{headset}"));
    }
}

/// "System default" is Windows' default, except when that is HushMic's own.
#[test]
fn the_default_moves_under_it() {
    let app = App::start("default", "good", &computer(), "");
    app.until("ready", ready);
    let mut s = computer();
    s.default = Some("{headset}".into());
    app.sound(&s);
    until("it follows", || {
        app.fake.last().mic.as_deref() == Some("{headset}")
    });
    // HushMic's became the default: the one from before it stays.
    (s.default, s.default_is_ours) = (None, true);
    app.sound(&s);
    app.until("nothing else is known", |s| s.mic.active.is_some());
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(app.fake.last().mic.as_deref(), Some("{headset}"));
}

#[test]
fn a_sound_process_that_dies_is_started_again() {
    let app = App::start("crash", "crash", &computer(), "");
    app.until("ready", ready);
    let first = app.sound_process();
    // It panics when it is asked to try again.
    app.ok(&["retry"]);
    until("another one", || app.fake.starts() == 2);
    assert!(!runs(first));
    app.until("ready", ready);
    let said = app.said();
    assert!(
        said.contains("the sound process ended (exit code 101)"),
        "{said}"
    );
}

/// One that can't run at all: tried again at growing distances, and said.
#[test]
fn one_that_never_runs_is_down_with_a_note() {
    let app = App::start("dead", "dead", &computer(), "");
    until("it was tried again", || app.fake.starts() >= 2);
    let notes = |app: &App| {
        std::fs::read_dir(app.home().join("state/logs"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("crash-"))
            .count()
    };
    until("a note", || notes(&app) >= 1);
    app.until("down", |s| s.engine.phase == Phase::Down);
    let (code, text) = app.cli(&["--doctor"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("\n! crash notes: the newest is"), "{text}");
    assert!(text.contains("  how: exit code 3"), "{text}");
}

#[test]
fn a_sound_process_that_hangs_is_ended() {
    let app = App::start("deaf", "deaf", &computer(), "");
    until("it has begun", || app.fake.starts() == 1);
    let first = app.sound_process();
    until("another one", || app.fake.starts() >= 2);
    assert!(!runs(first));
    let said = app.said();
    assert!(
        said.contains("the sound process does not answer; ending it"),
        "{said}"
    );
}

/// Nobody turned anything: programs would hear nothing from then on.
#[test]
fn one_that_hangs_on_its_own_is_ended_too() {
    let app = App::start("hangs", "good", &computer(), "");
    app.until("ready", ready);
    let first = app.sound_process();
    app.fake.hang();
    until("another one", || app.fake.starts() == 2);
    assert!(!runs(first));
    app.until("ready", ready);
}

/// It stands still, all of it. A command says so within some seconds and
/// writes nothing past it, and only force ends it.
#[test]
fn an_app_that_hangs_is_not_taken_for_none() {
    let mut app = App::start("still", "good", &computer(), "");
    app.until("ready", ready);
    let sound = app.sound_process();
    hushmic::sys::hold(&app.process, true);
    let hangs = (1, String::from("no reply from HushMic"));
    let begun = Instant::now();
    assert_eq!(app.cli(&["status"]), hangs);
    let took = begun.elapsed();
    assert!(took < Duration::from_secs(8), "{took:?}");
    assert_eq!(app.cli(&["config", "set", "attn_limit", "12"]), hangs);
    let config = app.home().join("config").join("config.toml");
    let config = std::fs::read_to_string(config).unwrap();
    assert!(!config.contains("12"), "{config}");
    assert_eq!(app.cli(&["watch"]), hangs);
    assert_eq!(app.cli(&["quit"]), hangs);
    assert!(runs(app.process.id()));
    let ended = (0, String::from("stopped"));
    assert_eq!(app.cli(&["quit", "--force"]), ended);
    app.process.wait().unwrap();
    until("the sound process ends with it", || !runs(sound));
    assert_eq!(app.cli(&["status"]).0, 2);
}

/// When it begins it has the lock before it listens.
#[test]
fn one_that_never_listens_is_not_taken_for_none() {
    let mut app = App::start("deaf", "good", &computer(), "");
    // Another home, with the lock in this one's hands.
    let home = app.fake.dir().join("another");
    std::fs::create_dir_all(home.join("run")).unwrap();
    let holder = format!("{} headless\n", app.process.id());
    std::fs::write(home.join("run").join("hushmic.lock"), holder).unwrap();
    let never = (1, String::from("no reply from HushMic"));
    assert_eq!(cli(&home, &["mode", "mute"]), never);
    app.process.kill().unwrap();
    app.process.wait().unwrap();
    assert_eq!(cli(&home, &["mode", "mute"]).0, 2);
}

/// Whoever started it and read what it prints is gone.
#[test]
fn it_goes_on_when_nobody_reads_what_it_prints() {
    let (reader, printed) = std::io::pipe().unwrap();
    let args = ["--headless"];
    let to = |_: &Path| printed.into();
    let app = App::start_printing(&args, "unread", "crash", &computer(), "", to);
    app.until("ready", ready);
    drop(reader);
    // Its sound process panics, and it says so.
    app.ok(&["retry"]);
    until("another one", || app.fake.starts() == 2);
    app.until("ready", ready);
    // From the next tick on the log has it.
    let log = app.home().join("state/logs/hushmic.log");
    let logged = || std::fs::read_to_string(&log).unwrap_or_default();
    until("the log goes on", || logged().contains(" goes on; "));
    app.ok(&["retry"]);
    let line = "the sound process ended (exit code 101)";
    until("it is in the log", || logged().contains(line));
}

/// Its end is in the report of `--doctor`, which people show around.
#[test]
fn the_log_names_no_file_of_the_user() {
    let app = App::start("names", "good", &computer(), "");
    app.until("ready", ready);
    let file = app.home().join("Interview Mrs Example.wav");
    std::fs::write(&file, "no sound").unwrap();
    app.ok(&["files", "add", &file.display().to_string()]);
    // (by a worker that runs only while nothing else wants the processor)
    fake::within(Duration::from_secs(180), "it was looked at", || {
        app.said().contains("a .wav file: ")
    });
    assert!(!app.said().contains("Example"), "{}", app.said());
}

/// The way out is not there, comes, and is taken by another program.
#[test]
fn the_way_out_decides_whether_it_works() {
    let mut s = computer();
    s.usb = Installed::No;
    let with_cable = s.clone();
    (s.cable, s.cable_microphone) = (Installed::No, None);
    let app = App::start("way", "good", &s, "output = 'vb-cable'\n");
    app.until("missing", |s| s.engine.fault == Some(Fault::CableMissing));
    app.until("down", |s| s.engine.phase == Phase::Down);
    let status = app.ok(&["status"]);
    assert!(status.contains("VB-CABLE is not installed"), "{status}");
    let (code, text) = app.cli(&["--doctor"]);
    assert_eq!(code, 1);
    assert!(text.contains("\n!! VB-CABLE is not installed"), "{text}");

    app.sound(&with_cable);
    app.until("it works by itself", |s| {
        ready(s) && s.engine.fault.is_none()
    });
    app.fake.say(&Event::Fault {
        fault: Some(Fault::CableBusy {
            by: Some("Voicemeeter".into()),
        }),
    });
    app.until("taken", |s| {
        matches!(&s.engine.fault, Some(Fault::CableBusy { by: Some(by) }) if by == "Voicemeeter")
    });
    app.fake.say(&Event::Fault { fault: None });
    app.until("free again", ready);

    // The other way out needs its driver.
    app.ok(&["config", "set", "output", "usb-mic"]);
    until("it is told", || app.fake.last().output == Output::UsbMic);
    app.until("its driver is missing", |s| {
        s.engine.fault == Some(Fault::UsbMissing)
    });
    let ways = app.ok(&["output"]);
    assert!(ways.contains("* usb-mic"), "{ways}");
    assert!(
        ways.contains("what helps: hushmic output setup usb-mic"),
        "{ways}"
    );
}

/// A program goes on with the microphone it has. Nothing moves it to the
/// new one, and HushMic's own window shows that all is well.
#[test]
fn who_changes_the_way_out_in_a_call_is_told_what_to_do() {
    let app = App::start("change", "good", &computer(), "output = 'vb-cable'\n");
    app.until("ready", ready);
    let change = |way| {
        app.ok(&["config", "set", "output", way]);
        app.until("changed", |s| ready(s) && s.outputs.chosen.as_str() == way);
    };
    // Nobody records: nobody has to do anything.
    assert_eq!(
        app.ok(&["config", "set", "output", "usb-mic"]),
        "output = usb-mic"
    );
    change("vb-cable");
    let used = |yes: bool| {
        let by = yes.then(zoom).into_iter().collect();
        app.fake.say(&Event::Using { by });
        app.until("Zoom", |s| s.apps.using.is_empty() != yes);
    };
    used(true);
    let said = app.ok(&["config", "set", "output", "usb-mic"]);
    assert!(said.contains("output = usb-mic"), "{said}");
    let note = "Choose HushMic in your apps. Zoom hears nothing from you until then.";
    assert!(said.contains(note), "{said}");
    used(true);
    // This one is unplugged: a program may take another microphone, and that
    // one is not muted.
    app.ok(&["mode", "mute"]);
    let said = app.ok(&["config", "set", "output", "vb-cable"]);
    let note = format!(
        "Choose {CABLE} in your apps. Zoom hears nothing until then, or another microphone with \
         the noise."
    );
    assert!(said.contains(&note), "{said}");
}

#[test]
fn without_the_sound_service_it_says_so_and_goes_on_when_it_is_back() {
    let app = App::start("service", "good", &Sound::default(), "");
    app.until("nobody answers", |s| !s.pipewire.reachable);
    let (code, text) = app.cli(&["refresh"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("sound service does not answer"), "{text}");
    app.sound(&computer());
    app.until("it is back", |s| s.pipewire.reachable && ready(s));
    until("with its microphone", || {
        app.fake.last().mic.as_deref() == Some("{laptop}")
    });
    assert_eq!(app.ok(&["refresh"]), "refreshed");
}

/// Windows was asked and says nothing: nobody waits for ever.
#[test]
fn a_refresh_ends_without_an_answer() {
    let app = App::start("refresh", "good", &computer(), "");
    app.until("ready", ready);
    // (Of a file it can't read it says nothing.)
    std::fs::write(app.home().join("sound.json"), "").unwrap();
    let (code, text) = app.cli(&["refresh"]);
    assert_eq!((code, &*text), (1, "Windows did not answer in time"));
    app.sound(&computer());
    assert_eq!(app.ok(&["refresh"]), "refreshed");
}

#[test]
fn a_retry_knows_what_is_down() {
    let app = App::start("retry", "good", &computer(), "");
    app.until("ready", ready);
    let retry = || app.ok(&["retry"]);
    assert!(retry().starts_with("nothing is down"));
    // While a program records.
    app.fake.say(&Event::Using { by: vec![zoom()] });
    let gone = Some(Fault::MicGone);
    app.fake.say(&Event::Fault {
        fault: gone.clone(),
    });
    app.until("the microphone is gone", |s| s.engine.fault == gone);
    assert_eq!(retry(), "retrying");
}

/// The window looks at the level: it says so every second, and a window
/// that is gone says nothing.
#[test]
fn listening_ends_by_itself() {
    let app = App::start("listen", "good", &computer(), "");
    app.until("ready", ready);
    assert!(!app.fake.last().listen);
    let asked = Instant::now();
    app.ok(&["ui", "listen", "on"]);
    until("it listens", || app.fake.last().listen);
    until("and stops", || !app.fake.last().listen);
    let took = asked.elapsed();
    assert!(took >= LISTEN_LEASE, "{took:?}");
    app.ok(&["ui", "listen", "on"]);
    until("it listens", || app.fake.last().listen);
    app.ok(&["ui", "listen", "off"]);
    until("at once", || !app.fake.last().listen);
}

/// However the app ends, nothing goes on without it.
#[test]
fn the_sound_process_never_outlives_the_app() {
    let mut app = App::start("killed", "stubborn", &computer(), "");
    app.until("ready", ready);
    let sound = app.sound_process();
    app.process.kill().unwrap();
    app.process.wait().unwrap();
    until("the sound process ends", || !runs(sound));
}

/// No program listens: the microphone runs for the check alone.
#[test]
fn a_mic_check_opens_the_microphone() {
    let app = App::start("hears", "good", &computer(), "");
    app.until("ready", ready);
    let mut check = command(&app.home())
        .arg("miccheck")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    until("it listens", || app.fake.last().listen);
    // Longer than a window that is gone would keep it open.
    std::thread::sleep(Duration::from_secs(3));
    assert!(app.fake.last().listen);
    check.kill().unwrap();
    check.wait().unwrap();
}

/// It would record nothing, and say so many seconds later.
#[test]
fn a_mic_check_that_cannot_hear_does_not_begin() {
    let mut s = computer();
    s.allowed = false;
    let app = App::start("check", "good", &s, "");
    app.until("down", |s| s.engine.phase == Phase::Down);
    let (code, text) = app.cli(&["miccheck"]);
    assert_eq!(code, 1, "{text}");
    let why = "Windows doesn’t let HushMic use the microphone. Open HushMic";
    assert!(text.contains(why), "{text}");
}

/// One that records the microphone itself, by its file's name.
#[test]
fn a_program_is_left_out_of_the_notice() {
    let app = App::start("notice", "good", &computer(), "");
    app.until("ready", ready);
    app.fake.say(&Event::Direct { by: vec![zoom()] });
    let named = |s: &AppState| s.apps.direct.iter().any(|d| d.app.id == "zoom");
    app.until("it is named", named);
    assert_eq!(
        app.ok(&["notice", "hide", "Zoom.exe", "Zoom", "Workplace"]),
        "hidden for zoom"
    );
    app.until("it is not", |s| !named(s));
    let hidden = &app.state().prefs.hidden_notices;
    assert_eq!(hidden[0].name.as_deref(), Some("Zoom Workplace"));
    assert_eq!(app.ok(&["config", "get", "hidden_notices"]), "zoom");
    assert_eq!(app.ok(&["notice", "show", "zoom.exe"]), "shown for zoom");
    app.until("it is again", named);
}

#[test]
fn shortcuts_are_set_from_the_command_line() {
    let app = App::start("keys", "good", &computer(), "");
    let set = |action, keys| app.cli(&["shortcuts", "set", action, keys]);
    let (code, said) = set("toggle-mute", "ctrl+alt+m");
    // (Windows gives keys to programs on a desktop. Over SSH there is none,
    // and a second line warns that HushMic did not get them.)
    let first = said.lines().next();
    assert_eq!((code, first), (0, Some("toggle-mute: Ctrl+Alt+M")));
    let (code, said) = set("push-to-talk", "Ctrl+Alt+M");
    assert_eq!(code, 1, "{said}");
    assert!(
        said.contains("toggle-mute has these keys already"),
        "{said}"
    );
    assert_eq!(set("push-to-talk", "m+n").0, 1);
    let all = app.ok(&["shortcuts"]);
    assert!(all.starts_with("toggle-mute    Ctrl+Alt+M"), "{all}");
    assert_eq!(set("toggle-mute", "none").0, 0);
    assert!(app.ok(&["shortcuts"]).starts_with("toggle-mute    none"));
}
