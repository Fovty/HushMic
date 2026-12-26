// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Global shortcuts, with keys pressed as a keyboard does.

use super::window::{self, Window};
use super::{check, pause, screen, until, within};
use hushmic::appstate::Keys;
use hushmic::shortcuts::{self, Action, Cmd, PortalEvent};
use hushmic::sys::wide;
use hushmic::win::shell;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{SetKernelObjectSecurity, DACL_SECURITY_INFORMATION};
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, OpenInputDesktop, DESKTOP_SWITCHDESKTOP,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use PortalEvent::{Activated, Deactivated, Unseen};

const MUTE: Action = Action::ToggleMute;
const BYPASS: Action = Action::ToggleBypass;
const TALK: Action = Action::PushToTalk;
const HUSH: Action = Action::PushToMute;
const M: u16 = b'M' as u16;

struct Shortcuts {
    cmds: UnboundedSender<Cmd>,
    events: Receiver<PortalEvent>,
}

impl Shortcuts {
    fn start() -> Shortcuts {
        let (tx, events) = channel();
        let s = Shortcuts {
            cmds: shortcuts::spawn(tx, false),
            events,
        };
        s.all(1000);
        s
    }

    fn set(&self, table: &[(Action, &str)]) {
        let table = table
            .iter()
            .map(|(a, k)| (a.id().to_string(), k.to_string()))
            .collect();
        let _ = self.cmds.send(Cmd::Keys(table));
    }

    /// Everything that is said within this time, one after the other.
    fn all(&self, ms: u64) -> Vec<PortalEvent> {
        let within = Duration::from_millis(ms);
        std::iter::from_fn(|| self.events.recv_timeout(within).ok()).collect()
    }

    fn says(&self, what: &str, expected: &[PortalEvent]) {
        let said = self.all(250);
        if !check(what, said == expected) {
            println!("      said {said:?}");
        }
    }
}

/// Hold the last of `keys` down as a keyboard does: it repeats.
fn hold_on(keys: &[u16], times: usize) {
    screen::hold(keys);
    for _ in 0..times {
        pause(33);
        screen::key(keys[keys.len() - 1], true);
    }
}

/// Press a key and let go of it before HushMic can look: its thread is busy
/// meanwhile.
fn tap_unseen(key: u16) {
    let (busy, begun) = channel();
    let (up, is_up) = channel::<()>();
    let shell = shell::get().expect("the thread with the keys");
    shell.run(move || {
        let _ = busy.send(());
        let _ = is_up.recv_timeout(Duration::from_secs(5));
    });
    let _ = begun.recv_timeout(Duration::from_secs(5));
    screen::tap(&[key]);
    drop(up);
}

