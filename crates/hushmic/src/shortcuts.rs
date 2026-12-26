// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Global shortcuts: the actions, and what a press and a release of their
//! keys do (pure, tested), the same on every system. Who has the keys is
//! not: on Linux the desktop (`shortcuts/portal.rs`,
//! `shortcuts/kglobalaccel.rs`), on Windows HushMic itself
//! (`shortcuts/keys.rs`, `win/shortcuts.rs`).

use std::time::Duration;

use crate::appstate::Keys;
use crate::controller::RunMode;

pub mod keys;
#[cfg(unix)]
mod kglobalaccel;
#[cfg(unix)]
mod portal;
#[cfg(windows)]
pub use crate::win::shortcuts::spawn;
#[cfg(unix)]
pub use portal::{detect_backend, portal_within, spawn};
#[cfg(unix)]
pub(crate) use portal::{fresh_token, portal_request, PORTAL_NAME, PORTAL_PATH};

/// The four bindable actions. Registering all of them is free — anything
/// the user leaves unbound in the compositor dialog is inert. No mode-off
/// hotkey by design (a mic-kill surprise). Serialized as its portal id.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    ToggleMute,
    ToggleBypass,
    PushToTalk,
    PushToMute,
}

impl Action {
    pub const ALL: [Action; 4] = [
        Action::ToggleMute,
        Action::ToggleBypass,
        Action::PushToTalk,
        Action::PushToMute,
    ];

    /// Stable portal shortcut id (what the compositor stores bindings by).
    pub fn id(&self) -> &'static str {
        match self {
            Action::ToggleMute => "toggle-mute",
            Action::ToggleBypass => "toggle-bypass",
            Action::PushToTalk => "push-to-talk",
            Action::PushToMute => "push-to-mute",
        }
    }

    /// User-facing string, shown verbatim in the DE's binding dialog.
    pub fn description(&self) -> &'static str {
        match self {
            Action::ToggleMute => "Toggle mute",
            Action::ToggleBypass => "Toggle bypass",
            Action::PushToTalk => "Push to talk",
            Action::PushToMute => "Push to mute",
        }
    }

    /// Reverse of [`Action::id`]; unknown ids are ignored, never a panic
    /// (a newer/foreign compositor could signal anything).
    pub fn from_id(id: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|a| a.id() == id)
    }
}

/// KDE repeats the pressed signal (`globalShortcutPressed`, and through
/// its portal `Activated`) at the keyboard's auto-repeat rate while a key
/// is down, so a press of a key that has not been released since its last
/// press is that repeat, and does nothing: the first press already acted.
/// No timing is involved (a stalled main loop or a long repeat delay would
/// break any window). A press whose release never comes (an invoked
/// shortcut, a lost release) costs the key's next press, which is ignored
/// and whose release resets it — for push-to-talk that errs toward muted.
fn slot(a: Action) -> usize {
    Action::ALL.iter().position(|x| *x == a).unwrap_or(0)
}

/// What the keys are currently doing, owned by the main loop and threaded
/// through every [`shortcut_transition`] call: which keys are down (to tell
/// auto-repeat from a press), whether push-to-mute's release may restore
/// (only a mute ITS OWN press performed — a tap while already muted must
/// never un-mute, the hot-mic corner), and whether a push-to-talk hold is
/// dangling when the session dies (the key promises live only while held).
#[derive(Default)]
pub struct Holds {
    /// Per action: the key reported a press and no release since.
    down: [bool; 4],
    /// The last push-to-mute press actually performed the mute.
    ptm_armed: bool,
    /// The release of that press will not be seen ([`release_unseen`]): the
    /// mute goes on until the key is pressed again.
    ptm_unseen: bool,
    /// Push-to-mute is held again, by the press that came for that.
    ptm_again: bool,
}

impl Holds {
    /// A push-to-talk hold is in progress — consulted when the portal
    /// session dies (the release would never arrive; err toward muted).
    pub fn ptt_held(&self) -> bool {
        self.down[slot(Action::PushToTalk)]
    }
    /// The session died: any release we were waiting for is lost.
    pub fn reset(&mut self) {
        *self = Holds::default();
    }
    /// The mode was changed by something other than a shortcut (tray,
    /// CLI): whatever push-to-mute had muted is now the user's choice, and
    /// its release must not undo it.
    pub fn user_mode_change(&mut self) {
        self.ptm_armed = false;
        self.ptm_unseen = false;
        self.ptm_again = false;
    }
    /// Record a press or release; true when the press is auto-repeat.
    fn repeat(&mut self, a: Action, activated: bool) -> bool {
        std::mem::replace(&mut self.down[slot(a)], activated) && activated
    }
}

