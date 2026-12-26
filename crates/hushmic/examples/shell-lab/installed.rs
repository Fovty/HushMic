// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What Windows makes of an installed HushMic, and of one that was removed.

use super::window::{self, Window};
use super::{check, files, pause, screen, the_program, until};
use hushmic::files::kinds;
use hushmic::win::reg::{self, Value};
use hushmic::win::{identity, start_menu};
use std::path::Path;
use std::process::Command;
use windows::core::{HSTRING, PWSTR};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    AssocQueryStringW, SHAssocEnumHandlers, ASSOCF_NONE, ASSOCSTR_EXECUTABLE, ASSOC_FILTER_NONE,
    ASSOC_FILTER_RECOMMENDED,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

/// The programs "Open with" offers for files of this kind: those in File
/// Explorer's menu, or `all` one can look for.
fn offered(kind: &str, all: bool) -> Vec<String> {
    let which = match all {
        true => ASSOC_FILTER_NONE,
        false => ASSOC_FILTER_RECOMMENDED,
    };
    let list = || {
        let mut names = Vec::new();
        // SAFETY: plain calls; the name is left to us and freed.
        unsafe {
            let all = SHAssocEnumHandlers(&HSTRING::from(kind), which)?;
            loop {
                let mut one = [None];
                let mut got = 0;
                all.Next(&mut one, Some(&mut got))?;
                let [Some(handler)] = one else { break };
                let name: PWSTR = handler.GetUIName()?;
                names.push(name.to_string().unwrap_or_default());
                CoTaskMemFree(Some(name.0.cast()));
            }
        }
        Ok::<_, windows::core::Error>(names)
    };
    list().unwrap_or_else(|e| vec![format!("{e}")])
}

/// The program a double click on such a file starts.
fn default_for(kind: &str) -> String {
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    let kind = HSTRING::from(kind);
    // SAFETY: a buffer with its size.
    let r = unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_EXECUTABLE,
            &kind,
            None,
            Some(PWSTR(path.as_mut_ptr())),
            &mut len,
        )
    };
    match r.ok() {
        Ok(()) => String::from_utf16_lossy(&path[..(len as usize).saturating_sub(1)]),
        Err(e) => format!("none ({e})"),
    }
}

fn path() -> Option<Value> {
    reg::get("Environment", "Path").unwrap()
}

/// What Explorer starts from now on has the new PATH: the Run dialog's
/// programs too.
fn in_a_terminal() {
    let out = std::env::temp_dir().join("shell-lab where.txt");
    let _ = std::fs::remove_file(&out);
    screen::tap(&[VK_LWIN, b'R' as u16]);
    pause(1500);
    screen::type_text(&format!("cmd /c where hushmic > \"{}\"", out.display()));
    pause(300);
    screen::tap(&[VK_RETURN]);
    let mut found = String::new();
    until("a terminal finds it", || {
        found = String::from_utf8_lossy(&std::fs::read(&out).unwrap_or_default()).into();
        found.contains(r"\hushmic.exe")
    });
    println!("      {:?}", found.trim());
    let _ = std::fs::remove_file(&out);
}

pub fn all() {
    let exe = the_program();
    let shell_integration = |word: &str| {
        let run = Command::new(&exe)
            .args(["shell-integration", word])
            .output();
        let run = run.expect("hushmic.exe");
        let said = [run.stdout, run.stderr].concat();
        check(
            &format!("{word}: {}{}", run.status, String::from_utf8_lossy(&said)),
            run.status.success(),
        );
    };
    let kinds = kinds::AUDIO.iter().chain(kinds::VIDEO);
    let kinds: Vec<String> = kinds.map(|k| format!(".{k}")).collect();
    let defaults = || -> Vec<String> { kinds.iter().map(|k| default_for(k)).collect() };
    let path_before = path();
    let defaults_before = defaults();
    println!("      .wav opens with {}", defaults_before[0]);

    shell_integration("install");
    shell_integration("install");
    let entry = start_menu::folder().unwrap().join("HushMic.lnk");
    let says = start_menu::Entry::read(&entry);
    println!("      {says:?}");
    check(
        "the Start menu has it",
        says.is_ok_and(|e| Path::new(&e.program) == exe && e.app == identity::names().app),
    );
    let not_once = kinds.iter().filter(|kind| {
        let named = offered(kind, false).into_iter().filter(|n| n == "HushMic");
        named.count() != 1
    });
    let not_once: Vec<&String> = not_once.collect();
    let what = format!("\"Open with\" has it once for {} kinds", kinds.len());
    if !check(&what, not_once.is_empty()) {
        println!("      not for {not_once:?}");
    }
    check(
        "and it is the default for none",
        defaults() == defaults_before,
    );
    let folder = exe.parent().unwrap().to_str().unwrap();
    let text = path().and_then(|v| v.as_text()).unwrap_or_default();
    check("PATH has it", text.split(';').any(|f| f == folder));
    in_a_terminal();

    window::clear();
    let ours = Window::show("HushMic (shell-lab)", 60);
    ours.bring_to_front();
    let recordings = files::Folder::new();
    let shown = hushmic::files::reveal::show_in_folder(&recordings.has("one.wav"));
    check("a recording in File Explorer", shown.is_ok());
    pause(2500);
    screen::tap(&[VK_LSHIFT, VK_F10]);
    pause(1200);
    screen::tap(&[b'H' as u16]);
    pause(1500);
    screen::picture("installed-open-with", files::whole());
    screen::tap(&[VK_ESCAPE]);
    pause(200);
    screen::tap(&[VK_ESCAPE]);
    screen::tap(&[VK_LMENU, VK_F4]);
    pause(500);
    screen::tap(&[VK_LWIN]);
    pause(1500);
    screen::type_text("hushmic");
    pause(4000);
    screen::picture("installed-start-menu", files::whole());
    screen::tap(&[VK_RETURN]);
    let shown = || screen::titled("HushMic").is_some_and(|w| w == files::in_front());
    until("Enter in the Start menu opens HushMic", shown);
    pause(3000);
    screen::picture("installed-started", files::whole());
    let quit = Command::new(&exe).args(["quit", "--force"]).status();
    check("it quits", quit.is_ok_and(|s| s.success()));

    shell_integration("remove");
    shell_integration("remove");
    check("PATH is what it was", path() == path_before);
    check("the entry is gone", !entry.exists());
    check(
        "and the defaults what they were",
        defaults() == defaults_before,
    );
    check(
        "\"Open with\" has it no more",
        !kinds
            .iter()
            .any(|k| offered(k, true).contains(&"HushMic".to_string())),
    );
}