pub fn all() {
    let s = Shortcuts::start();
    s.set(&[(MUTE, "ctrl+alt+m"), (TALK, "f13"), (HUSH, "Ctrl+Shift+F9")]);
    let texts: Vec<Keys> = match s.all(500).pop() {
        Some(PortalEvent::Keys(k)) => k.into_iter().map(|(_, k)| k).collect(),
        _ => Vec::new(),
    };
    let text = |k: &str| Keys::Text(k.into());
    let expected = [
        text("Ctrl+Alt+M"),
        Keys::NotSet,
        text("F13"),
        text("Ctrl+Shift+F9"),
    ];
    check("the keys are ours", texts == expected);

    screen::tap(&[VK_LCONTROL, VK_LMENU, M]);
    s.says("Ctrl+Alt+M", &[Activated(MUTE), Deactivated(MUTE)]);
    screen::tap(&[VK_RCONTROL, VK_RMENU, M]);
    s.says("on the right", &[Activated(MUTE), Deactivated(MUTE)]);
    screen::tap(&[VK_LCONTROL, VK_LMENU, VK_LSHIFT, M]);
    s.says("not with Shift as well", &[]);
    screen::tap(&[M]);
    s.says("nor M alone", &[]);
    hold_on(&[VK_LCONTROL, VK_LMENU, M], 20);
    s.says("held on", &[Activated(MUTE), Deactivated(MUTE)]);
    screen::let_go(&[VK_LCONTROL, VK_LMENU, M]);
    s.says("and let go", &[]);

    hold_on(&[VK_F13], 20);
    s.says("F13 goes down", &[Activated(TALK)]);
    screen::key(VK_F13, false);
    let start = std::time::Instant::now();
    let end = s.events.recv_timeout(Duration::from_secs(5));
    let took = start.elapsed();
    check(
        &format!("and up (seen after {} ms)", took.as_millis()),
        end == Ok(Deactivated(TALK)) && took < Duration::from_millis(50),
    );
    // the main key counts, whichever is let go first
    screen::hold(&[VK_LCONTROL, VK_LSHIFT, VK_F9]);
    pause(100);
    screen::let_go(&[VK_LCONTROL, VK_LSHIFT]);
    s.says("Ctrl and Shift let go before F9", &[Activated(HUSH)]);
    screen::key(VK_F9, false);
    s.says("then F9", &[Deactivated(HUSH)]);
    screen::tap(&[VK_F13]);
    s.says("a tap", &[Activated(TALK), Deactivated(TALK)]);

    // both held, one inside the other
    screen::hold(&[VK_LCONTROL, VK_LSHIFT, VK_F9]);
    pause(60);
    screen::tap(&[VK_LCONTROL, VK_LMENU, M]);
    screen::let_go(&[VK_LCONTROL, VK_LSHIFT, VK_F9]);
    let said = s.all(250);
    check(
        "a held one ends with its key, whatever comes between",
        said.first() == Some(&Activated(HUSH)) && said.last() == Some(&Deactivated(HUSH)),
    );

    // chosen in the window: the keys are down when they become ours
    s.set(&[]);
    s.all(300);
    hold_on(&[VK_LCONTROL, VK_LMENU, M], 3);
    s.set(&[(MUTE, "Ctrl+Alt+M")]);
    let news = |e: &PortalEvent| !matches!(e, PortalEvent::Keys(_));
    hold_on(&[M], 20);
    let used = s.all(300).into_iter().filter(news).count();
    check("choosing a key does not use it", used == 0);
    screen::let_go(&[VK_LCONTROL, VK_LMENU, M]);
    pause(100);
    screen::tap(&[VK_LCONTROL, VK_LMENU, M]);
    s.says("the next press does", &[Activated(MUTE), Deactivated(MUTE)]);
    with_ctrl(&s);
    while_windows_change(&s);
    over_closed(&s);

    s.set(&[(MUTE, "Ctrl+Alt+M")]);
    s.all(300);
    shortcuts::shutdown(&s.cmds, Duration::from_secs(2));
    screen::tap(&[VK_LCONTROL, VK_LMENU, M]);
    s.says("nothing more once HushMic has quit", &[]);
}

/// Ctrl makes other keys of some, in Windows' table of a keyboard's numbers.
fn with_ctrl(s: &Shortcuts) {
    const CTRL: u16 = 0x1D;
    for (keys, number, called) in [
        ("Ctrl+Pause", 0xE046, "Ctrl+Pause"),
        ("Ctrl+ScrollLock", 0x46, "Ctrl+Pause"),
        ("Ctrl+NumLock", 0x45, "Ctrl+NumLock"),
    ] {
        s.set(&[]);
        s.all(300);
        s.set(&[(MUTE, keys)]);
        let ours = |e: &PortalEvent| match e {
            PortalEvent::Keys(k) => k.contains(&(MUTE, Keys::Text(called.into()))),
            _ => false,
        };
        check(
            &format!("{keys} is called {called}"),
            s.all(300).iter().any(ours),
        );
        let events = [(CTRL, true), (number, true), (number, false), (CTRL, false)];
        for (key, down) in events {
            screen::scan(key, down);
        }
        s.says(keys, &[Activated(MUTE), Deactivated(MUTE)]);
    }
}

/// A key stays held while other windows come to the front, although for some
/// milliseconds none is there each time.
fn while_windows_change(s: &Shortcuts) {
    let both = [60, 660].map(|x| Window::show("one of two", x));
    both[1].play();
    s.set(&[(HUSH, "F14")]);
    s.all(300);
    for i in 1..=3 {
        screen::key(VK_F14, true);
        s.says(&format!("held, {i}"), &[Activated(HUSH)]);
        let there = (0..10).all(|n| both[n % 2].swap_in());
        check("ten windows came to the front", there);
        s.says("it is still held", &[]);
        screen::key(VK_F14, false);
        s.says("and let go", &[Deactivated(HUSH)]);
    }
}