/// The event is push-to-mute's press: the mute it starts is a hold, whose
/// release returns to the mode before it whatever `unmute-to` stored
/// ([`crate::control::after_transition`]).
pub fn holds_mute(action: Action, activated: bool) -> bool {
    action == Action::PushToMute && activated
}

/// The press/release state machine: what mode (if any) a shortcut event
/// selects, given the current selection, the toggle overlay's return
/// address and the key state. `None` = no-op. Guiding
/// principle for every ambiguous corner: err toward MUTED.
pub fn shortcut_transition(
    action: Action,
    activated: bool,
    current: Option<RunMode>,
    prev_alive: RunMode,
    holds: &mut Holds,
) -> Option<Option<RunMode>> {
    // A held key: its first press already acted. (A held toggle must not
    // flip back and forth; push-to-talk must not re-open a mic the user
    // just muted mid-hold; push-to-mute's hold goes on.)
    if holds.repeat(action, activated) {
        return None;
    }
    // Another shortcut chose a mode since: the mute whose end was not seen
    // is over, one that comes now is the user's.
    if activated && action != Action::PushToMute {
        holds.ptm_unseen = false;
    }
    match (action, activated) {
        // plain toggles: the CLI overlay machine, press only
        (Action::ToggleMute, true) => Some(crate::control::toggle_next(
            current,
            prev_alive,
            RunMode::Mute,
        )),
        (Action::ToggleBypass, true) => Some(crate::control::toggle_next(
            current,
            prev_alive,
            RunMode::Bypass,
        )),
        (Action::ToggleMute | Action::ToggleBypass, false) => None,

        // push-to-talk: live while held (entering from Mute or Off),
        // muted on release — the key's contract survives mid-hold state
        // changes because the safe direction is muted
        (Action::PushToTalk, true) => match current {
            Some(RunMode::Mute) | None => Some(Some(prev_alive)),
            Some(_) => None, // already live
        },
        // release: mute — but only an AUDIBLE state; already muted is a
        // clean no-op, and from Off there is nothing live to silence
        // (spawning a muted chain would fight a mid-hold Off click, or a
        // stray release in a startup race)
        (Action::PushToTalk, false) => match current {
            Some(m) if m != RunMode::Mute => Some(Some(RunMode::Mute)),
            _ => None,
        },

        // push-to-mute: silence while held. The press ARMS the release:
        // only a mute this press performed may be restored — tapping the
        // cough button while already muted must never end with a live mic.
        (Action::PushToMute, true) => {
            holds.ptm_again = std::mem::take(&mut holds.ptm_unseen);
            match current {
                // The mute of the press before, held on.
                Some(RunMode::Mute) if holds.ptm_again => None,
                Some(RunMode::Mute) | None => {
                    holds.ptm_armed = false;
                    None
                }
                Some(_) => {
                    holds.ptm_armed = true;
                    Some(Some(RunMode::Mute))
                }
            }
        }
        // release restores only if armed AND still muted: it returns to the
        // mode before the press unless the user picked a mode since (tray
        // or CLI disarm it; a shortcut round trip landing back on Mute
        // still restores — the key promises "silent only while held")
        (Action::PushToMute, false) => {
            let fire = holds.ptm_armed && current == Some(RunMode::Mute);
            holds.ptm_armed = false;
            holds.ptm_again = false;
            fire.then_some(Some(prev_alive))
        }
    }
}

/// What a hold key does whose release nobody will see: Windows hides the
/// keyboard while a window that runs as administrator is in front, on the
/// lock screen, and in its own questions. Push-to-talk ends, as nobody can
/// say it is still held. Push-to-mute stays muted until its key is pressed
/// again; a press that came for that, and is not seen either, is enough.
pub fn release_unseen(
    action: Action,
    current: Option<RunMode>,
    prev_alive: RunMode,
    holds: &mut Holds,
) -> Option<Option<RunMode>> {
    if action == Action::PushToMute && !holds.ptm_again {
        holds.down[slot(action)] = false;
        holds.ptm_unseen = holds.ptm_armed;
        return None;
    }
    shortcut_transition(action, false, current, prev_alive, holds)
}

