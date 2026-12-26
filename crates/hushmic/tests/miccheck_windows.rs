// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Mic check's backend on Windows, with an engine and a daemon played by
//! this program: the daemon hears that somebody looks before there is any
//! sound to listen to, since that is what starts the engine, again and
//! again as long as it is so, and once more when it is over. What it does
//! with the sound itself is shared with Linux (`miccheck_backend.rs`).
//!
//! No sound device is opened, and no other HushMic hears of it: its daemon
//! lives in a folder of this program's own.
#![cfg(windows)]

#[path = "common/plugin.rs"]
mod plugin;

use hushmic::control;
use hushmic::lock;
use hushmic::miccheck::source::Listening;
use hushmic::miccheck::{Command, Engine, EngineInfo, MicCheck, Phase, Setup, View};
use plugin::FakePlugin;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Only a stalled computer comes near it.
const LONG: Duration = Duration::from_secs(60);

/// What the daemon was told so far.
#[derive(Clone, Default)]
struct Daemon(Arc<Mutex<Vec<String>>>);

impl Daemon {
    fn start() -> Daemon {
        let line = lock::bind_control_socket(&lock::default_control_socket_path()).unwrap();
        let (tx, requests) = channel();
        control::spawn_listener(line, tx);
        let daemon = Daemon::default();
        let told = Arc::clone(&daemon.0);
        std::thread::spawn(move || {
            for r in requests {
                told.lock().unwrap().push(r.line.clone());
                let _ = r.reply.send(control::encode_ok(""));
            }
        });
        daemon
    }

    fn told(&self) -> usize {
        self.0.lock().unwrap().len()
    }

    /// Whether it was told `word` after the first `from` words.
    fn hears(&self, from: usize, word: &str) -> bool {
        self.0.lock().unwrap()[from..].iter().any(|w| w == word)
    }

    fn last(&self) -> Option<String> {
        self.0.lock().unwrap().last().cloned()
    }
}

const ON: &str = "ui listen on";
const OFF: &str = "ui listen off";

/// Looks at the page, as a window that draws does, until `done`.
fn look_until(page: &MicCheck, what: &str, done: impl Fn(&View) -> bool) {
    until(what, || done(&page.view()));
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + LONG;
    while !done() {
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn info(meter: Option<PathBuf>) -> EngineInfo {
    EngineInfo {
        engine: Engine::Filtering,
        meter,
        mic_node: None,
        mic_name: "Test mic".into(),
        pipewire: true,
        model: "dpdfnet8_48khz_hr".into(),
        strength_db: 100.0,
    }
}

#[test]
fn the_daemon_hears_for_how_long_somebody_looks() {
    let home = std::env::temp_dir().join(format!("hushmic-mcw-{}", std::process::id()));
    std::env::set_var("HUSHMIC_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    let daemon = Daemon::start();

    // The page opens. The engine does not run, and nothing is installed.
    let setup = Setup {
        info: info(None),
        columns: true,
        once: false,
    };
    let page = MicCheck::start(setup, Arc::new(|_| {}));
    look_until(&page, "it is told", |_| daemon.hears(0, ON));
    // Hearing that, the daemon starts the engine.
    let meter = home.join("meter-1");
    let engine = FakePlugin::start(&meter, true);
    page.send(Command::Engine(info(Some(meter.clone()))));
    let listens = |v: &View| v.phase == Phase::Listening && !v.timeline.columns.is_empty();
    look_until(&page, "the page listens", listens);
    let from = daemon.told();
    look_until(&page, "it is told again", |_| daemon.hears(from, ON));

    // The window stops drawing.
    let from = daemon.told();
    until("it is told so", || daemon.hears(from, OFF));
    until("the engine is let go", || {
        engine.released.load(Ordering::Relaxed) > 0
    });
    // It draws again, and then it closes.
    look_until(&page, "the page listens again", |v| {
        listens(v) && daemon.last().as_deref() == Some(ON)
    });
    drop(page);
    until("the page is over", || daemon.last().as_deref() == Some(OFF));

    // A level alone is a listener too.
    let level = Listening::start();
    until("it is told of the level", || {
        level.look();
        daemon.last().as_deref() == Some(ON)
    });
    drop(level);
    until("the level is over", || {
        daemon.last().as_deref() == Some(OFF)
    });
    drop(engine);
    let _ = std::fs::remove_dir_all(&home);
}