const CLOSED: &str = "shell-lab, closed to all others";

/// Some games let no other program ask what they are. Keys pressed over one
/// arrive all the same, and their release is there to be seen.
fn over_closed(s: &Shortcuts) {
    let me = std::env::current_exe().expect("the lab's own path");
    let mut game = Command::new(me);
    let game = game.arg("closed").stdout(Stdio::null()).spawn();
    let mut game = game.expect("the lab once more");
    until("a program that is closed to all others is in front", || {
        screen::titled(CLOSED).is_some_and(|w| Window(w as isize).is_in_front())
    });
    // SAFETY: plain calls; the handle is checked and closed.
    let asked = unsafe {
        let game = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, game.id());
        !game.is_null() && CloseHandle(game) != 0
    };
    check("nobody can ask what it is", !asked);
    s.set(&[(TALK, "F13"), (HUSH, "F14")]);
    s.all(300);
    // Nothing tells yet that this one does not hide the keyboard.
    tap_unseen(VK_F14);
    s.says(
        "a tap nobody saw mutes for good",
        &[Activated(HUSH), Unseen(HUSH)],
    );
    for (key, action) in [(VK_F13, TALK), (VK_F14, HUSH)] {
        hold_on(&[key], 5);
        s.says(&format!("{} held", action.id()), &[Activated(action)]);
        screen::key(key, false);
        s.says("and let go", &[Deactivated(action)]);
    }
    screen::tap(&[VK_F14]);
    s.says("a tap", &[Activated(HUSH), Deactivated(HUSH)]);
    let _ = game.kill();
    let _ = game.wait();
}

/// The other half of [`over_closed`], which ends it.
pub fn closed() {
    if close_to_all_others() {
        Window::show(CLOSED, 60).bring_to_front();
        pause(60_000);
    }
}

/// Nobody can ask any more what this process is.
fn close_to_all_others() -> bool {
    let nobody = wide("D:");
    let mut allowed = std::ptr::null_mut();
    // SAFETY: a NUL-terminated text that outlives the call, one pointer to
    // write, and this process itself. The list is left to its end.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            nobody.as_ptr(),
            SDDL_REVISION_1,
            &mut allowed,
            std::ptr::null_mut(),
        ) != 0
            && SetKernelObjectSecurity(GetCurrentProcess(), DACL_SECURITY_INFORMATION, allowed) != 0
    }
}

/// A key is held, and then the user cannot be at it any more: Windows asks
/// for an administrator's consent (somebody has to answer or close that),
/// or the screen is locked, which this ends with.
pub fn away() {
    let s = Shortcuts::start();
    s.set(&[(HUSH, "F14")]);
    s.all(500);
    let held = |what: &str| {
        screen::key(VK_F14, true);
        s.says("held", &[Activated(HUSH)]);
        println!("      now: {what}");
    };
    let hidden = |what: &str| {
        let said = s.events.recv_timeout(Duration::from_secs(10));
        check(
            &format!("{what}: the release is not waited for"),
            said == Ok(Unseen(HUSH)),
        );
        let more = s.all(1500);
        check("and nothing else is said", more.is_empty());
    };
    held("consent");
    std::thread::spawn(|| {
        let (verb, program) = (wide("runas"), wide("cmd.exe"));
        let none = std::ptr::null();
        // SAFETY: NUL-terminated texts that outlive the call.
        let r = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                program.as_ptr(),
                none,
                none,
                SW_SHOWNORMAL,
            )
        };
        println!("      the prompt was answered: {}", r as usize);
    });
    hidden("a prompt for consent");
    let start = std::time::Instant::now();
    while !at_the_screen() && start.elapsed() < Duration::from_secs(60) {
        pause(100);
    }
    check("the prompt is gone", at_the_screen());
    pause(1000);
    screen::key(VK_F14, false);
    s.says("the key let go says nothing", &[]);
    screen::tap(&[VK_F14]);
    s.says(
        "the next press counts",
        &[Activated(HUSH), Deactivated(HUSH)],
    );

    held("the lock screen");
    let mut lock = Command::new("rundll32");
    check(
        "locked",
        lock.arg("user32.dll,LockWorkStation").status().is_ok(),
    );
    hidden("the lock screen");
    shortcuts::shutdown(&s.cmds, Duration::from_secs(2));
}

