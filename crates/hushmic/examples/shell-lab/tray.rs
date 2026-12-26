// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The icon next to the clock, and its menu.

use super::{check, pause, screen, until, within};
use hushmic::config::{Config, TrayIcon};
use hushmic::controller::RunMode;
use hushmic::desktop::{self, Look, Scheme};
use hushmic::pipewire::Source;
use hushmic::tray::{icon_style_for, HushMicTray, TrayCmd, TrayExtras, TrayStatus};
use hushmic::traylink::{self, TrayLink};
use hushmic::win::reg::{self, Key, Value};
use hushmic::win::shell;
use std::path::Path;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, POINT, RECT};
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::{
    OpenProcess, TerminateProcess, PROCESS_SUSPEND_RESUME, PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::{Shell_NotifyIconGetRect, NOTIFYICONIDENTIFIER};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const STATES: [(TrayStatus, RunMode, &str); 5] = [
    (TrayStatus::Active, RunMode::Suppress, "on"),
    (TrayStatus::Off, RunMode::Suppress, "off"),
    (TrayStatus::Bypass, RunMode::Bypass, "bypass"),
    (TrayStatus::Mute, RunMode::Mute, "mute"),
    (TrayStatus::Error, RunMode::Suppress, "error"),
];

pub struct Tray {
    link: TrayLink,
    pub picked: Receiver<TrayCmd>,
}

impl Tray {
    pub fn show() -> Tray {
        let (cmd_tx, picked) = channel();
        let cfg = Config {
            enabled: true,
            ..Config::default()
        };
        let mic = |name: &str, description: &str| Source {
            name: name.into(),
            description: description.into(),
        };
        let tray = HushMicTray {
            profile: cfg.profile_for(None),
            icon_style: icon_style_for(&cfg),
            mics: vec![
                mic("jabra", "Headset Microphone (Jabra Evolve 65 & more)"),
                mic("array", "Microphone Array (Intel® Smart Sound Technology)"),
            ],
            cfg,
            cmd_tx,
            status: TrayStatus::Active,
            mode: RunMode::default(),
            engine: None,
            engine_light_configured: false,
            extras: TrayExtras::default(),
        };
        let link = traylink::try_spawn(tray).expect("the thread for the icon");
        until("the taskbar takes the icon", || link.is_sni());
        let tray = Tray { link, picked };
        out_of_the_overflow(&std::env::current_exe().unwrap(), || tray.place());
        tray
    }

    /// Open the menu.
    pub fn ask(&self) {
        if let Some(r) = self.place() {
            screen::click(screen::middle(r), true);
        }
        until("its menu is open", || popup().is_some());
        pause(400);
    }

    pub fn set(&self, f: impl FnOnce(&mut HushMicTray)) {
        self.link.update(f);
        pause(700);
    }

    /// Where the icon is on the screen.
    pub fn place(&self) -> Option<RECT> {
        place()
    }
}

fn place() -> Option<RECT> {
    place_of(shell::get().ok()?.window() as HWND)
}

/// Where the icon of the hidden `window` is.
pub fn place_of(window: HWND) -> Option<RECT> {
    // SAFETY: plain data, zero is valid for every field; the struct with
    // its size, and one to write.
    unsafe {
        let mut id: NOTIFYICONIDENTIFIER = std::mem::zeroed();
        id.cbSize = size_of_val(&id) as u32;
        id.hWnd = window;
        id.uID = 1;
        let mut r: RECT = std::mem::zeroed();
        (Shell_NotifyIconGetRect(&id, &mut r) >= 0).then_some(r)
    }
}

/// Windows puts new icons behind the arrow. A user takes them out in
/// Settings, which is this value. Explorer writes the entry when it first
/// sees the icon: one that is removed while it runs (uninstalling HushMic
/// does so) comes back only with the next Explorer.
pub fn out_of_the_overflow(program: &Path, place: impl Fn() -> Option<RECT>) {
    const ICONS: &str = r"Control Panel\NotifyIconSettings";
    let its = |key: &String| {
        let path = reg::get(&format!(r"{ICONS}\{key}"), "ExecutablePath");
        let path = path.ok().flatten().and_then(|v| v.as_text());
        path.is_some_and(|p| Path::new(&p) == program)
    };
    let mut key = None;
    until("Windows lists the icon in its settings", || {
        key = reg::below(ICONS).unwrap().into_iter().find(its);
        key.is_some()
    });
    let Some(key) = key else { return };
    let promoted = Value {
        kind: REG_DWORD,
        bytes: vec![1, 0, 0, 0],
    };
    Key::create(&format!(r"{ICONS}\{key}"), true)
        .and_then(|k| k.set("IsPromoted", &promoted))
        .unwrap();
    until("the icon is on the taskbar itself", || {
        let taskbar = screen::window("Shell_TrayWnd").map(screen::rect_of);
        matches!((place(), taskbar), (Some(i), Some(t)) if i.top >= t.top)
    });
}

/// The part of the taskbar with the icons and the clock.
pub fn corner() -> RECT {
    let r = screen::window("Shell_TrayWnd")
        .map(screen::rect_of)
        .unwrap();
    RECT {
        left: r.right - (r.right - r.left) / 3,
        ..r
    }
}

pub fn icon() {
    let tray = Tray::show();
    let name = |set: &str, state: &str| format!("icon-{set}-{state}");
    for (choice, set) in [(TrayIcon::Auto, "auto"), (TrayIcon::Symbolic, "mono")] {
        for (status, mode, state) in STATES {
            tray.set(|t| {
                t.cfg.tray_icon = choice;
                t.icon_style = icon_style_for(&t.cfg);
                t.cfg.enabled = status != TrayStatus::Off;
                t.status = status;
                t.mode = mode;
            });
            screen::picture(&name(set, state), corner());
        }
    }
    // the tooltip
    tray.set(|t| {
        t.status = TrayStatus::Active;
        t.mode = RunMode::Suppress;
        t.extras.apps = Some("Zoom Workplace".into());
        t.extras.mic = Some("Headset Microphone (Jabra Evolve 65 & more)".into());
    });
    if let Some(r) = tray.place() {
        let there = screen::middle(r);
        screen::move_to(POINT {
            x: there.x - 40,
            ..there
        });
        pause(100);
        screen::move_to(there);
        pause(1500);
        screen::picture("icon-tip", screen::wider(r, 170));
        screen::move_to(screen::ASIDE);
    }
    drop(tray);
    pause(500);
    check("the icon goes with HushMic", place().is_none());
}

/// The open menu down to the taskbar's lower edge.
pub fn menu_with_taskbar() -> RECT {
    let menu = popup().map(screen::rect_of).unwrap_or(corner());
    RECT {
        bottom: corner().bottom,
        ..screen::wider(menu, 60)
    }
}

/// The icon of the HushMic that runs already, as after signing in.
pub fn there() {
    let place = || screen::hushmics(None).and_then(place_of);
    until("HushMic has its icon", || place().is_some());
    pause(1000);
    screen::picture("there", corner());
}

/// A context menu that is open.
fn popup() -> Option<HWND> {
    screen::window("#32768")
}

pub fn menu() {
    let tray = Tray::show();
    let Some(place) = tray.place() else {
        check("the icon has a place", false);
        return;
    };
    let at = screen::middle(place);
    let nothing = |what: &str| {
        let more = tray.picked.recv_timeout(Duration::from_millis(400));
        check(what, more.is_err());
    };
    screen::click(at, false);
    let first = tray.picked.recv_timeout(Duration::from_secs(5));
    check("a click opens HushMic", matches!(first, Ok(TrayCmd::Open)));
    nothing("and nothing else");
    screen::click(at, false);
    screen::click(at, false);
    let both = [(); 2].map(|()| tray.picked.recv_timeout(Duration::from_secs(5)));
    let both = both.iter().all(|c| matches!(c, Ok(TrayCmd::Open)));
    check("so does each of a double click", both);
    nothing("and nothing else");

    screen::click(at, true);
    until("a right click opens the menu", || popup().is_some());
    pause(400);
    if let Some(m) = popup() {
        screen::picture("menu", screen::wider(screen::rect_of(m), 60));
    }
    screen::tap(&[VK_ESCAPE]);
    until("Esc closes it", || popup().is_none());
    nothing("without a choice");

    // with the keyboard: up from the bottom is Quit, then the submenus
    screen::click(at, true);
    until("the menu is open again", || popup().is_some());
    pause(300);
    for _ in 0..2 {
        screen::tap(&[VK_UP]);
        pause(80);
    }
    screen::tap(&[VK_RIGHT]);
    pause(700);
    let (w, h) = screen::size();
    let half = RECT {
        left: w / 3,
        top: h / 4,
        right: w,
        bottom: h,
    };
    screen::picture("menu-strength", half);
    screen::tap(&[VK_ESCAPE]);
    pause(200);
    screen::tap(&[VK_ESCAPE]);
    until("Esc twice closes both", || popup().is_none());
    nothing("still without a choice");

    // a click elsewhere closes it too
    screen::click(at, true);
    until("the menu is open a third time", || popup().is_some());
    pause(300);
    screen::click(
        windows_sys::Win32::Foundation::POINT { x: 500, y: 200 },
        false,
    );
    until("a click elsewhere closes it", || popup().is_none());
    nothing("and chooses nothing");
    without_a_mouse(&tray);
}

/// Win+B goes to the arrow before the icons, and Right to ours, which is
/// the first.
fn without_a_mouse(tray: &Tray) {
    let go = || {
        screen::tap(&[VK_LWIN, b'B' as u16]);
        pause(700);
        screen::tap(&[VK_RIGHT]);
        pause(400);
    };
    let opens = || {
        let first = tray.picked.recv_timeout(Duration::from_secs(5));
        // Windows says Enter twice
        pause(500);
        let _ = tray.picked.try_iter().count();
        matches!(first, Ok(TrayCmd::Open))
    };
    go();
    screen::tap(&[VK_RETURN]);
    check("Enter on the icon opens HushMic", opens());
    go();
    screen::tap(&[VK_APPS]);
    until("the menu key opens the menu", || popup().is_some());
    pause(400);
    screen::picture("menu-by-key", menu_with_taskbar());
    screen::tap(&[VK_DOWN]);
    pause(100);
    screen::tap(&[VK_RETURN]);
    check("its first entry opens HushMic", opens());
    go();
    screen::tap(&[VK_LSHIFT, VK_F10]);
    until("so do Shift and F10", || popup().is_some());
    screen::tap(&[VK_ESCAPE]);
    until("Esc closes that", || popup().is_none());
    pause(400);
    // the icon has the keyboard again
    screen::tap(&[VK_RETURN]);
    check("and the icon can be used on", opens());
    screen::tap(&[VK_ESCAPE]);
}

/// A process that stands still until the value goes.
struct Still(HANDLE);

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtSuspendProcess(process: HANDLE) -> i32;
    fn NtResumeProcess(process: HANDLE) -> i32;
}

