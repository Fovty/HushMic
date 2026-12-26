// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Notifications, as the user sees and clicks them.

use super::screen::px;
use super::window::{self, Window};
use super::{check, files, pause, screen, until};
use hushmic::notify::{self, Slot};
use hushmic::win::{front, identity, notify as toasts, reg};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::core::HSTRING;
use windows::UI::Notifications::ToastNotificationManager;
use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

/// What Windows calls the window of a bubble.
const BUBBLE: &str = "New notification";
/// The same of the notification centre: until it has been closed once since
/// Windows started, it has its program's name.
const CENTER: [&str; 2] = ["Notification Center", "Windows Shell Experience Host"];
/// Names as devices and programs really have them, and worse.
const ODD: [&str; 5] = [
    "Headset <Jabra> & \"friends\" 'Evolve'",
    "Микрофон (Realtek®) 🎤",
    "a\0b\u{1}c\u{fffe}d",
    "line one\r\nline two\tand a tab",
    "]]> <!-- --> &amp; &#0; %s {0} \\",
];

/// What of ours is in the notification centre: (slot's number, all it says).
fn kept() -> Vec<(String, String)> {
    let list = || {
        let app = HSTRING::from(&identity::names().app);
        let all = ToastNotificationManager::History()?.GetHistoryWithId(&app)?;
        (0..all.Size()?)
            .map(|i| {
                let toast = all.GetAt(i)?;
                let xml = toast.Content()?.GetXml()?.to_string();
                Ok((toast.Tag()?.to_string(), xml))
            })
            .collect::<windows::core::Result<Vec<_>>>()
    };
    list().unwrap_or_else(|e| {
        println!("      the notification centre: {e}");
        Vec::new()
    })
}

fn holds(slots: &[Slot]) -> bool {
    let mut there: Vec<String> = kept().into_iter().map(|(tag, _)| tag).collect();
    let mut expected: Vec<String> = slots.iter().map(|s| (*s as u32).to_string()).collect();
    there.sort();
    expected.sort();
    there == expected
}

fn bubble() -> Option<RECT> {
    screen::titled(BUBBLE).map(screen::rect_of)
}

pub fn is_up() -> bool {
    bubble().is_some()
}

fn center() -> Option<RECT> {
    let shown = CENTER.into_iter().find_map(screen::titled);
    shown.map(screen::rect_of)
}

/// Ours would wait behind another program's bubble. Windows has one that
/// stays until somebody answers it: about the keys that switch the language,
/// once they were pressed.
pub fn nobody_elses_is_up() {
    if let Some(r) = bubble() {
        println!("      another program's notification is closed");
        let x = r.right - px(44);
        let y = r.top + px(34);
        screen::click(POINT { x, y }, false);
    }
    until("no other notification is up", || !is_up());
}

/// The corner of the screen the bubbles come up in.
pub fn picture(name: &str) {
    let (w, h) = screen::size();
    let r = RECT {
        left: w - px(420),
        top: h - px(330),
        right: w,
        bottom: h,
    };
    screen::picture(name, r);
}

/// Wait until the bubble has come all the way up.
pub fn comes_up(what: &str) -> Option<RECT> {
    until(what, || bubble().is_some());
    pause(900);
    bubble()
}

pub fn off(body: &str) {
    notify::send_with_actions(Slot::Power, "", "HushMic is off", body, &TURN_ON);
}

const TURN_ON: [(&str, &str); 1] = [("turn-on", "Turn on")];
type Pixels = (u32, u32, Vec<u8>);

pub const DIRECT: &str =
    "Zoom Workplace now hears Headset Microphone (Jabra Evolve 65) directly, without noise removal.";

/// HushMic's window, which is another process.
static WINDOW: Mutex<Option<Child>> = Mutex::new(None);