/// What the worker reports into the main loop (bridged to `Event::Shortcut`).
#[derive(Debug, PartialEq)]
pub enum PortalEvent {
    /// Session up, signals flowing: Settings offers the shortcuts.
    Available,
    /// Setup failed or the session died: Settings offers none; the main
    /// loop retries via `Cmd::Retry`, throttled through a watchdog Backoff.
    Unavailable,
    Activated(Action),
    Deactivated(Action),
    /// The key's release will not be seen ([`release_unseen`]).
    Unseen(Action),
    /// The interactive bind dialog returned successfully — persist
    /// `shortcuts_setup` so future starts re-bind silently.
    BindDone,
    /// ConfigureShortcuts could not be CALLED (v1 portal, or the call
    /// errored) — the main loop points the user at the system's own
    /// keyboard-shortcut settings instead.
    ConfigureUnavailable,
    /// Which client serves the shortcuts in this session (sent once, before
    /// anything else): the window words its page by it.
    Backend(Backend),
    /// The keys the desktop reports for these actions (after Available;
    /// again whenever they change). Actions not in the list keep theirs.
    Keys(Vec<(Action, Keys)>),
}

/// Main-loop -> worker commands.
#[derive(Debug)]
pub enum Cmd {
    /// First-time interactive BindShortcuts ("Set up shortcuts").
    Bind,
    /// Open the compositor's configuration UI for the existing binds
    /// ("Change shortcuts", portal v2's ConfigureShortcuts). Compositors
    /// show the Bind dialog only for UNconfigured shortcuts (KDE re-binds
    /// silently), so this is the only dialog path once set up.
    Configure,
    /// Reconnect attempt after Unavailable (backoff-gated watchdog tick).
    Retry,
    /// The keys of the actions that have any (`Config::shortcut_keys`): at
    /// the start, and whenever the user sets one.
    #[cfg(windows)]
    Keys(std::collections::BTreeMap<String, String>),
    /// The app is quitting: let go of the keys, then acknowledge.
    Shutdown(std::sync::mpsc::Sender<()>),
}

/// On quit: ask the worker to let go of the keys and wait for it (bounded).
/// A detached worker would otherwise die with the process mid-cleanup, and
/// kglobalaccel keeps keys grabbed that nobody unregistered.
pub fn shutdown(cmds: &tokio::sync::mpsc::UnboundedSender<Cmd>, wait: Duration) {
    let (tx, rx) = std::sync::mpsc::channel();
    if cmds.send(Cmd::Shutdown(tx)).is_ok() {
        let _ = rx.recv_timeout(wait);
    }
}

/// Which client serves the shortcuts.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Backend {
    /// org.freedesktop.portal.GlobalShortcuts (GNOME, Plasma 6.4+, sandboxes).
    Portal,
    /// KDE's own shortcut service, for Plasma older than 6.4: its portal
    /// opens System Settings on every BindShortcuts, the call every start
    /// makes to bring the keys back (issue #20).
    KGlobalAccel,
    /// None: a sandbox on Plasma 5, where kglobalaccel is out of reach and
    /// KDE's portal names the binding after each session, so the keys never
    /// survive a restart while every start opens System Settings.
    Unsupported,
    /// HushMic itself, on Windows.
    #[cfg(windows)]
    App,
}

/// What the desktop portal said when asked for GlobalShortcuts.
#[derive(Clone, Debug, PartialEq)]
pub enum PortalAnswer {
    /// There, at this version.
    Version(u32),
    /// Not there: no portal service, or one without the interface (why).
    Missing(String),
    /// No answer within the budget (a portal being started on demand can
    /// take longer): unknown, not missing.
    NoAnswer(Duration),
}

#[cfg(test)]
mod tests {
    use super::*;
    use RunMode::*;

    /// A press or release of a key that is used as a separate tap each
    /// time: a press is preceded by the key's release (tests of repeats
    /// call shortcut_transition directly).
    fn st(
        a: Action,
        down: bool,
        cur: Option<RunMode>,
        prev: RunMode,
        h: &mut Holds,
    ) -> Option<Option<RunMode>> {
        if down {
            h.down[slot(a)] = false;
        }
        shortcut_transition(a, down, cur, prev, h)
    }