impl Still {
    fn of(window: HWND) -> Still {
        // SAFETY: one number to write; the handle is checked.
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(window, &mut pid);
            let process = OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid);
            assert!(!process.is_null(), "it cannot be stopped");
            let still = Still(process);
            assert_eq!(NtSuspendProcess(process), 0);
            still
        }
    }
}

impl Drop for Still {
    fn drop(&mut self) {
        // SAFETY: a live handle, closed once.
        unsafe {
            NtResumeProcess(self.0);
            CloseHandle(self.0);
        }
    }
}

/// The state changes while Explorer hangs. Windows lets some of the calls
/// about the icon wait and refuses others, and nobody tells HushMic when
/// Explorer goes on: soon after, the icon shows what is so then.
fn while_explorer_hangs(tray: &Tray) {
    let drawn = || tray.place().map(|r| screen::pixels(r).2);
    let shows = |(status, mode, _): (TrayStatus, RunMode, &str)| {
        tray.set(|t| (t.status, t.mode) = (status, mode));
        drawn()
    };
    let [mute, on] = [STATES[3], STATES[0]].map(shows);
    check("one can see the state", mute.is_some() && mute != on);
    let still = Still::of(screen::window("Shell_TrayWnd").expect("a taskbar"));
    // for ten seconds; the last one is mute
    for (status, mode, _) in STATES.into_iter().cycle().take(14) {
        tray.set(|t| (t.status, t.mode) = (status, mode));
    }
    drop(still);
    within(15, "it goes on, and the icon shows what is so", || {
        drawn() == mute
    });
    screen::picture("icon-after-hanging", corner());
}

