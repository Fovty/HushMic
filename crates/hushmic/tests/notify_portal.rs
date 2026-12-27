// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Notifications from a Flatpak, against a stand-in portal on a PRIVATE
//! session bus: what goes out, that a slot's new one takes the place of
//! its old one, and that a transient one is taken back. Then what the
//! desktop asks HushMic by its app id: a click comes back with the slot,
//! Quit asks to quit. Self-skips without `dbus-daemon`.
//!
//! Its own test binary: the bus address and the notification chains are
//! process-global.

use hushmic::notify::{self, Slot};
use hushmic::tray::TrayCmd;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zbus::zvariant::{OwnedValue, Value};

/// How long anything that should happen gets: wide, for a loaded runner.
const PATIENCE: Duration = Duration::from_secs(45);

const PATH: &str = "/org/freedesktop/portal/desktop";
/// What the portal's first version knows; it refuses a notification with
/// anything else in it.
const KEYS: [&str; 6] = [
    "title",
    "body",
    "icon",
    "buttons",
    "default-action",
    "default-action-target",
];
const APP_ID: &str = "io.github.fovty.HushMic";

struct BusGuard(Child);
impl Drop for BusGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

type Note = HashMap<String, OwnedValue>;

/// A call: the id, and the notification (None: removed).
type Calls = Arc<Mutex<Vec<(String, Option<Note>)>>>;

struct Portal(Calls);

#[zbus::interface(name = "org.freedesktop.portal.Notification")]
impl Portal {
    fn add_notification(&self, id: String, notification: Note) -> zbus::fdo::Result<()> {
        if let Some(key) = notification.keys().find(|k| !KEYS.contains(&k.as_str())) {
            let e = format!("invalid notification: {key} not valid key");
            return Err(zbus::fdo::Error::InvalidArgs(e));
        }
        self.0.lock().unwrap().push((id, Some(notification)));
        Ok(())
    }