/// What HushMic does with a click: its window comes to the front, or a new
/// one if there is none.
fn comes_to_front() -> bool {
    let mut window = WINDOW.lock().unwrap();
    let raised = window.as_ref().is_some_and(|w| front::raise(w.id()));
    if !raised {
        let me = std::env::current_exe().unwrap();
        *window = Command::new(me).arg("window").spawn().ok();
        front::pass_on();
    }
    let start = Instant::now();
    let is = || screen::titled(files::PLAIN).is_some_and(|w| w == files::in_front());
    while !is() && start.elapsed() < Duration::from_secs(3) {
        pause(10);
    }
    let what = if raised { "the open one" } else { "a new one" };
    println!("      {what} after {} ms", start.elapsed().as_millis());
    is()
}

fn close_window() {
    if let Some(mut w) = WINDOW.lock().unwrap().take() {
        let _ = w.kill();
        let _ = w.wait();
    }
}

pub fn all() {
    nobody_elses_is_up();
    // One that crashed: it leaves a notification behind.
    let me = std::env::current_exe().unwrap();
    let died = Command::new(&me).arg("toast-and-die").status().unwrap();
    check("another HushMic says something and dies", !died.success());
    until("what it said is still there", || holds(&[Slot::Chain]));
    pause(2000);

    let (tx, clicks) = channel();
    notify::on_action(move |slot, key| {
        // The click came to Windows, not to this program: its window has to
        // come to the front all the same.
        let _ = tx.send((slot, key, comes_to_front()));
    });
    until("until the next one listens", || holds(&[]));

    window::clear();
    let other = Window::show("another program", 600);
    other.bring_to_front();

    // a button
    off(DIRECT);
    let r = comes_up("HushMic says that it is off");
    check(
        "the bubble takes nothing away from the program in front",
        other.is_in_front(),
    );
    check("and is in the notification centre", holds(&[Slot::Power]));
    picture("toast-off");
    if let Some(r) = r {
        println!("      the bubble's window: {}", said(r));
        screen::click(button(r), false);
    }
    clicked(&clicks, "its button", (Slot::Power, "turn-on"));
    until("the bubble goes", || bubble().is_none());

    // the bubble itself
    other.bring_to_front();
    off(DIRECT);
    if let Some(r) = comes_up("again") {
        screen::click(text(r), false);
    }
    clicked(&clicks, "the bubble itself", (Slot::Power, "default"));
    until("one that was clicked is gone", || holds(&[]));

    // one without a button
    other.bring_to_front();
    until("so has its bubble", || bubble().is_none());
    let taken = "Another program has the microphone.";
    notify::send(Slot::Route, "", "HushMic hears nothing", taken);
    if let Some(r) = comes_up("one that only says something") {
        picture("toast-plain");
        screen::click(text_alone(r), false);
    }
    clicked(&clicks, "a click on it", (Slot::Route, ""));
    until("it is gone as well", || holds(&[]));

    // in the notification centre, long after: with HushMic's window open
    // somewhere, and without one
    for open in [true, false] {
        if !open {
            close_window();
        }
        other.bring_to_front();
        off(DIRECT);
        comes_up("once more");
        until("the bubble goes by itself", || bubble().is_none());
        check("it stays in the notification centre", holds(&[Slot::Power]));
        in_the_center(&clicks);
    }
    close_window();

    replaced_and_closed();
    one_behind_another();
    odd_names();
    for_the_moment();
    quitting();
    forget();
}

fn in_the_center(clicks: &Receiver<(Slot, String, bool)>) {
    screen::tap(&[VK_LWIN, b'N' as u16]);
    until("which opens", || center().is_some());
    pause(1200);
    if let Some(r) = center() {
        println!("      its window: {}", said(r));
        screen::picture("toast-center", r);
        screen::click(
            POINT {
                x: r.left + px(100),
                y: r.top + px(150),
            },
            false,
        );
        clicked(clicks, "a click there", (Slot::Power, "default"));
    }
    if center().is_some() {
        screen::tap(&[VK_ESCAPE]);
    }
    pause(700);
}