    #[test]
    fn a_held_key_acts_once() {
        // toggle: the repeats of one hold do not flip it back and forth
        let mut h = Holds::default();
        let tm = |down, cur, h: &mut Holds| {
            shortcut_transition(Action::ToggleMute, down, cur, Suppress, h)
        };
        assert_eq!(tm(true, Some(Suppress), &mut h), Some(Some(Mute)));
        for _ in 0..50 {
            assert_eq!(tm(true, Some(Mute), &mut h), None);
        }
        assert_eq!(tm(false, Some(Mute), &mut h), None);
        assert_eq!(
            tm(true, Some(Mute), &mut h),
            Some(Some(Suppress)),
            "a new press after the release"
        );
        // push-to-mute held: repeats keep the hold, the release restores
        let mut h = Holds::default();
        let ptm = |down, cur, h: &mut Holds| {
            shortcut_transition(Action::PushToMute, down, cur, Suppress, h)
        };
        assert_eq!(ptm(true, Some(Suppress), &mut h), Some(Some(Mute)));
        for _ in 0..50 {
            assert_eq!(ptm(true, Some(Mute), &mut h), None);
        }
        assert_eq!(ptm(false, Some(Mute), &mut h), Some(Some(Suppress)));
    }

    #[test]
    fn push_to_talk_repeats_never_reopen_a_mic_the_user_muted() {
        // Hold push-to-talk, mute (or turn off) from the tray mid-hold;
        // however late the key's repeats come, they must not bring the mic
        // back.
        for user in [Some(Mute), None] {
            let mut h = Holds::default();
            let ptt = |down, h: &mut Holds, cur| {
                shortcut_transition(Action::PushToTalk, down, cur, Suppress, h)
            };
            assert_eq!(ptt(true, &mut h, Some(Mute)), Some(Some(Suppress)));
            h.user_mode_change();
            for _ in 0..50 {
                assert_eq!(ptt(true, &mut h, user), None);
            }
            assert_eq!(ptt(false, &mut h, user), None, "stays as the user set it");
        }
    }

    #[test]
    fn a_press_without_release_costs_only_the_next_press() {
        // An invoked shortcut has no release: the key's next press is taken
        // for its repeat and ignored, its release resets the key.
        let mut h = Holds::default();
        let ptt = |down, h: &mut Holds, cur| {
            shortcut_transition(Action::PushToTalk, down, cur, Suppress, h)
        };
        assert_eq!(ptt(true, &mut h, Some(Mute)), Some(Some(Suppress)));
        // (the release got lost; something muted again meanwhile)
        assert_eq!(ptt(true, &mut h, Some(Mute)), None, "stays muted");
        assert_eq!(ptt(false, &mut h, Some(Mute)), None);
        assert_eq!(
            ptt(true, &mut h, Some(Mute)),
            Some(Some(Suppress)),
            "works again"
        );
    }

    #[test]
    fn a_mode_the_user_picked_survives_push_to_mute() {
        // Push-to-mute pressed (its release lost), the user mutes from the
        // tray, then taps the key: it must stay muted.
        let mut h = Holds::default();
        let ptm = |down, h: &mut Holds, cur| {
            shortcut_transition(Action::PushToMute, down, cur, Suppress, h)
        };
        assert_eq!(ptm(true, &mut h, Some(Suppress)), Some(Some(Mute)));
        h.user_mode_change();
        assert_eq!(ptm(true, &mut h, Some(Mute)), None);
        assert_eq!(ptm(false, &mut h, Some(Mute)), None, "stays muted");
        assert_eq!(ptm(true, &mut h, Some(Mute)), None, "a tap while muted");
        assert_eq!(ptm(false, &mut h, Some(Mute)), None, "never un-mutes");
    }

    /// Push-to-mute, seen or not, from `cur`: the mode after it.
    fn cough(cur: RunMode, seen: bool, h: &mut Holds) -> RunMode {
        let mut now = Some(cur);
        let press = shortcut_transition(Action::PushToMute, true, now, Suppress, h);
        now = press.unwrap_or(now);
        let end = match seen {
            true => shortcut_transition(Action::PushToMute, false, now, Suppress, h),
            false => release_unseen(Action::PushToMute, now, Suppress, h),
        };
        end.unwrap_or(now).unwrap()
    }

