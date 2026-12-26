// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! File dialogs, folders, addresses, and other programs' windows.

use super::window::{self, Window};
use super::{check, pause, screen, until};
use hushmic::files::chooser::{choose, Pick};
use hushmic::win::front;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

type Picked = Result<Option<Vec<PathBuf>>, String>;

/// A folder with recordings in it, gone with this.
pub struct Folder(PathBuf);

impl Folder {
    /// Not a temporary one: file dialogs don't come back to those.
    pub fn new() -> Folder {
        let home = std::env::var_os("USERPROFILE").expect("a user");
        let at = Path::new(&home).join(r"Music\Söhne & Müller, shell-lab");
        std::fs::create_dir_all(at.join("a folder")).unwrap();
        for name in ["one.wav", "two & three.mp3", "четыре.mkv", "notes.txt"] {
            std::fs::write(at.join(name), a_second()).unwrap();
        }
        Folder(at)
    }

    pub fn has(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

/// A recording: a second of a tone, 48 kHz.
fn a_second() -> Vec<u8> {
    const RATE: u32 = 48_000;
    let bytes = 2 * RATE;
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + bytes).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend(RATE.to_le_bytes());
    wav.extend((2 * RATE).to_le_bytes());
    wav.extend(b"\x02\0\x10\0data");
    wav.extend(bytes.to_le_bytes());
    for i in 0..RATE {
        let turn = i as f32 / RATE as f32 * 440.0 * std::f32::consts::TAU;
        wav.extend(((turn.sin() * 8000.0) as i16).to_le_bytes());
    }
    wav
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn in_front() -> HWND {
    // SAFETY: a plain call.
    unsafe { GetForegroundWindow() }
}

fn enter(text: &str) {
    screen::type_text(text);
    pause(200);
    screen::tap(&[VK_RETURN]);
    pause(700);
}

/// Open a dialog over `owner` and wait until it is there.
fn dialog(pick: Pick, title: &'static str, owner: &Window) -> Receiver<Picked> {
    let (tx, rx) = channel();
    let parent = format!("hwnd:{:x}", owner.0);
    std::thread::spawn(move || tx.send(choose(pick, title, &parent, Duration::from_secs(60))));
    until(&format!("the dialog \"{title}\" is there"), || {
        screen::titled(title).is_some()
    });
    pause(900);
    let there = screen::titled(title).unwrap_or(std::ptr::null_mut());
    let (over, asleep) = (owner.0 as HWND, owner.0 as HWND);
    // SAFETY: plain calls.
    let (over, asleep) = unsafe {
        (
            GetWindow(there, GW_OWNER) == over,
            IsWindowEnabled(asleep) == 0,
        )
    };
    check("over HushMic's window, which waits", over && asleep);
    check("in front", in_front() == there);
    rx
}

fn answer(what: &str, rx: &Receiver<Picked>, is: impl Fn(&Picked) -> bool) {
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(picked) => {
            if !check(what, is(&picked)) {
                println!("      {picked:?}");
            }
        }
        Err(_) => {
            check(what, false);
            screen::tap(&[VK_ESCAPE]);
            pause(300);
            screen::tap(&[VK_ESCAPE]);
        }
    }
}

pub fn dialogs() {
    let folder = Folder::new();
    window::clear();
    let owner = Window::show("HushMic (shell-lab)", 60);
    owner.bring_to_front();
    let at = folder.0.to_str().unwrap();

    let rx = dialog(Pick::Recordings, "Choose recordings", &owner);
    enter(at);
    screen::picture("dialog-recordings", whole());
    enter("\"one.wav\" \"two & three.mp3\" \"четыре.mkv\"");
    let three = ["one.wav", "two & three.mp3", "четыре.mkv"].map(|n| folder.has(n));
    let sorted = |picked: &Picked| {
        let mut picked = picked.clone().ok()??;
        picked.sort();
        Some(picked)
    };
    answer("three files at once", &rx, |p| {
        sorted(p).as_deref() == Some(&three[..])
    });
    until("HushMic's window is back in front", || owner.is_in_front());

    let rx = dialog(Pick::Recordings, "Choose more", &owner);
    enter("one.wav");
    answer("it opens where it was", &rx, |p| {
        *p == Ok(Some(vec![folder.has("one.wav")]))
    });

    let rx = dialog(Pick::Recording, "Choose it again", &owner);
    enter("there is none.wav");
    check(
        "a wrong name is answered by Windows",
        rx.try_recv().is_err(),
    );
    screen::picture("dialog-wrong-name", whole());
    screen::tap(&[VK_ESCAPE]);
    pause(400);
    screen::tap(&[VK_ESCAPE]);
    answer("cancelled is nothing", &rx, |p| *p == Ok(None));
    until("in front again", || owner.is_in_front());

    let rx = dialog(Pick::Folder, "Where cleaned files go", &owner);
    screen::picture("dialog-folder", whole());
    screen::type_text(folder.has("a folder").to_str().unwrap());
    pause(300);
    // Enter would go into the folder and stay there.
    let there = screen::titled("Where cleaned files go").unwrap_or(std::ptr::null_mut());
    // SAFETY: a plain call: the button that ends a dialog.
    let select = unsafe { GetDlgItem(there, IDOK) };
    screen::click(screen::middle(screen::rect_of(select)), false);
    answer("a folder", &rx, |p| {
        *p == Ok(Some(vec![folder.has("a folder")]))
    });

    let start = std::time::Instant::now();
    let none = choose(Pick::Recording, "Without a window", "", Duration::ZERO);
    check(
        "nobody waits longer than asked",
        none == Err("no answer".into()) && start.elapsed() < Duration::from_secs(1),
    );
    until("a dialog without an owner", || {
        screen::titled("Without a window").is_some()
    });
    pause(500);
    screen::tap(&[VK_ESCAPE]);
    until("goes", || screen::titled("Without a window").is_none());
}

pub fn whole() -> windows_sys::Win32::Foundation::RECT {
    let (right, bottom) = screen::size();
    windows_sys::Win32::Foundation::RECT {
        left: 0,
        top: 0,
        right,
        bottom,
    }
}

/// The windows File Explorer has open.
fn explorers() -> Vec<screen::Shown> {
    let all = screen::all();
    all.into_iter()
        .filter(|w| w.class == "CabinetWClass")
        .collect()
}

fn close(window: HWND) {
    // SAFETY: no pointers; a window that has gone refuses it.
    unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
}

pub fn reveal() {
    window::clear();
    // This lab is what the user is just using.
    let ours = Window::show("HushMic (shell-lab)", 60);
    ours.bring_to_front();
    let folder = Folder::new();
    let before: Vec<HWND> = explorers().iter().map(|w| w.window).collect();
    let new = || -> Vec<screen::Shown> {
        let mut all = explorers();
        all.retain(|w| !before.contains(&w.window));
        all
    };
    let show = |path: &Path| hushmic::files::reveal::show_in_folder(path);
    let said = show(&folder.has("two & three.mp3"));
    check(&format!("a file in its folder: {said:?}"), said.is_ok());
    until("Explorer has a window for it", || new().len() == 1);
    until("in front", || new().iter().any(|w| w.window == in_front()));
    pause(1500);
    screen::picture("reveal", whole());
    let said = show(&folder.has("one.wav"));
    pause(1500);
    check(
        &format!("another one there, in the same window: {said:?}"),
        said.is_ok() && new().len() == 1,
    );
    new().iter().for_each(|w| close(w.window));
    until("closed", || new().is_empty());

    // longer than Explorer's calls take
    let mut deep = PathBuf::from(format!(r"\\?\{}", folder.0.display()));
    for i in 0..12 {
        deep.push(format!("a folder with a long name, number {i}"));
    }
    std::fs::create_dir_all(&deep).unwrap();
    let deep = deep.join("deep.wav");
    std::fs::write(&deep, "").unwrap();
    let said = show(&deep);
    println!("      {} characters: {said:?}", deep.as_os_str().len());
    pause(2000);
    println!("      {} new windows", new().len());
    screen::picture("reveal-deep", whole());
    new().iter().for_each(|w| close(w.window));
    until("closed", || new().is_empty());
}

pub fn settings() {
    let window = || screen::titled("Settings");
    if let Some(w) = window() {
        close(w);
        pause(1000);
    }
    hushmic::links::open("ms-settings:startupapps");
    until("Windows' settings open", || window().is_some());
    pause(2500);
    screen::picture("settings-startup", whole());
    if let Some(w) = window() {
        close(w);
    }
    until("and close", || window().is_none());
}

/// An address opens in the user's browser: it asks this program for the page
/// and nobody else.
pub fn link() {
    const PAGE: &[u8] = b"HTTP/1.0 200 OK\r\nContent-Type: text/html\r\n\r\n\
        <title>a page (shell-lab)</title>It is here.";
    let server = TcpListener::bind("127.0.0.1:0").expect("a port");
    let at = server.local_addr().expect("its number");
    let (tx, asked) = channel();
    std::thread::spawn(move || {
        for mut browser in server.incoming().flatten() {
            // Browsers also open connections they may need later.
            let _ = browser.set_read_timeout(Some(Duration::from_secs(1)));
            let mut wants = String::new();
            let _ = BufReader::new(&browser).read_line(&mut wants);
            let _ = browser.write_all(PAGE);
            let _ = tx.send(wants);
        }
    });
    window::clear();
    let ours = Window::show("HushMic (shell-lab)", 60);
    ours.bring_to_front();
    hushmic::links::open(&format!("http://{at}/docs?a=1&b=two%20words#part"));
    until("the browser asks for the page, all of its address", || {
        asked
            .try_iter()
            .any(|wants| wants.starts_with("GET /docs?a=1&b=two%20words HTTP"))
    });
    let page = || {
        let mut all = screen::all().into_iter();
        all.find(|w| w.title.starts_with("a page (shell-lab)"))
    };
    until("it shows it", || page().is_some());
    until("in front", || {
        page().is_some_and(|w| w.window == in_front())
    });
    pause(1000);
    screen::picture("link", whole());
    if let Some(w) = page() {
        close(w.window);
    }
    until("and closes", || page().is_none());
}

pub const PLAIN: &str = "HushMic's window (shell-lab)";
const HANGS: &str = "a window that hangs (shell-lab)";

/// HushMic's window is another process than the one that brings it to the
/// front.
pub fn raise() {
    let me = std::env::current_exe().unwrap();
    let start = |part| Command::new(&me).arg(part).spawn().unwrap();
    let mut plain = start("window");
    until("another program's window", || {
        screen::titled(PLAIN).is_some()
    });
    let its = screen::titled(PLAIN).unwrap_or(std::ptr::null_mut());
    let ours = Window::show("the lab", 660);
    ours.bring_to_front();
    check("raised", front::raise(plain.id()));
    until("it is in front", || in_front() == its);
    window::clear();
    // SAFETY: a plain call.
    check("minimized", unsafe { IsIconic(its) } != 0);
    let ours = Window::show("the lab, again", 660);
    ours.bring_to_front();
    check("raised out of the taskbar", front::raise(plain.id()));
    until("it is in front", || in_front() == its);
    // SAFETY: a plain call.
    check("restored", unsafe { IsIconic(its) } == 0);
    let _ = plain.kill();
    let _ = plain.wait();
    check("one that has gone is not raised", !front::raise(plain.id()));

    let mut hangs = start("window-hangs");
    until("a window that hangs", || screen::titled(HANGS).is_some());
    pause(7000);
    check("is not raised", !front::raise(hangs.id()));
    let _ = hangs.kill();
    let _ = hangs.wait();
}

/// The other halves of [`raise`].
pub fn plain() {
    Window::show(PLAIN, 60);
    std::thread::sleep(Duration::from_secs(60));
}

pub fn hangs() {
    let w = Window::show(HANGS, 60);
    w.hang();
    std::thread::sleep(Duration::from_secs(60));
}