fn clicked(clicks: &Receiver<(Slot, String, bool)>, what: &str, (slot, key): (Slot, &str)) {
    match clicks.recv_timeout(Duration::from_secs(5)) {
        Ok((s, k, front)) => {
            check(
                &format!("{what} is heard as {key}"),
                (s, &*k) == (slot, key),
            );
            check("HushMic's window is in front", front);
        }
        Err(_) => {
            check(&format!("{what} is heard as {key}"), false);
        }
    }
    let more = clicks.recv_timeout(Duration::from_millis(500));
    check("once", more.is_err());
}

/// What `slot`'s next one looks like when it is the only one: once it is
/// drawn, which its window is there before, and stands still.
fn alone(slot: Slot, say: impl Fn()) -> Option<Pixels> {
    let (w, h) = screen::size();
    let corner = RECT {
        left: w - px(390),
        top: h - px(170),
        right: w - px(30),
        bottom: h - px(70),
    };
    let nothing = Some(screen::pixels(corner));
    say();
    until("what it looks like alone", || {
        !alike(&nothing, &Some(screen::pixels(corner)))
    });
    let mut seen = None;
    for _ in 0..20 {
        pause(200);
        let now = bubble().map(screen::pixels);
        if now.is_some() && now == seen {
            break;
        }
        seen = now;
    }
    close(slot);
    seen
}

fn close(slot: Slot) {
    notify::close(slot);
    until("closed", || bubble().is_none() && holds(&[]));
    pause(300);
}

/// The bubbles that had to come after one that was taken away, and those
/// that did.
static FOLLOW: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];

/// Whether the bubble that looks like `this` comes within `ms`.
fn follows(what: &str, this: &Option<Pixels>, ms: u128) {
    let start = Instant::now();
    let (mut there, mut others) = (false, Vec::new());
    while !there && start.elapsed().as_millis() < ms {
        pause(50);
        let now = bubble().map(screen::pixels);
        there = alike(this, &now);
        if !there && others.last() != Some(&now) {
            others.push(now);
        }
    }
    let took = start.elapsed().as_millis();
    FOLLOW[0].fetch_add(1, Ordering::Relaxed);
    if there {
        FOLLOW[1].fetch_add(1, Ordering::Relaxed);
        println!("      {what}: there after {took} ms");
    } else {
        println!("      {what}: no bubble");
        let what = what.replace(' ', "-");
        let some = others.iter().step_by(1 + others.len() / 5).flatten();
        for (i, seen) in this.iter().chain(some).enumerate() {
            screen::keep(seen, &format!("toast-not-{what}-{i}"));
        }
    }
}

fn replaced_and_closed() {
    let second = || off(DIRECT);
    let looks = alone(Slot::Power, second);
    // The first one's bubble is not there yet, comes up, is there.
    for after in [0, 40, 80, 160, 200, 1500] {
        off("");
        pause(after);
        second();
        follows(&format!("one after {after} ms"), &looks, 6000);
        let only = |xml: &str| xml.contains(DIRECT);
        check("alone", matches!(&kept()[..], [(_, xml)] if only(xml)));
        close(Slot::Power);
    }
    notify::close(Slot::Mic);
    notify::close(Slot::Route);
    pause(300);
    check("closing what is not there does nothing", holds(&[]));
}

