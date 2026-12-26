// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The desktop half of `shortcuts.rs` on Windows. No desktop keeps the keys
//! here: HushMic asks Windows for them (`RegisterHotKey`) and hears their
//! presses whichever program is in front, and no program gets them any
//! more. It watches no other key: a hook on the whole keyboard would slow
//! every key down, and programs against cheating in games take one for
//! what they are there for.
//!
//! Windows tells a press and no release. So while a key that is held to
//! talk or to mute is down, and only then, it is looked at every few
//! milliseconds.
//!
//! While a program that runs as administrator is in front, Windows tells
//! only the presses with Ctrl, Alt or Win, and hides the keyboard: no hold
//! can be seen to end, whether it began before or over that program.

use super::layout;
use super::shell::{self, Moment};
use crate::appstate::Keys;
use crate::shortcuts::keys::{self, Combo};
use crate::shortcuts::{Action, Backend, Cmd, PortalEvent};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io;
use std::sync::mpsc::Sender;
use std::sync::OnceLock;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_HOTKEY_ALREADY_REGISTERED, HANDLE, HWND, LPARAM, WPARAM,
};
use windows_sys::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
};
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetThreadDesktop, GetUserObjectInformationW, OpenInputDesktop,
    DESKTOP_READOBJECTS, HDESK, UOI_NAME,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, GetCurrentThreadId, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, KillTimer, SetTimer,
};

/// The timer that looks at the held keys, and how often it does (the
/// shortest Windows has; it makes it 16 ms).
const LOOK: usize = 1;
const LOOK_EVERY: u32 = 10;
/// The timer that asks again for keys another program has, and how often.
const ASK: usize = 2;
const ASK_EVERY: u32 = 10_000;

/// Keys as HushMic writes them: "ctrl+alt+m" is "Ctrl+Alt+M". Err: why they
/// can't be the shortcut for `action`, for the command line.
pub fn spelled(action: Action, keys: &str) -> Result<String, String> {
    keys::spelled(keys, action, &layout::all()).map_err(|e| e.to_string())
}

/// Take the shortcuts' keys: none until the first [`Cmd::Keys`].
pub fn spawn(events: Sender<PortalEvent>, _rebind_on_start: bool) -> UnboundedSender<Cmd> {
    let (tx, cmds) = unbounded_channel();
    std::thread::spawn(move || serve(events, cmds));
    tx
}

/// Hand the main loop's words to the thread that has the keys.
fn serve(events: Sender<PortalEvent>, mut cmds: UnboundedReceiver<Cmd>) {
    let _ = events.send(PortalEvent::Backend(Backend::App));
    let mut table = BTreeMap::new();
    let shell = loop {
        let e = match shell::get() {
            Ok(shell) => break shell,
            Err(e) => e,
        };
        eprintln!("[hushmic] shortcuts: {e}");
        let _ = events.send(PortalEvent::Unavailable);
        loop {
            match cmds.blocking_recv() {
                None => return,
                Some(Cmd::Shutdown(ack)) => {
                    let _ = ack.send(());
                    return;
                }
                Some(Cmd::Keys(t)) => table = t,
                Some(Cmd::Retry) => break,
                Some(Cmd::Bind | Cmd::Configure) => {}
            }
        }
    };
    let _ = events.send(PortalEvent::Available);
    let window = shell.window();
    shell.run(move || KEEPER.set(Some(Keeper::new(window as HWND, events, table))));
    while let Some(cmd) = cmds.blocking_recv() {
        match cmd {
            Cmd::Keys(table) => shell.run(move || with(|k| k.set(table))),
            Cmd::Retry => shell.run(|| with(Keeper::ask)),
            // Windows has no window for it: HushMic's own has.
            Cmd::Bind | Cmd::Configure => {}
            Cmd::Shutdown(ack) => {
                shell.run(move || {
                    KEEPER.set(None);
                    let _ = ack.send(());
                });
                return;
            }
        }
    }
    shell.run(|| KEEPER.set(None));
}

// --- on the thread with the messages ------------------------------------------------