    #[test]
    fn push_to_mute_stays_muted_when_its_release_is_not_seen() {
        let mut h = Holds::default();
        assert_eq!(cough(Suppress, false, &mut h), Mute);
        // pressed again: silent while held, then back
        let again = shortcut_transition(Action::PushToMute, true, Some(Mute), Suppress, &mut h);
        assert_eq!(again, None);
        let end = shortcut_transition(Action::PushToMute, false, Some(Mute), Suppress, &mut h);
        assert_eq!(end, Some(Some(Suppress)));
        // and it is as before
        assert_eq!(cough(Suppress, true, &mut h), Suppress);
        // no release is ever seen: every second press brings the voice back
        assert_eq!(cough(Suppress, false, &mut h), Mute);
        assert_eq!(cough(Mute, false, &mut h), Suppress);
        assert_eq!(cough(Suppress, false, &mut h), Mute);
        assert_eq!(cough(Mute, true, &mut h), Suppress);
    }

    #[test]
    fn a_mute_the_user_chose_is_not_ended_by_an_unseen_release() {
        // muted before the key was pressed
        let mut h = Holds::default();
        for seen in [false, true, false] {
            assert_eq!(cough(Mute, seen, &mut h), Mute);
        }
        // live again from the tray: the next press mutes as ever
        let mut h = Holds::default();
        assert_eq!(cough(Suppress, false, &mut h), Mute);
        h.user_mode_change();
        assert_eq!(cough(Suppress, true, &mut h), Suppress);
        // live and muted again with another shortcut: that mute stays
        let mut h = Holds::default();
        assert_eq!(cough(Suppress, false, &mut h), Mute);
        for cur in [Mute, Suppress] {
            let t = st(Action::ToggleMute, true, Some(cur), Suppress, &mut h);
            assert_ne!(t, None);
            st(Action::ToggleMute, false, t.unwrap(), Suppress, &mut h);
        }
        assert_eq!(cough(Mute, true, &mut h), Mute);
        // turned off meanwhile: nothing comes back
        let mut h = Holds::default();
        assert_eq!(cough(Suppress, false, &mut h), Mute);
        assert_eq!(
            shortcut_transition(Action::PushToMute, true, None, Suppress, &mut h),
            None
        );
        assert_eq!(
            release_unseen(Action::PushToMute, None, Suppress, &mut h),
            None
        );
    }

    #[test]
    fn push_to_talk_ends_when_its_release_is_not_seen() {
        let mut h = Holds::default();
        let press = shortcut_transition(Action::PushToTalk, true, Some(Mute), Suppress, &mut h);
        assert_eq!(press, Some(Some(Suppress)));
        let end = |cur, h: &mut Holds| release_unseen(Action::PushToTalk, cur, Suppress, h);
        assert_eq!(end(Some(Suppress), &mut h), Some(Some(Mute)));
        assert!(!h.ptt_held());
        assert_eq!(end(Some(Mute), &mut h), None);
        assert_eq!(end(None, &mut h), None);
    }

    #[test]
    fn ids_and_descriptions_are_fixed() {
        let table = [
            (Action::ToggleMute, "toggle-mute", "Toggle mute"),
            (Action::ToggleBypass, "toggle-bypass", "Toggle bypass"),
            (Action::PushToTalk, "push-to-talk", "Push to talk"),
            (Action::PushToMute, "push-to-mute", "Push to mute"),
        ];
        for (a, id, desc) in table {
            assert_eq!(a.id(), id);
            assert_eq!(a.description(), desc);
            assert_eq!(Action::from_id(id), Some(a), "{id} round-trips");
        }
        assert_eq!(Action::from_id("frobnicate"), None);
        assert_eq!(Action::from_id(""), None);
    }

    #[test]
    fn toggles_mirror_the_cli_overlay() {
        // Same machine as `hushmic toggle mute|bypass`.
        let mut h = Holds::default();
        let t = |cur, prev, h: &mut Holds| st(Action::ToggleMute, true, cur, prev, h);
        assert_eq!(t(Some(Suppress), Suppress, &mut h), Some(Some(Mute)));
        assert_eq!(
            t(Some(Mute), Bypass, &mut h),
            Some(Some(Bypass)),
            "overlay returns"
        );
        assert_eq!(
            t(None, Suppress, &mut h),
            Some(Some(Mute)),
            "from Off: born muted"
        );
        // release of a plain toggle is nothing
        assert_eq!(
            st(Action::ToggleMute, false, Some(Mute), Suppress, &mut h),
            None
        );
        assert_eq!(
            st(Action::ToggleBypass, true, Some(Bypass), Suppress, &mut h),
            Some(Some(Suppress)),
            "toggle-bypass leaves bypass for the previous state"
        );
        assert!(!h.ptt_held(), "toggles never touch the hold state");
    }

