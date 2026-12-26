// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! A sound process for the tests: the test program itself, started once
//! more. It speaks [`hushmic_live::proto`] as the real one does, writes down
//! what it is told, and behaves as badly as the test wants. (Its libtest
//! says a line or two of its own on standard output: noise the app has to
//! read over.)

use hushmic_live::proto::{line, Event, Order, Output, Settings, Stats};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

const MARK: &str = "fake-sound=";

/// The test's side: a folder with what the processes were told.
pub struct Fake(PathBuf);

impl Fake {
    /// Each has a folder of its own: two tests may have the same name in
    /// mind, and with `cargo test` they run in the same process.
    pub fn new(name: &str) -> Fake {
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let me = (std::process::id(), MADE.fetch_add(1, Ordering::Relaxed));
        let dir = std::env::temp_dir().join(format!("hm-fake-{name}-{}-{}", me.0, me.1));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Fake(dir)
    }

    pub fn dir(&self) -> &Path {
        &self.0
    }

    /// The arguments that make this test program a sound process which
    /// behaves like `how`:
    ///
    /// - `good`
    /// - `late`: takes a quarter of a second for every answer
    /// - `silent`: never says anything
    /// - `mum`: does what it is told and answers nothing
    /// - `deaf`: hears nothing any more after its first settings
    /// - `crash`: panics when it is asked to try again
    /// - `dead`: ends at once, with exit code 3
    /// - `flood`: says more than anybody can read
    /// - `garbage`: says things nobody understands in between
    /// - `stubborn`: does not end when it is told to
    /// - `blocked`: says that VB-CABLE is taken instead of being ready
    pub fn args(&self, how: &str) -> Vec<String> {
        let (_, module) = module_path!().split_once("::").unwrap();
        vec![
            format!("{module}::sound_process"),
            "--exact".into(),
            "--nocapture".into(),
            format!("{MARK}{how}@{}", self.0.display()),
        ]
    }

    /// The running process says this.
    pub fn say(&self, e: &Event) {
        append(&self.0.join("say"), &line(e));
    }

    /// The running process stands still from now on. (Only the tests of the
    /// whole app need it.)
    #[allow(dead_code)]
    pub fn hang(&self) {
        append(&self.0.join("hangs"), "");
    }

    /// The settings the processes were given, in order.
    pub fn told(&self) -> Vec<Settings> {
        let text = std::fs::read_to_string(self.0.join("told")).unwrap_or_default();
        // The last line may be half written.
        text.lines()
            .filter_map(|l| match serde_json::from_str(l) {
                Ok(Order::Set(s)) => Some(s),
                _ => None,
            })
            .collect()
    }

    pub fn last(&self) -> Settings {
        self.told().pop().unwrap_or_default()
    }

    /// How many processes were started.
    pub fn starts(&self) -> usize {
        std::fs::read_to_string(self.0.join("starts")).map_or(0, |t| t.lines().count())
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Waits until it is so.
#[track_caller]
pub fn until(what: &str, so: impl FnMut() -> bool) {
    within(Duration::from_secs(20), what, so);
}

/// [`until`] for what takes longer on a busy computer.
#[track_caller]
pub fn within(time: Duration, what: &str, mut so: impl FnMut() -> bool) {
    let end = Instant::now() + time;
    while !so() {
        assert!(Instant::now() < end, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn append(file: &Path, text: &str) {
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
        .unwrap();
    f.write_all(text.as_bytes()).unwrap();
}

/// No test of its own: with the mark among the arguments this test program
/// is the sound process.
#[test]
fn sound_process() {
    let how = std::env::args().find_map(|a| a.strip_prefix(MARK).map(str::to_string));
    if let Some(how) = how {
        let (how, dir) = how.split_once('@').unwrap();
        run(how, Path::new(dir));
    }
}

fn tell(e: &Event) {
    raw(&line(e));
}

fn raw(text: &str) {
    let mut out = std::io::stdout().lock();
    // Nobody reads any more: nothing to do about it here.
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
}

fn microphone(way: Output) -> String {
    match way {
        Output::VbCable => "CABLE Output (VB-Audio Virtual Cable)".into(),
        Output::UsbMic => "Microphone (HushMic)".into(),
    }
}

fn run(how: &str, dir: &Path) {
    append(&dir.join("starts"), &format!("{}\n", std::process::id()));
    eprintln!("[fake] {how}");
    // Ends the half line libtest may have begun.
    raw("\n");
    match how {
        "dead" => std::process::exit(3),
        "garbage" => {
            raw("this is no event\n{\"is\":\"unheard of\"}\n{\"is\":");
            raw(&format!("\n{}\n\n\u{0}\n", "x".repeat(200_000)));
        }
        "flood" => {
            std::thread::spawn(|| loop {
                tell(&Event::Stats(Stats::default()));
            });
        }
        _ => {}
    }
    let (tx, orders) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(l).is_err() {
                return;
            }
        }
    });
    obey(how, dir, &orders);
}

fn obey(how: &str, dir: &Path, orders: &Receiver<String>) {
    let mut said = std::fs::read_to_string(dir.join("say")).map_or(0, |t| t.len());
    let mut ready = None;
    loop {
        if std::fs::remove_file(dir.join("hangs")).is_ok() {
            std::thread::sleep(Duration::from_secs(60));
        }
        let text = std::fs::read_to_string(dir.join("say")).unwrap_or_default();
        if let Some((whole, _)) = text.get(said..).and_then(|new| new.rsplit_once('\n')) {
            raw(&format!("{whole}\n"));
            said += whole.len() + 1;
        }
        let order = match orders.recv_timeout(Duration::from_millis(10)) {
            Ok(l) => {
                append(&dir.join("told"), &format!("{l}\n"));
                serde_json::from_str(&l).unwrap()
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => Order::Quit,
        };
        match (order, how) {
            (Order::Quit, "stubborn") => std::thread::sleep(Duration::from_secs(60)),
            (Order::Quit, _) => return,
            (_, "silent") => {}
            (Order::Retry, "crash") => panic!("as the test wanted"),
            (Order::Set(_), "blocked") => tell(&Event::Fault {
                fault: Some(hushmic_live::proto::Fault::CableBusy {
                    by: Some("Other".into()),
                }),
            }),
            (Order::Set(s), _) => {
                if ready != Some(s.output) {
                    ready = Some(s.output);
                    tell(&Event::Ready {
                        microphone: microphone(s.output),
                    });
                }
                if how == "deaf" {
                    std::thread::sleep(Duration::from_secs(60));
                }
            }
            (Order::Ping { .. }, "mum") => {}
            (Order::Ping { n }, _) => {
                if how == "late" {
                    std::thread::sleep(Duration::from_millis(250));
                }
                tell(&Event::Pong { n });
            }
            (Order::Retry, _) => {}
        }
    }
}