thread_local! {
    static KEEPER: RefCell<Option<Keeper>> = const { RefCell::new(None) };
    /// The program that was in front when a key was last seen to be down:
    /// over that one Windows hides nothing.
    static SEEN_OVER: Cell<u32> = const { Cell::new(0) };
}

fn with(f: impl FnOnce(&mut Keeper)) {
    KEEPER.with_borrow_mut(|k| {
        if let Some(k) = k {
            f(k);
        }
    });
}

/// `WM_HOTKEY`: the shortcut's number, and its keys.
pub(super) fn on_key(w: WPARAM, l: LPARAM) {
    with(|k| k.pressed(w as i32, (l >> 16) as u16));
}

/// `WM_TIMER`.
pub(super) fn on_time(timer: WPARAM) {
    with(|k| match timer {
        LOOK => k.look(see),
        ASK => k.ask(),
        _ => {}
    });
}

pub(super) fn on_moment(m: Moment) {
    if matches!(m, Moment::Sleep | Moment::Lock) {
        with(|k| k.look(|_| Seen::Hidden));
    }
}

/// A shortcut's keys.
struct Key {
    action: Action,
    combo: Combo,
    text: String,
    /// Windows gave them to us.
    ours: bool,
    /// They were down when it did: still pressed from choosing them. The
    /// keyboard's repeat of that is no use of the shortcut.
    chosen: bool,
}

struct Keeper {
    window: HWND,
    events: Sender<PortalEvent>,
    keys: Vec<Key>,
    /// The hold keys that are down. They stay what they were when the
    /// shortcuts change meanwhile.
    held: Vec<(Action, u16)>,
    told: Vec<(Action, Keys)>,
}

impl Keeper {
    fn new(window: HWND, events: Sender<PortalEvent>, table: BTreeMap<String, String>) -> Keeper {
        let mut k = Keeper {
            window,
            events,
            keys: Vec::new(),
            held: Vec::new(),
            told: Vec::new(),
        };
        k.set(table);
        k
    }

    fn say(&self, e: PortalEvent) {
        let _ = self.events.send(e);
    }

    /// These are the keys from now on.
    fn set(&mut self, table: BTreeMap<String, String>) {
        let layouts = layout::all();
        let mut keys = Vec::new();
        for (action, combo) in keys::wanted(&table, &layouts) {
            let text = combo.as_ref().ok().and_then(|c| c.text(&layouts));
            match (combo, text) {
                (Ok(combo), Some(text)) => {
                    // The same as before: ours without a gap.
                    let same = |k: &&mut Key| k.action == action && k.combo == combo;
                    let before = self.keys.iter_mut().find(same);
                    let (ours, chosen) = before
                        .map(|k| (std::mem::take(&mut k.ours), k.chosen))
                        .unwrap_or_default();
                    keys.push(Key {
                        action,
                        combo,
                        text,
                        ours,
                        chosen,
                    });
                }
                (Err(why), _) => eprintln!("[hushmic] shortcut {}: {why}", action.id()),
                (Ok(_), None) => {}
            }
        }
        // All that go before any that come: two may have changed places.
        self.let_go();
        self.keys = keys;
        self.ask();
    }

    fn let_go(&mut self) {
        for k in self.keys.iter_mut().filter(|k| k.ours) {
            // SAFETY: a plain call for this thread's window.
            unsafe { UnregisterHotKey(self.window, number(k.action)) };
            k.ours = false;
        }
    }

