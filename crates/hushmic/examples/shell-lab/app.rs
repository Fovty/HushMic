// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! HushMic itself, used as somebody does who sits at the computer: its
//! window comes to the front whichever way it is asked for, also by a click
//! on a notification, files dropped on it arrive, and Quit leaves nothing
//! behind.
//!
//! It gets a home folder of its own.

use super::window::{self, Window};
use super::{check, files, pause, screen, the_program, toasts, tray, until};
use hushmic::appstate::AppState;
use hushmic::control;
use hushmic::watch::Feed;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::Arc;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, POINT, RECT};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

struct App {
    exe: PathBuf,
    daemon: Child,
    feed: Feed,
}

/// The program a window is of.
fn program(window: HWND) -> Option<PathBuf> {
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    // SAFETY: plain calls; the handle is checked and closed, the buffer has
    // its size.
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(process);
        (ok != 0).then(|| String::from_utf16_lossy(&path[..len as usize]).into())
    }
}

impl App {
    /// Its window on the screen.
    fn window(&self) -> Option<HWND> {
        let of_it = |w: &screen::Shown| {
            w.title == "HushMic" && program(w.window).as_deref() == Some(&*self.exe)
        };
        screen::all().into_iter().find(of_it).map(|w| w.window)
    }

    fn in_front(&self) -> bool {
        let w = self.window();
        w.is_some() && w == Some(files::in_front())
    }

    fn close(&self) {
        let window = self.window().unwrap_or(std::ptr::null_mut());
        // SAFETY: no pointers; a window that has gone refuses it.
        unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
        until("closed, it goes", || self.window().is_none());
    }

    fn state(&self) -> Arc<AppState> {
        self.feed.latest().unwrap_or_default()
    }

    /// Where its icon is.
    fn icon(&self) -> Option<RECT> {
        tray::place_of(screen::hushmics(Some(self.daemon.id()))?)
    }

    /// Start it once more, as from the Start menu.
    fn again(&self, words: &[&str]) {
        let ended = Command::new(&self.exe).args(words).status().unwrap();
        check(
            &format!("started again {words:?}: {ended}"),
            ended.success(),
        );
    }
}