    fn remove_notification(&self, id: String) {
        self.0.lock().unwrap().push((id, None));
    }
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !f() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn text(note: &Note, key: &str) -> String {
    match note.get(key).map(|v| &**v) {
        Some(Value::Str(s)) => s.to_string(),
        other => panic!("{key}: {other:?}"),
    }
}

#[test]
fn a_flatpak_notifies_through_the_portal() {
    if Command::new("dbus-daemon")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("SKIP: dbus-daemon not available");
        return;
    }
    let mut daemon = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn dbus-daemon");
    let addr = {
        let out = daemon.stdout.take().expect("daemon stdout");
        let mut line = String::new();
        let _ = BufReader::new(out).read_line(&mut line);
        line.trim().to_string()
    };
    let _guard = BusGuard(daemon);
    if !addr.starts_with("unix:") {
        eprintln!("SKIP: no usable session bus address (got {addr:?})");
        return;
    }
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &addr);

    let calls: Calls = Calls::default();
    let desktop = zbus::blocking::connection::Builder::session()
        .unwrap()
        .name("org.freedesktop.portal.Desktop")
        .unwrap()
        .serve_at(PATH, Portal(calls.clone()))
        .unwrap()
        .build()
        .unwrap();
    let nth = |n: usize| {
        wait_for("a call", || calls.lock().unwrap().len() > n);
        let c = &calls.lock().unwrap()[n];
        let note = c.1.as_ref().map(|n| {
            let copy = |(k, v): (&String, &OwnedValue)| (k.clone(), v.try_clone().unwrap());
            n.iter().map(copy).collect::<Note>()
        });
        (c.0.clone(), note)
    };

    // long enough for all but the last part
    notify::use_portal(Duration::from_secs(600));
    let (tx, rx) = channel();
    let tx = Mutex::new(tx);
    notify::on_action(move |slot, key| {
        let _ = tx.lock().unwrap().send((slot, key));
    });

    notify::send_transient(
        Slot::Mic,
        "audio-input-microphone",
        "A & B is back.",
        "Yes.",
    );
    let (id, note) = nth(0);
    let note = note.expect("a notification");
    assert_eq!(id, "mic");
    assert_eq!(text(&note, "title"), "A & B is back.");
    assert_eq!(text(&note, "body"), "Yes.");
    let icon = OwnedValue::try_from(Value::from((
        "themed",
        Value::from(vec!["audio-input-microphone"]),
    )))
    .unwrap();
    assert_eq!(note["icon"], icon);

    // a new one: the slot's old one goes first
    notify::send_transient(Slot::Mic, "audio-input-microphone", "Gone.", "");
    let (id, note) = nth(1);
    assert_eq!((id.as_str(), note.is_none()), ("mic", true));
    let (id, note) = nth(2);
    assert_eq!(id, "mic");
    assert_eq!(text(&note.expect("a notification"), "title"), "Gone.");

    // actions: the click on the bubble, and a button
    notify::send_with_actions(
        Slot::Files,
        "audio-input-microphone",
        "3 recordings cleaned.",
        "",
        &[("show", "Show")],
    );
    let (id, note) = nth(3);
    let note = note.expect("a notification");
    assert_eq!(id, "files");
    let mut button = Vec::<HashMap<String, OwnedValue>>::try_from(note["buttons"].clone()).unwrap();
    let button = button.pop().expect("a button");
    assert_eq!(text(&button, "label"), "Show");

    // the desktop asks HushMic itself, with what the notification says
    let asked = Arc::new(Mutex::new(Vec::new()));
    let ask = asked.clone();
    let app = hushmic::application::serve(APP_ID, move |cmd| ask.lock().unwrap().push(cmd));
    let app = app.expect("the app id");
    let path = format!("/{}", APP_ID.replace('.', "/"));
    let activate = |action: &str, parameter: Vec<Value<'_>>| {
        let platform_data = HashMap::<&str, Value<'_>>::new();
        desktop.call_method(
            Some(APP_ID),
            path.as_str(),
            Some("org.freedesktop.Application"),
            "ActivateAction",
            &(action, parameter, platform_data),
        )
    };
    let click = |action: String, target: &OwnedValue| {
        let action = action.strip_prefix("app.").expect("one HushMic hears");
        activate(action, vec![target.try_clone().unwrap().into()]).unwrap();
        rx.recv_timeout(PATIENCE).expect("a click")
    };
    let show = click(text(&button, "action"), &button["target"]);
    assert_eq!(show, (Slot::Files, "show".to_string()));
    let bubble = click(
        text(&note, "default-action"),
        &note["default-action-target"],
    );
    assert_eq!(bubble, (Slot::Files, "default".to_string()));
    activate("quit", vec![]).unwrap();
    assert!(matches!(asked.lock().unwrap()[..], [TrayCmd::AskQuit]));
    for (action, parameter) in [
        ("clicked", "other show"),
        ("clicked", "files"),
        ("sing", ""),
    ] {
        activate(action, vec![parameter.into()]).expect_err(parameter);
    }
    assert!(rx.try_recv().is_err() && asked.lock().unwrap().len() == 1);
    drop(app);

    // closed once: the slot has none out then
    notify::close(Slot::Files);
    notify::close(Slot::Files);
    notify::close(Slot::Mic);
    let (id, note) = nth(4);
    assert_eq!((id.as_str(), note.is_none()), ("files", true));
    let (id, note) = nth(5);
    assert_eq!((id.as_str(), note.is_none()), ("mic", true));
    assert_eq!(calls.lock().unwrap().len(), 6);

    // a transient one is taken back after a while, but not when the slot
    // has another one by then
    notify::use_portal(Duration::from_millis(300));
    notify::send_transient(Slot::Notice, "audio-input-microphone", "One.", "");
    notify::send(Slot::Notice, "audio-input-microphone", "Two.", "");
    notify::send_transient(Slot::Mic, "audio-input-microphone", "Three.", "");
    let told = |n: usize| {
        let (id, note) = nth(n);
        (id, note.map(|n| text(&n, "title")))
    };
    let some = |id: &str, title: Option<&str>| (id.to_string(), title.map(str::to_string));
    assert_eq!(told(6), some("notice", Some("One.")));
    assert_eq!(told(7), some("notice", None));
    assert_eq!(told(8), some("notice", Some("Two.")));
    assert_eq!(told(9), some("mic", Some("Three.")));
    assert_eq!(told(10), some("mic", None));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(calls.lock().unwrap().len(), 11, "Two. stays");
}