    /// Ask Windows for the keys that are not ours yet, and say how it stands.
    fn ask(&mut self) {
        for k in self.keys.iter_mut().filter(|k| !k.ours) {
            let first = !self.told.contains(&(k.action, Keys::Taken(k.text.clone())));
            // SAFETY: a plain call for this thread's window.
            let given = unsafe {
                RegisterHotKey(
                    self.window,
                    number(k.action),
                    modifiers(&k.combo) | MOD_NOREPEAT,
                    k.combo.key.into(),
                )
            };
            let e = io::Error::last_os_error();
            k.ours = given != 0;
            k.chosen = k.ours && are_down(&k.combo, see);
            if !k.ours && first {
                let (id, text) = (k.action.id(), &k.text);
                match e.raw_os_error().map(|c| c as u32) {
                    Some(ERROR_HOTKEY_ALREADY_REGISTERED) => {
                        eprintln!("[hushmic] shortcut {id}: another program has {text}")
                    }
                    _ => eprintln!("[hushmic] shortcut {id}: RegisterHotKey({text}): {e}"),
                }
            }
        }
        self.timer(ASK, ASK_EVERY, self.keys.iter().any(|k| !k.ours));
        self.keep_looking();
        let now: Vec<(Action, Keys)> = Action::ALL
            .into_iter()
            .map(|a| {
                let keys = match self.keys.iter().find(|k| k.action == a) {
                    None => Keys::NotSet,
                    Some(k) if k.ours => Keys::Text(k.text.clone()),
                    Some(k) => Keys::Taken(k.text.clone()),
                };
                (a, keys)
            })
            .collect();
        if now != self.told {
            self.told = now.clone();
            self.say(PortalEvent::Keys(now));
        }
    }

    fn timer(&self, id: usize, every: u32, on: bool) {
        // SAFETY: plain calls for this thread's window; the time comes as a
        // message.
        unsafe {
            if on {
                SetTimer(self.window, id, every, None);
            } else {
                KillTimer(self.window, id);
            }
        }
    }

    fn pressed(&mut self, id: i32, key: u16) {
        let pressed = |k: &&Key| k.ours && number(k.action) == id && k.combo.key == key;
        // Not found: they were changed while the word was on its way.
        let Some(Key { action, chosen, .. }) = self.keys.iter().find(pressed) else {
            return;
        };
        if *chosen {
            return;
        }
        let action = *action;
        // Its release was too short to be seen, so the hold goes on.
        if self.held.iter().any(|(a, _)| *a == action) {
            return;
        }
        let (said, follow) = press(action, || see(key));
        for e in said {
            self.say(e);
        }
        if follow {
            self.held.push((action, key));
            self.keep_looking();
        }
    }

    /// Look at the keyboard only while a key that matters is down.
    fn keep_looking(&self) {
        let any = !self.held.is_empty() || self.keys.iter().any(|k| k.chosen);
        self.timer(LOOK, LOOK_EVERY, any);
    }

    /// See how the keys are that were down.
    fn look(&mut self, see: impl Fn(u16) -> Seen) {
        for k in self.keys.iter_mut().filter(|k| k.chosen) {
            k.chosen = are_down(&k.combo, &see);
        }
        let mut held = std::mem::take(&mut self.held);
        held.retain(|(action, key)| {
            let end = match see(*key) {
                Seen::Down => return true,
                Seen::Up => PortalEvent::Deactivated(*action),
                Seen::Hidden => PortalEvent::Unseen(*action),
            };
            self.say(end);
            false
        });
        self.held = held;
        self.keep_looking();
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.let_go();
        self.timer(LOOK, LOOK_EVERY, false);
        self.timer(ASK, ASK_EVERY, false);
    }
}

/// What a press says, and whether its key is to be followed.
fn press(action: Action, see: impl FnOnce() -> Seen) -> (Vec<PortalEvent>, bool) {
    use PortalEvent::{Activated, Deactivated, Unseen};
    match action {
        // Toggles have no use for the release.
        Action::ToggleMute | Action::ToggleBypass => {
            (vec![Activated(action), Deactivated(action)], false)
        }
        Action::PushToTalk | Action::PushToMute => match (see(), action) {
            (Seen::Down, _) => (vec![Activated(action)], true),
            (Seen::Up, _) => (vec![Activated(action), Deactivated(action)], false),
            // Not for a moment live: nobody could say when to stop.
            (Seen::Hidden, Action::PushToTalk) => (vec![Unseen(action)], false),
            (Seen::Hidden, _) => (vec![Activated(action), Unseen(action)], false),
        },
    }
}

/// The number Windows knows a shortcut of ours by.
fn number(a: Action) -> i32 {
    a as i32 + 1
}