    #[test]
    fn push_to_talk_is_live_while_held_muted_after() {
        let mut h = Holds::default();
        let press = |cur, prev, h: &mut Holds| st(Action::PushToTalk, true, cur, prev, h);
        // held: leave mute for the previous chain-alive state
        assert_eq!(press(Some(Mute), Suppress, &mut h), Some(Some(Suppress)));
        assert_eq!(
            press(Some(Mute), Bypass, &mut h),
            Some(Some(Bypass)),
            "bypass user talks in bypass"
        );
        // from Off: ENABLE into the previous state (born-muted spawn makes
        // the window leak-free; the user bound the key to be heard)
        assert_eq!(press(None, Suppress, &mut h), Some(Some(Suppress)));
        // already live: pressing does nothing (but the hold is tracked)
        assert_eq!(press(Some(Suppress), Suppress, &mut h), None);
        assert_eq!(press(Some(Bypass), Suppress, &mut h), None);
        assert!(h.ptt_held(), "a press means the key is down");
        // release mutes from every AUDIBLE state — even if the mode changed
        // mid-hold, the key's contract is "live only while held" (err
        // toward muted); already muted, it is a clean no-op (no dead-click
        // config/tray churn)
        for cur in [Some(Suppress), Some(Bypass)] {
            assert_eq!(
                st(Action::PushToTalk, false, cur, Suppress, &mut h),
                Some(Some(Mute)),
                "release from {cur:?}"
            );
        }
        assert_eq!(
            st(Action::PushToTalk, false, Some(Mute), Suppress, &mut h),
            None,
            "release while already muted changes nothing"
        );
        assert!(!h.ptt_held(), "release ends the hold");
        // ...and NOT from Off: Off is already silent, and re-enabling a
        // muted chain would fight a mid-hold Off click (or a stray
        // release during startup races) — same rule as push-to-mute's
        // release guard
        assert_eq!(
            st(Action::PushToTalk, false, None, Suppress, &mut h),
            None,
            "release from Off must not spawn a chain"
        );
    }

    #[test]
    fn push_to_mute_is_the_inverse_cough_button() {
        let mut h = Holds::default();
        let press = |cur, prev, h: &mut Holds| st(Action::PushToMute, true, cur, prev, h);
        assert_eq!(press(Some(Suppress), Suppress, &mut h), Some(Some(Mute)));
        // release restores the previous state — this press DID the muting
        assert_eq!(
            st(Action::PushToMute, false, Some(Mute), Bypass, &mut h),
            Some(Some(Bypass))
        );
        assert_eq!(press(Some(Bypass), Suppress, &mut h), Some(Some(Mute)));
        // a mid-hold change by the user wins over the armed restore (and
        // staying muted is the safe direction, so no forced un-mute)
        for cur in [Some(Suppress), Some(Bypass), None] {
            let mut armed = Holds::default();
            assert_eq!(
                st(
                    Action::PushToMute,
                    true,
                    Some(Suppress),
                    Suppress,
                    &mut armed
                ),
                Some(Some(Mute))
            );
            assert_eq!(
                st(Action::PushToMute, false, cur, Suppress, &mut armed),
                None,
                "release from {cur:?} must not fight a mid-hold change"
            );
        }
        // Off: nothing to silence, no chain spawn just to mute it
        let mut h = Holds::default();
        assert_eq!(press(None, Suppress, &mut h), None);
    }

    #[test]
    fn push_to_mute_tap_while_muted_never_unmutes() {
        // THE hot-mic corner: the user muted deliberately (toggle/tray),
        // then taps the cough button. The press has nothing to silence, so
        // the release must not "restore" a state the press never left —
        // otherwise a mute + reflexive tap ends with a live mic.
        let mut h = Holds::default();
        assert_eq!(
            st(Action::PushToMute, true, Some(Mute), Suppress, &mut h),
            None,
            "press while already muted is a no-op"
        );
        assert_eq!(
            st(Action::PushToMute, false, Some(Mute), Suppress, &mut h),
            None,
            "…and its release must stay muted"
        );
        // A stale release (press consumed by a dead session, key held
        // through a reconnect) is equally inert.
        let mut h = Holds::default();
        assert_eq!(
            st(Action::PushToMute, false, Some(Mute), Bypass, &mut h),
            None,
            "release without a live armed press never un-mutes"
        );
    }
}