impl Drop for App {
    /// Whatever went wrong, it does not stay.
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

pub fn all() {
    let home = std::env::temp_dir().join("shell-lab home");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    // Before any other thread: the names, the sockets and the program
    // started below go by it.
    std::env::set_var("HUSHMIC_HOME", &home);
    let exe = the_program();

    window::clear();
    let other = Window::show("another program", 700);
    other.bring_to_front();
    let mut app = App {
        daemon: Command::new(&exe).spawn().expect("hushmic.exe"),
        feed: Feed::connect_default(|| {}),
        exe,
    };
    until("its window comes up", || app.window().is_some());
    until("in front", || app.in_front());
    until("it runs", || app.feed.connected());
    pause(2500);
    screen::picture("app-first", files::whole());
    let first = app.window();

    other.bring_to_front();
    app.again(&[]);
    until("the window that is open comes to the front", || {
        app.in_front()
    });
    check("it is the same one", app.window() == first);

    window::clear();
    let other = Window::show("another program, again", 700);
    other.bring_to_front();
    app.again(&[]);
    until("out of the taskbar as well", || app.in_front());
    check("the same one", app.window() == first);

    by_the_icon(&app, &other);
    with_files(&app, &other);
    quit(&mut app, &other);
    drop(app);
    let _ = std::fs::remove_dir_all(&home);
}

fn shows_the_mode(app: &App) {
    screen::move_to(screen::ASIDE);
    pause(500);
    let drawn = || app.icon().map(|r| screen::pixels(r).2);
    let on = drawn();
    app.again(&["mode", "mute"]);
    until("the icon shows that it is muted", || {
        drawn().is_some_and(|d| Some(d) != on)
    });
    screen::picture("app-icon-muted", tray::corner());
    app.again(&["mode", "suppress"]);
    until("and that it is not any more", || drawn() == on);
}

fn by_the_icon(app: &App, other: &Window) {
    until("it has an icon", || app.icon().is_some());
    tray::out_of_the_overflow(&app.exe, || app.icon());
    let click = || {
        if let Some(r) = app.icon() {
            screen::click(screen::middle(r), false);
        }
    };
    shows_the_mode(app);
    let before = app.window();
    other.bring_to_front();
    click();
    until("a click on it brings the window to the front", || {
        app.in_front()
    });
    check("the same one", app.window() == before);
    toasts::nobody_elses_is_up();
    app.close();
    pause(1500);
    check("and HushMic runs on", app.feed.connected());
    // Which it says the first time, without a button.
    other.bring_to_front();
    if let Some(r) = toasts::comes_up("it says so") {
        screen::click(toasts::text_alone(r), false);
    }
    until("a click on that opens the window", || {
        app.window().is_some()
    });
    until("in front", || app.in_front());
    pause(1500);
    app.close();
    // Many people click twice on every icon; the second click gives the
    // front to the taskbar while the window is still on its way.
    other.bring_to_front();
    click();
    click();
    until("a double click opens a new one", || app.window().is_some());
    until("in front", || app.in_front());
    pause(2000);
    check("and it stays there", app.in_front());
    let new = app.window();
    other.bring_to_front();
    click();
    click();
    pause(1500);
    check(
        "a double click brings it to the front",
        app.in_front() && app.window() == new,
    );
}

fn with_files(app: &App, other: &Window) {
    let folder = files::Folder::new();
    let names = || -> Vec<String> {
        let state = app.state();
        let name = |path: &str| path.rsplit('\\').next().unwrap_or_default().to_string();
        state.files.jobs.iter().map(|j| name(&j.path)).collect()
    };
    // Its pages take no files before.
    let (code, said) = control::client_run(&["ui", "first-run", "done"].map(String::from));
    check(&format!("the first run is over {said}"), code == 0);
    other.bring_to_front();
    app.again(&["open-files", folder.has("one.wav").to_str().unwrap()]);
    until("a file opened with it is on its page", || {
        names() == ["one.wav"]
    });
    until("and the window in front", || app.in_front());
    pause(1500);

    let dragged = ["two & three.mp3", "четыре.mkv", "a folder"].map(|n| folder.has(n));
    let source = Window::show("a folder with recordings", 0);
    source.drags(&dragged);
    let to = app.window().map(screen::rect_of).map(screen::middle);
    let (Some(a), Some(b)) = (source.uncovered(), to) else {
        check("both windows are there", false);
        return;
    };
    screen::move_to(a);
    pause(100);
    screen::press(true);
    pause(300);
    for step in 1..=20 {
        screen::move_to(POINT {
            x: a.x + (b.x - a.x) * step / 20,
            y: a.y + (b.y - a.y) * step / 20,
        });
        pause(30);
    }
    pause(500);
    screen::picture("app-drag", files::whole());
    screen::press(false);
    until("two dropped files are on the page", || names().len() >= 3);
    pause(1500);
    println!("      {:?}", names());
    check(
        "the folder is not",
        !names().iter().any(|n| n == "a folder"),
    );
    screen::picture("app-dropped", files::whole());
}

/// Quit in the menu: from its top, up is the last entry.
fn choose_quit(app: &App) {
    let Some(r) = app.icon() else {
        check("the icon is there", false);
        return;
    };
    screen::click(screen::middle(r), true);
    until("its menu opens", || screen::window("#32768").is_some());
    pause(400);
    screen::picture("app-menu", files::whole());
    screen::tap(&[VK_UP]);
    pause(100);
    screen::tap(&[VK_RETURN]);
}

fn quit(app: &mut App, other: &Window) {
    other.bring_to_front();
    choose_quit(app);
    until("Quit asks first, as a cleaned file waits", || {
        app.state().files.ask_quit
    });
    until("the question is in front", || app.in_front());
    pause(1000);
    screen::picture("app-asks", files::whole());
    app.again(&["quit", "--force"]);
    ends(app);

    app.daemon = Command::new(&app.exe).spawn().expect("hushmic.exe");
    until("it runs again", || app.feed.connected());
    until("with its window", || app.window().is_some());
    until("and its icon", || app.icon().is_some());
    pause(1000);
    choose_quit(app);
    ends(app);
}

fn ends(app: &mut App) {
    let mut ended = None;
    until("it ends", || {
        ended = app.daemon.try_wait().unwrap();
        ended.is_some()
    });
    check(&format!("{ended:?}"), ended.is_some_and(|e| e.success()));
    check("the icon is gone", app.icon().is_none());
    until("and the window", || app.window().is_none());
}