fn modifiers(c: &Combo) -> HOT_KEY_MODIFIERS {
    [
        (c.ctrl, MOD_CONTROL),
        (c.alt, MOD_ALT),
        (c.shift, MOD_SHIFT),
        (c.win, MOD_WIN),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .fold(0, |all, (_, m)| all | m)
}

// --- the keyboard's state -----------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seen {
    Down,
    Up,
    /// Windows does not say.
    Hidden,
}

/// How a key is now. Windows answers "up" also where it hides the keyboard,
/// so that answer counts only while nothing hides it.
fn see(key: u16) -> Seen {
    // SAFETY: a plain call. The sign says that the key is down now.
    let down = || unsafe { GetAsyncKeyState(key.into()) } < 0;
    let front = in_front();
    if down() {
        if in_front() == front {
            SEEN_OVER.set(front);
        }
        return Seen::Down;
    }
    if hidden() {
        return Seen::Hidden;
    }
    let down = down();
    if hidden() {
        return Seen::Hidden;
    }
    if down {
        Seen::Down
    } else {
        Seen::Up
    }
}

/// Whether all of these keys are down. (The key alone does not tell: what
/// Ctrl made of Scroll Lock stays down if Ctrl is let go first.)
fn are_down(c: &Combo, see: impl Fn(u16) -> Seen) -> bool {
    let is = |key: u16| see(key) == Seen::Down;
    is(c.key)
        && (!c.ctrl || is(VK_CONTROL))
        && (!c.alt || is(VK_MENU))
        && (!c.shift || is(VK_SHIFT))
        && (!c.win || is(VK_LWIN) || is(VK_RWIN))
}

/// Whether Windows may hide the keyboard: another desktop has the screen (the
/// lock screen, Windows asking whether a program may change the computer), or
/// the program in front has more rights than HushMic.
fn hidden() -> bool {
    !at_our_desktop() || hidden_by_the_one_in_front()
}

fn at_our_desktop() -> bool {
    // SAFETY: the handle is checked, only asked for its name, and closed.
    // The thread's own is not ours to close.
    unsafe {
        let shown = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if shown.is_null() {
            return false;
        }
        let same = desktop_name(shown) == desktop_name(GetThreadDesktop(GetCurrentThreadId()));
        CloseDesktop(shown);
        same
    }
}

/// # Safety
/// `desktop` is a live handle.
unsafe fn desktop_name(desktop: HDESK) -> Vec<u16> {
    let mut name = [0u16; 256];
    let mut len = 0u32;
    // SAFETY: as the caller says; a buffer with its size in bytes.
    unsafe {
        GetUserObjectInformationW(
            desktop,
            UOI_NAME,
            name.as_mut_ptr().cast(),
            size_of_val(&name) as u32,
            &mut len,
        );
    }
    name.into_iter().take_while(|u| *u != 0).collect()
}

fn hidden_by_the_one_in_front() -> bool {
    static OURS: OnceLock<Option<u32>> = OnceLock::new();
    let front = in_front();
    // SAFETY: a plain call.
    let ours = OURS.get_or_init(|| rights(unsafe { GetCurrentProcessId() }));
    hides(front, rights(front), *ours, SEEN_OVER.get())
}

/// The program whose window is in front; 0: there is none.
fn in_front() -> u32 {
    let mut pid = 0;
    // SAFETY: plain calls, one number to write. There may be no window, or
    // it goes between the two.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
    pid
}

/// Whether the program in `front` may hide the keyboard from us: in doubt it
/// does. Its rights are `theirs`; None: it lets nobody ask, as some games do,
/// and whatever another administrator has started. Presses with Ctrl, Alt or
/// Win are told over a stronger one too, but no key is ever seen to be down
/// there.
fn hides(front: u32, theirs: Option<u32>, ours: Option<u32>, seen_over: u32) -> bool {
    match theirs {
        // For some milliseconds there is none, whenever another window comes
        // to the front. If that is a stronger one's, the keyboard is hidden
        // by then.
        _ if front == 0 => true,
        Some(_) => theirs > ours,
        None => front != seen_over,
    }
}