/// Windows shows one bubble at a time.
fn one_behind_another() {
    let now_using = || {
        let gone = "Headset Microphone (Jabra Evolve 65) is gone. This one waits for its turn.";
        notify::send_transient(Slot::Mic, "", "Now using Microphone Array", gone);
    };
    let looks = alone(Slot::Mic, now_using);
    let both = || {
        off("");
        pause(500);
        now_using();
        until("two are there", || holds(&[Slot::Power, Slot::Mic]));
    };
    both();
    pause(700);
    notify::close(Slot::Power);
    follows("the second once the first is taken away", &looks, 6000);
    check("the first is gone", holds(&[Slot::Mic]));
    close(Slot::Mic);

    off("");
    pause(500);
    notify::send(Slot::Silence, "", "No sound", "from the microphone.");
    now_using();
    let three = [Slot::Power, Slot::Silence, Slot::Mic];
    until("three are there", || holds(&three));
    notify::close(Slot::Silence);
    until("the second is closed", || holds(&[Slot::Power, Slot::Mic]));
    follows("the third after the first", &looks, 12_000);
    notify::close(Slot::Power);
    close(Slot::Mic);

    both();
    off(DIRECT);
    let anew = |all: &[(String, String)]| all.iter().any(|(_, xml)| xml.contains(DIRECT));
    until("the first is said anew", || anew(&kept()));
    pause(1500);
    let now = bubble().map(screen::pixels);
    check("before the second", !alike(&looks, &now));
    follows("the second after that", &looks, 12_000);
    // The first one's bubble has gone: nothing waits behind it any more.
    notify::close(Slot::Power);
    until("the first is closed", || holds(&[Slot::Mic]));
    let mut steady = true;
    for _ in 0..20 {
        steady &= alike(&looks, &bubble().map(screen::pixels));
        pause(50);
    }
    check("the second stays as it is", steady);
    close(Slot::Mic);
}

/// The same bubble. Not pixel by pixel: it does not always stop at the same
/// place, and its text moves by a part of a pixel. Each square of eight has
/// nearly the same brightness.
fn alike(a: &Option<Pixels>, b: &Option<Pixels>) -> bool {
    let (Some((w, h, a)), Some((bw, bh, b))) = (a, b) else {
        return false;
    };
    if (w, h) != (bw, bh) {
        return false;
    }
    let (row, columns, rows) = (*w as usize * 3, *w as usize / 8, *h as usize / 8);
    let brightness = |p: &[u8], x: usize, y: usize| {
        let lines = (y * 8..y * 8 + 8).map(|y| &p[y * row + x * 24..][..24]);
        let sum: u32 = lines.flatten().map(|c| u32::from(*c)).sum();
        sum / 192
    };
    let squares = (0..rows).flat_map(|y| (0..columns).map(move |x| (x, y)));
    let other = squares.filter(|&(x, y)| brightness(a, x, y).abs_diff(brightness(b, x, y)) > 12);
    other.count() < rows * columns / 20
}

fn odd_names() {
    for (i, odd) in ODD.into_iter().enumerate() {
        notify::send_with_actions(Slot::Silence, "", odd, odd, &[("use-mic:x", odd)]);
        let first = odd.split(['<', '\0', '\r', ']']).next().unwrap_or_default();
        until(
            &format!("odd name {i}"),
            || matches!(&kept()[..], [(_, xml)] if xml.contains(first)),
        );
        pause(600);
        picture(&format!("toast-odd-{i}"));
        notify::close(Slot::Silence);
        until("closed", || holds(&[]));
    }
    let long = "A name that does not end & goes on ".repeat(100);
    notify::send_with_actions(
        Slot::Silence,
        "",
        &long,
        &long,
        &[("a", &long), ("b", &long)],
    );
    until("names without an end", || holds(&[Slot::Silence]));
    pause(900);
    picture("toast-long");
    notify::close(Slot::Silence);
    until("closed", || holds(&[]));
}

fn for_the_moment() {
    notify::send_transient(
        Slot::Mic,
        "",
        "Now using Microphone Array",
        "Headset is gone.",
    );
    comes_up("one for the moment");
    let start = Instant::now();
    while !holds(&[]) && start.elapsed() < Duration::from_secs(30) {
        pause(200);
    }
    let took = start.elapsed().as_secs();
    check(
        &format!("is gone from the notification centre after {took} s"),
        holds(&[]) && took < 20,
    );
}

fn last_word() {
    let direct = "Zoom Workplace now hears your microphone directly.";
    let long = Duration::from_secs(1);
    notify::send_and_wait(Slot::Power, "", "HushMic has quit", direct, long);
}

/// Another HushMic, which quits with a bubble just coming up: one of another
/// slot, or the last word's own.
pub fn and_quit() {
    notify::send(Slot::Default, "", "Something", "said just before");
    says_its_last_word();
}

pub fn off_and_quit() {
    off("");
    says_its_last_word();
}