/// Explorer ends and comes back: so does the icon, in the state it has by
/// then.
pub fn explorer() {
    let tray = Tray::show();
    while_explorer_hangs(&tray);
    let old = screen::window("Shell_TrayWnd").expect("a taskbar");
    let mut pid = 0;
    // SAFETY: one number to write; the handle is checked and closed. As
    // after a crash, Windows starts it again (with the code 1, which "End
    // task" uses, it would not).
    unsafe {
        GetWindowThreadProcessId(old, &mut pid);
        let explorer = OpenProcess(PROCESS_TERMINATE, 0, pid);
        assert!(!explorer.is_null(), "Explorer cannot be ended");
        TerminateProcess(explorer, 0xc000_0005);
        CloseHandle(explorer);
    }
    until("Explorer is gone", || {
        screen::window("Shell_TrayWnd") != Some(old)
    });
    let start = Instant::now();
    tray.link.update(|t| {
        t.status = TrayStatus::Mute;
        t.mode = RunMode::Mute;
    });
    let took = start.elapsed();
    check(
        &format!(
            "a change meanwhile waits for nobody ({} us)",
            took.as_micros()
        ),
        took < Duration::from_millis(5),
    );
    let there = || screen::window("Shell_TrayWnd").is_some();
    until("a new taskbar is there", there);
    if !there() {
        // nobody's desktop stays without one
        let _ = std::process::Command::new("explorer.exe").spawn();
        until("a taskbar is there, started from here", there);
    }
    until("with the icon", || {
        tray.place().is_some() && tray.link.is_sni()
    });
    pause(3000);
    screen::picture("icon-after-explorer", corner());
    if let Some(r) = tray.place() {
        screen::click(screen::middle(r), false);
        let first = tray.picked.recv_timeout(Duration::from_secs(5));
        check(
            "which opens HushMic as before",
            matches!(first, Ok(TrayCmd::Open)),
        );
    }
}

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const APPS: &str = "AppsUseLightTheme";
const SYSTEM: &str = "SystemUsesLightTheme";