/// The keyboard is this desktop's, not a prompt's or the lock screen's.
fn at_the_screen() -> bool {
    // SAFETY: plain calls; the handle is checked and closed.
    unsafe {
        let desktop = OpenInputDesktop(0, 0, DESKTOP_SWITCHDESKTOP);
        !desktop.is_null() && CloseDesktop(desktop) != 0
    }
}

const STRONGER: &str = "shell-lab, as administrator";
const LISTENS: &str = "shell-lab, listening";

/// The window of the other half, which may be started later.
fn comes(title: &str) -> Window {
    let mut window = None;
    within(40, title, || {
        window = screen::titled(title);
        window.is_some()
    });
    Window(window.map_or(0, |w| w as isize))
}

/// How often that window comes to the front while a key is held.
const TIMES: usize = 40;

/// While a program that runs as administrator is in front, Windows tells
/// HushMic only the presses with Ctrl, Alt or Win, and no release: the same
/// if that program lets nobody ask what it is. It is the lab once more,
/// started so at the same time, with the part `stronger`: keys have to come
/// from there, as Windows takes none for it from this one.
pub fn over_stronger() {
    let s = Shortcuts::start();
    s.set(&[
        (MUTE, "Alt+F15"),
        (BYPASS, "F15"),
        (TALK, "Win+F13"),
        (HUSH, "Ctrl+F14"),
    ]);
    println!("      {:?}", s.all(500));
    window::clear();
    let _here = Window::show(LISTENS, 660);
    let other = comes(STRONGER);
    let (mut said, start) = (Vec::new(), std::time::Instant::now());
    while other.is_there() {
        for e in s.all(100) {
            println!("      {:5} ms: {e:?}", start.elapsed().as_millis());
            said.push(e);
        }
    }
    // F15 alone is told only where that window is not in front, at the end.
    let once = || {
        let mute = [Activated(MUTE), Deactivated(MUTE)];
        let talk = [Unseen(TALK)];
        let hush = (0..1 + TIMES).flat_map(|_| [Activated(HUSH), Unseen(HUSH)]);
        let alone = [Activated(BYPASS), Deactivated(BYPASS)];
        mute.into_iter().chain(talk).chain(hush).chain(alone)
    };
    let expected: Vec<PortalEvent> = once().chain(once()).collect();
    check("what is hidden is said to be", said == expected);
    let early = said.iter().filter(|e| **e == Deactivated(HUSH)).count();
    let all = 2 * (1 + TIMES);
    check(
        &format!("{early} of {all} holds were taken for over"),
        early == 0,
    );
    shortcuts::shutdown(&s.cmds, Duration::from_secs(2));
}

/// The other half of [`over_stronger`]. It says what it does when.
pub fn stronger() {
    let weak = comes(LISTENS);
    pause(500);
    let w = Window::show(STRONGER, 60);
    w.play();
    pause(500);
    let start = std::time::Instant::now();
    let press = |what: &str, keys: &[u16]| {
        println!("      {:5} ms: {what}", start.elapsed().as_millis());
        hold_on(keys, 15);
        screen::let_go(keys);
        pause(500);
    };
    let hush = [VK_LCONTROL, VK_F14];
    for closed in [false, true] {
        if closed {
            check("nobody can ask what it is", close_to_all_others());
        }
        w.bring_to_front();
        press("Alt+F15", &[VK_LMENU, VK_F15]);
        press("F15", &[VK_F15]);
        press("Win+F13", &[VK_LWIN, VK_F13]);
        press("Ctrl+F14", &hush);
        println!("      {:5} ms: held", start.elapsed().as_millis());
        let mut there = 0;
        for i in 0..TIMES as u64 {
            let mine = weak.swap_in();
            hold_on(&hush, 1);
            // at another moment between two looks each time
            pause(i % 16);
            there += usize::from(mine && w.swap_in());
            // the keyboard's repeats of it are no new press over here
            hold_on(&[VK_F14], 3);
            screen::let_go(&hush);
            pause(30);
        }
        check("it came to the front each time", there == TIMES);
        weak.bring_to_front();
        press("F15", &[VK_F15]);
    }
}