fn says_its_last_word() {
    last_word();
    let start = Instant::now();
    toasts::leave();
    let took = start.elapsed().as_millis();
    check(&format!("quitting waits {took} ms for it"), took < 1000);
}

fn quitting() {
    let looks = alone(Slot::Power, last_word);
    let me = std::env::current_exe().unwrap();
    for part in ["toast-and-quit", "toast-off-and-quit"] {
        let quit = Command::new(&me).arg(part).status().unwrap();
        check("one quits right after a notification", quit.success());
        check("its last word stays", holds(&[Slot::Power]));
        follows(part, &looks, 6000);
        close(Slot::Power);
    }

    notify::send(
        Slot::Default,
        "",
        "Something",
        "that stays while HushMic runs",
    );
    off("");
    until("two are there", || holds(&[Slot::Default, Slot::Power]));
    pause(2000);
    last_word();
    let start = Instant::now();
    toasts::leave();
    let took = start.elapsed().as_millis();
    check(&format!("quitting waits {took} ms for it"), took < 1000);
    check("only the last word stays", holds(&[Slot::Power]));
    follows("the last word", &looks, 6000);
    picture("toast-quit");
    // Windows itself loses one now and then (1 of 184 measured).
    let [all, came] = FOLLOW.each_ref().map(|n| n.load(Ordering::Relaxed));
    let what = "bubbles came after one that was taken away";
    check(&format!("{came} of {all} {what}"), all - came <= 1);
    notify::send(Slot::Status, "", "Too late", "");
    pause(500);
    check("nothing more is said", holds(&[Slot::Power]));
    let start = Instant::now();
    while !holds(&[]) && start.elapsed() < Duration::from_secs(80) {
        pause(500);
    }
    let took = start.elapsed().as_secs();
    check(
        &format!("and goes by itself after {took} s"),
        holds(&[]) && (50..75).contains(&took),
    );
}

/// This lab is not a HushMic somebody installed.
pub fn forget() {
    let app = &identity::names().app;
    let sender = format!(r"{}\{app}", identity::SENDERS);
    let name = reg::get(&sender, "DisplayName").unwrap();
    check(
        "Windows was told the name",
        name.and_then(|n| n.as_text()).as_deref() == Some(&identity::names().name),
    );
    for of_all in [
        identity::SENDERS,
        r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings",
        r"Software\Microsoft\Windows\CurrentVersion\PushNotifications\Backup",
    ] {
        reg::remove(&format!(r"{of_all}\{app}")).unwrap();
    }
}

/// The other half of the first check.
pub fn and_die() {
    notify::send_and_wait(
        Slot::Chain,
        "",
        "HushMic could not start",
        "No microphone.",
        Duration::from_secs(5),
    );
    std::process::exit(3);
}

/// Without a desktop, or with notifications switched off in Windows: the
/// program goes on, and says why there was none, once.
pub fn nowhere() {
    notify::on_action(|_, _| {});
    for _ in 0..3 {
        let start = Instant::now();
        off(DIRECT);
        let took = start.elapsed();
        check(
            "nobody waits for a notification",
            took < Duration::from_millis(50),
        );
        pause(300);
    }
    let start = Instant::now();
    toasts::leave();
    let took = start.elapsed().as_millis();
    check(&format!("nor does quitting ({took} ms)"), took < 500);
}

fn said(r: RECT) -> String {
    format!("{}, {} to {}, {}", r.left, r.top, r.right, r.bottom)
}

/// The middle of the button that is alone in its row.
fn button(r: RECT) -> POINT {
    POINT {
        x: (r.left + r.right) / 2,
        y: r.bottom - px(45),
    }
}

/// On the bubble's first line.
fn text(r: RECT) -> POINT {
    POINT {
        x: r.left + px(80),
        y: r.bottom - px(120),
    }
}

/// On the text of one without a button.
pub fn text_alone(r: RECT) -> POINT {
    POINT {
        x: r.left + px(80),
        y: r.bottom - px(45),
    }
}