/// What Settings › Personalization › Colors does.
fn set_theme(name: &str, value: Option<&Value>) {
    let key = Key::create(PERSONALIZE, true).unwrap();
    match value {
        Some(v) => key.set(name, v).unwrap(),
        None => key.unset(name).unwrap(),
    }
    let what = hushmic::sys::wide("ImmersiveColorSet");
    // SAFETY: a NUL-terminated text that outlives the call; a window that
    // does not answer is not waited for.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            what.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            1000,
            std::ptr::null_mut(),
        );
    }
}

fn light(on: bool) -> Value {
    Value {
        kind: REG_DWORD,
        bytes: vec![u8::from(on), 0, 0, 0],
    }
}

/// Light or dark, for programs and for the taskbar.
pub struct Theme([Option<Value>; 2]);

impl Theme {
    pub fn now() -> Theme {
        Theme([APPS, SYSTEM].map(|n| reg::get(PERSONALIZE, n).unwrap()))
    }

    pub fn set(is_light: bool) {
        for name in [APPS, SYSTEM] {
            set_theme(name, Some(&light(is_light)));
        }
    }

    pub fn put_back(&self) {
        for (name, value) in [APPS, SYSTEM].into_iter().zip(&self.0) {
            set_theme(name, value.as_ref());
        }
    }
}

pub fn theme() {
    let before = Theme::now();
    let tray = Tray::show();
    let (tx, looks) = channel();
    // It goes on after this part, and tells of the next ones' themes.
    let report = move |l| {
        let _ = tx.send(l);
    };
    let reader = desktop::spawn(report, None);
    let first = looks.recv_timeout(Duration::from_secs(5)).unwrap();
    check("the look is known at once", first.scheme.is_some());
    let next = |what: &str, is: &dyn Fn(Look) -> bool| {
        let mut last = None;
        while let Ok(l) = looks.recv_timeout(Duration::from_secs(3)) {
            last = Some(l);
            if is(l) {
                break;
            }
        }
        check(what, last.is_some_and(is));
    };
    for (word, on, scheme) in [
        ("dark", false, Scheme::Dark),
        ("light", true, Scheme::Light),
    ] {
        set_theme(APPS, Some(&light(!on)));
        while looks.recv_timeout(Duration::from_millis(500)).is_ok() {}
        set_theme(APPS, Some(&light(on)));
        next(&format!("programs go {word}"), &|l| {
            l.scheme == Some(scheme)
        });
        set_theme(SYSTEM, Some(&light(on)));
        pause(1500);
        check(
            &format!("the taskbar is {word}"),
            desktop::taskbar_is_light() == on,
        );
        for (choice, set) in [
            (TrayIcon::Auto, "auto"),
            (TrayIcon::Color, "color"),
            (TrayIcon::Symbolic, "mono"),
        ] {
            for (status, mode, state) in STATES {
                tray.set(|t| {
                    t.cfg.tray_icon = choice;
                    t.icon_style = icon_style_for(&t.cfg);
                    t.status = status;
                    t.mode = mode;
                });
                screen::picture(&format!("icon-{word}-{set}-{state}"), corner());
            }
        }
    }
    // What Settings › Accessibility › Visual effects does.
    let effects = || reg::get(r"Control Panel\Desktop", "UserPreferencesMask").unwrap();
    let (effects_before, moves) = (effects(), first.reduced_motion == Some(false));
    for on in [!moves, moves] {
        // SAFETY: this setting takes its value in the pointer's place.
        unsafe {
            SystemParametersInfoW(
                SPI_SETCLIENTAREAANIMATION,
                0,
                usize::from(on) as *mut _,
                SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
            )
        };
        next(
            &format!("animations {}", if on { "on" } else { "off" }),
            &|l| l.reduced_motion == Some(!on),
        );
    }
    check("the effects are as before", effects() == effects_before);
    before.put_back();
    check("all as it was", reader.first(Duration::ZERO) == Some(first));
}