/// How much a process may do (its "integrity level"), the higher the more.
fn rights(pid: u32) -> Option<u32> {
    let process = Handle::of(
        // SAFETY: a plain call; the handle is checked and then owned.
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) },
    )?;
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: a live handle and one to write.
    unsafe { OpenProcessToken(process.0, TOKEN_QUERY, &mut token) };
    let token = Handle::of(token)?;
    // Aligned for the struct at its start; the id it points to is behind it.
    let mut label = [0usize; 16];
    let mut len = 0u32;
    // SAFETY: a live token and a buffer with its size. What it wrote is a
    // struct with a pointer to an id inside the same buffer, whose last
    // part is the level.
    unsafe {
        let known = GetTokenInformation(
            token.0,
            TokenIntegrityLevel,
            label.as_mut_ptr().cast(),
            size_of_val(&label) as u32,
            &mut len,
        );
        if known == 0 {
            return None;
        }
        let id = (*label.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let parts = *GetSidSubAuthorityCount(id);
        Some(*GetSidSubAuthority(id, u32::from(parts).checked_sub(1)?))
    }
}

/// A handle that is closed at its end.
struct Handle(HANDLE);

impl Handle {
    fn of(h: HANDLE) -> Option<Handle> {
        (!h.is_null()).then_some(Handle(h))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: ours, closed once.
        unsafe { CloseHandle(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, Receiver};
    use std::sync::Mutex;
    use std::time::Duration;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_HOTKEY, WM_TIMER};
    use PortalEvent::{Activated, Deactivated, Unseen};

    #[test]
    fn a_press_says_what_can_be_seen_of_its_key() {
        for a in [Action::ToggleMute, Action::ToggleBypass] {
            let toggle = press(a, || unreachable!("nobody asks how long"));
            assert_eq!(toggle, (vec![Activated(a), Deactivated(a)], false));
        }
        let (talk, mute) = (Action::PushToTalk, Action::PushToMute);
        for a in [talk, mute] {
            assert_eq!(press(a, || Seen::Down), (vec![Activated(a)], true));
            assert_eq!(
                press(a, || Seen::Up),
                (vec![Activated(a), Deactivated(a)], false)
            );
        }
        assert_eq!(press(talk, || Seen::Hidden), (vec![Unseen(talk)], false));
        assert_eq!(
            press(mute, || Seen::Hidden),
            (vec![Activated(mute), Unseen(mute)], false)
        );
    }

    #[test]
    fn a_press_is_over_when_one_of_its_keys_is_up() {
        let down = |combo: Combo, keys: &[u16]| {
            are_down(&combo, |key| match keys.contains(&key) {
                true => Seen::Down,
                false => Seen::Up,
            })
        };
        let combo = Combo {
            ctrl: true,
            key: VK_CANCEL,
            ..Combo::default()
        };
        assert!(down(combo, &[VK_CONTROL, VK_CANCEL]));
        assert!(!down(combo, &[VK_CONTROL]));
        assert!(!down(combo, &[VK_CANCEL]), "Ctrl let go first");
        let all = Combo {
            ctrl: true,
            alt: true,
            shift: true,
            win: true,
            key: VK_F13,
        };
        for win in [VK_LWIN, VK_RWIN] {
            let keys = [win, VK_SHIFT, VK_MENU, VK_CONTROL, VK_F13];
            assert!(down(all, &keys));
            for i in 0..keys.len() {
                let mut keys = keys.to_vec();
                keys.remove(i);
                assert!(!down(all, &keys), "{keys:?}");
            }
        }
    }

    #[test]
    fn whoever_may_hide_the_keyboard_is_taken_to_do_so() {
        const IN_FRONT: u32 = 8;
        const BEFORE: u32 = 4;
        let (user, administrator) = (Some(0x2000), Some(0x3000));
        for seen_over in [0, BEFORE, IN_FRONT] {
            assert!(hides(IN_FRONT, administrator, user, seen_over));
            assert!(!hides(IN_FRONT, user, user, seen_over));
            assert!(!hides(IN_FRONT, user, administrator, seen_over));
        }
        // It lets nobody ask: known by a key that was seen over it.
        assert!(hides(IN_FRONT, None, user, 0));
        assert!(hides(IN_FRONT, None, user, BEFORE));
        assert!(!hides(IN_FRONT, None, user, IN_FRONT));
        // One window goes, the next one is not there yet.
        for seen_over in [0, BEFORE] {
            assert!(hides(0, None, user, seen_over));
        }
    }

    #[test]
    fn our_own_rights_are_known_and_equal_ours() {
        // SAFETY: a plain call.
        let me = rights(unsafe { GetCurrentProcessId() });
        assert!(me.is_some_and(|r| r >= 0x1000), "{me:?}");
        assert_eq!(rights(0), None, "no such process");
    }

    /// One at a time: there is one keyboard, and one keeper.
    static ALONE: Mutex<()> = Mutex::new(());

    struct Running {
        cmds: UnboundedSender<Cmd>,
        events: Receiver<PortalEvent>,
    }

    impl Running {
        fn start() -> Running {
            let (tx, events) = channel();
            let r = Running {
                cmds: spawn(tx, false),
                events,
            };
            assert_eq!(r.next(), PortalEvent::Backend(Backend::App));
            assert_eq!(r.next(), PortalEvent::Available);
            r.is([Keys::NotSet, Keys::NotSet, Keys::NotSet, Keys::NotSet]);
            r
        }
        fn next(&self) -> PortalEvent {
            self.events.recv_timeout(Duration::from_secs(20)).unwrap()
        }
        fn is(&self, keys: [Keys; 4]) {
            let all = Action::ALL.into_iter().zip(keys).collect();
            assert_eq!(self.next(), PortalEvent::Keys(all));
        }
        fn set(&self, table: &[(Action, &str)]) {
            let table = table
                .iter()
                .map(|(a, k)| (a.id().to_string(), k.to_string()))
                .collect();
            self.cmds.send(Cmd::Keys(table)).unwrap();
        }
        fn quit(self) {
            crate::shortcuts::shutdown(&self.cmds, Duration::from_secs(20));
            assert_eq!(self.events.try_recv().ok(), None, "nothing more to say");
        }
    }

    fn send(message: u32, w: WPARAM, l: LPARAM) {
        let window = shell::get().unwrap().window() as HWND;
        // SAFETY: our own window; no pointers.
        unsafe { SendMessageW(window, message, w, l) };
    }

    /// Run `f` where the keeper is, and wait for it.
    fn at_the_keeper(f: impl FnOnce(&mut Keeper) + Send + 'static) {
        let (done, ran) = channel();
        shell::get().unwrap().run(move || {
            with(f);
            done.send(()).unwrap();
        });
        ran.recv_timeout(Duration::from_secs(20)).unwrap();
    }

    fn text(s: &str) -> Keys {
        Keys::Text(s.into())
    }

    /// Another program that has Ctrl+Alt+Shift+F23.
    fn other_program(on: bool) {
        // SAFETY: plain calls; without a window it is the thread's.
        let ok = unsafe {
            if on {
                let held = MOD_CONTROL | MOD_ALT | MOD_SHIFT;
                RegisterHotKey(std::ptr::null_mut(), 77, held, VK_F23.into())
            } else {
                UnregisterHotKey(std::ptr::null_mut(), 77)
            }
        };
        assert_ne!(ok, 0, "{}", io::Error::last_os_error());
    }

    #[test]
    #[ignore = "needs the desktop session"]
    fn keys_another_program_has_are_asked_for_until_it_lets_go() {
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        other_program(true);
        let r = Running::start();
        const KEYS: &str = "Ctrl+Alt+Shift+F23";
        r.set(&[
            (Action::ToggleMute, KEYS),
            (Action::PushToTalk, "shift+ctrl+f22"),
        ]);
        let taken = Keys::Taken(KEYS.into());
        let talk = text("Ctrl+Shift+F22");
        r.is([taken, Keys::NotSet, talk.clone(), Keys::NotSet]);
        send(WM_TIMER, ASK, 0);
        other_program(false);
        send(WM_TIMER, ASK, 0);
        r.is([text(KEYS), Keys::NotSet, talk, Keys::NotSet]);
        r.quit();
        // and we let go of them
        other_program(true);
        other_program(false);
    }

    #[test]
    #[ignore = "needs the desktop session"]
    fn two_shortcuts_can_change_places() {
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        let r = Running::start();
        let (a, b) = ("Ctrl+Alt+Shift+F21", "Ctrl+Alt+Shift+F20");
        r.set(&[(Action::ToggleMute, a), (Action::ToggleBypass, b)]);
        r.is([text(a), text(b), Keys::NotSet, Keys::NotSet]);
        r.set(&[(Action::ToggleMute, b), (Action::ToggleBypass, a)]);
        r.is([text(b), text(a), Keys::NotSet, Keys::NotSet]);
        // one that can't be keys is none, and the others stay
        r.set(&[(Action::ToggleMute, b), (Action::ToggleBypass, "A")]);
        r.is([text(b), Keys::NotSet, Keys::NotSet, Keys::NotSet]);
        r.quit();
    }

    #[test]
    #[ignore = "needs the desktop session"]
    fn the_press_that_chose_a_key_does_not_use_it() {
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        let r = Running::start();
        let mute = Action::ToggleMute;
        let press = || send(WM_HOTKEY, number(mute) as usize, (VK_F18 as isize) << 16);
        r.set(&[(mute, "F18")]);
        r.is([text("F18"), Keys::NotSet, Keys::NotSet, Keys::NotSet]);
        // as if it had been down when it became ours
        at_the_keeper(|k| k.keys[0].chosen = true);
        press();
        at_the_keeper(|k| k.look(|_| Seen::Down));
        press();
        // the other keys change meanwhile
        r.set(&[(mute, "F18"), (Action::ToggleBypass, "F17")]);
        r.is([text("F18"), text("F17"), Keys::NotSet, Keys::NotSet]);
        press();
        at_the_keeper(|k| k.look(|_| Seen::Up));
        press();
        assert_eq!(r.next(), Activated(mute), "the first of all");
        assert_eq!(r.next(), Deactivated(mute));
        r.quit();
    }

    #[test]
    #[ignore = "needs the desktop session"]
    fn a_key_that_is_changed_while_held_is_still_followed_to_its_end() {
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        let r = Running::start();
        let press = |a: Action, key: u16| {
            send(WM_HOTKEY, number(a) as usize, (key as isize) << 16);
        };
        r.set(&[(Action::PushToMute, "F19"), (Action::ToggleMute, "F18")]);
        r.is([text("F18"), Keys::NotSet, Keys::NotSet, text("F19")]);
        press(Action::ToggleMute, VK_F18);
        assert_eq!(r.next(), Activated(Action::ToggleMute));
        assert_eq!(r.next(), Deactivated(Action::ToggleMute));
        // a word that was on its way when the keys were changed
        press(Action::ToggleMute, VK_F17);
        // as if the key were down
        let hold = Action::PushToMute;
        at_the_keeper(move |k| k.held.push((hold, VK_F19)));
        press(hold, VK_F19);
        r.set(&[(Action::PushToMute, "F16")]);
        r.is([Keys::NotSet, Keys::NotSet, Keys::NotSet, text("F16")]);
        at_the_keeper(|k| {
            k.look(|key| {
                assert_eq!(key, VK_F19);
                Seen::Down
            });
            k.look(|_| Seen::Up);
        });
        assert_eq!(r.next(), Deactivated(hold));
        // held while the screen is locked
        at_the_keeper(move |k| k.held.push((hold, VK_F16)));
        shell::get().unwrap().run(|| on_moment(Moment::Lock));
        assert_eq!(r.next(), Unseen(hold));
        shell::get().unwrap().run(|| on_moment(Moment::Unlock));
        r.quit();
    }
}
