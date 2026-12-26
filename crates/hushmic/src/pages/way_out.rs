// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Windows: how the cleaned voice gets to the apps, as the pages say it.
//!
//! A program on Windows can't make a microphone by itself. HushMic plugs in
//! a USB microphone of its own through a driver (the "HushMic microphone"),
//! or plays into VB-CABLE (`outputs` in the snapshot). [`Trouble`] is what
//! keeps the chosen way from working, with its words and the one button that
//! helps: Live, first run and the settings all say it like this. [`Choice`]
//! is where the user takes one of the two, in first run and in the settings.

use eframe::egui::{self, accesskit::Role, Rect, Ui};

use super::status::no_engine;
use super::{util, Cx};
use crate::appstate::{Action, AppState, Mode, Phase, Platform};
use crate::tr;
use crate::ui::widgets::{self, Button, NoteKind, PickBy, PickChoice, PickGroup};
use crate::window::Link;
use hushmic_live::proto::{Fault, Installed, Job, Output, Setup, SetupFault, Shared};

/// The pages show Windows' rows and words.
pub fn windows(s: &AppState) -> bool {
    s.daemon.platform == Platform::Windows
}

/// HushMic's microphone as the apps list it: what the user picks there.
pub fn microphone(s: &AppState) -> String {
    s.outputs.listed()
}

/// HushMic cleans the microphone, and only the way to the apps is missing:
/// the picture, the replay and the controls work as always, but no app
/// hears it.
pub fn unheard(s: &AppState) -> bool {
    let e = &s.engine;
    windows(s)
        && s.pipewire.reachable
        && s.mode != Mode::Off
        && e.phase == Phase::Down
        && e.fault.as_ref().is_some_and(Fault::is_of_the_way_out)
        // the sound process runs, with the engine and the microphone
        && e.meter.is_some()
        && no_engine(s).is_none()
        && e.deaf.is_none()
}

/// What keeps the chosen way out from working.
#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    Missing(Output),
    /// Its setup runs.
    Installing(Output),
    /// Its driver is being taken away.
    Removing(Output),
    Old(Output, String),
    /// The HushMic microphone's driver is newer than HushMic knows.
    New(String),
    SwitchedOff(Output),
    /// Windows wants a restart before it works.
    Restart(Output),
    /// Windows can't start it; the number is the Device Manager's.
    Stuck(Output, u32),
    /// Another program has VB-CABLE for itself alone.
    Taken(Option<String>),
    /// The HushMic microphone is plugged in, and Windows' sound settings keep
    /// it from every program.
    MicOff,
    /// It is there, and HushMic can't use it.
    Broken(Output),
}

fn installed(s: &AppState, way: Output) -> &Installed {
    match way {
        Output::VbCable => &s.outputs.cable,
        Output::UsbMic => &s.outputs.usb,
    }
}

/// What is being done about it.
fn under_way(s: &AppState, way: Output) -> Option<Job> {
    match s.outputs.setup {
        Setup::Running { job, output } if output == way => Some(job),
        _ => None,
    }
}

/// Whether what `way` needs is on this computer, in a word or two. None
/// while nobody has looked.
pub fn state_word(s: &AppState, way: Output) -> Option<String> {
    match under_way(s, way) {
        Some(Job::Install) => return Some(tr!("way-st-setup-win")),
        Some(Job::Remove) => return Some(tr!("way-st-removal-win")),
        None => {}
    }
    Some(match installed(s, way) {
        Installed::Unknown => return None,
        Installed::No => tr!("way-st-missing-win"),
        Installed::Old { .. } => tr!("way-st-old-win"),
        Installed::New { .. } => tr!("way-st-new-win"),
        Installed::Restart => tr!("way-st-restart-win"),
        Installed::Off { .. } => tr!("way-st-off-win"),
        Installed::Broken { .. } => tr!("way-st-stuck-win"),
        Installed::Yes { .. } => tr!("way-st-ready-win"),
    })
}

/// None: the way out works, or nobody has looked yet. Also while nothing can
/// use it: the sound service is gone, or the engine can't run.
pub fn trouble(s: &AppState) -> Option<Trouble> {
    if !windows(s) || !s.pipewire.reachable || no_engine(s).is_some() {
        return None;
    }
    let way = s.outputs.chosen;
    let there = installed(s, way);
    match under_way(s, way) {
        Some(Job::Install) => return Some(Trouble::Installing(way)),
        Some(Job::Remove) => return Some(Trouble::Removing(way)),
        None => {}
    }
    match there {
        Installed::No => Some(Trouble::Missing(way)),
        Installed::Old { version } => Some(Trouble::Old(way, version.clone())),
        Installed::New { version } => Some(Trouble::New(version.clone())),
        Installed::Off { .. } => Some(Trouble::SwitchedOff(way)),
        Installed::Restart => Some(Trouble::Restart(way)),
        Installed::Broken { problem, .. } => Some(Trouble::Stuck(way, *problem)),
        Installed::Unknown | Installed::Yes { .. } => {
            // it is there: what the sound process says about it, once that
            // is more than a moment's trouble
            if s.mode == Mode::Off || s.engine.phase != Phase::Down {
                return None;
            }
            match s.engine.fault.as_ref()? {
                Fault::CableMissing | Fault::UsbMissing if *there == Installed::Unknown => {
                    Some(Trouble::Missing(way))
                }
                Fault::CableOld { found } => Some(Trouble::Old(way, found.clone())),
                Fault::CableBusy { by } => Some(Trouble::Taken(by.clone())),
                Fault::UsbRestart => Some(Trouble::Restart(way)),
                Fault::UsbOff => Some(Trouble::MicOff),
                Fault::CableMissing | Fault::UsbMissing | Fault::OutputFailed { .. } => {
                    Some(Trouble::Broken(way))
                }
                _ => None,
            }
        }
    }
}

/// VB-CABLE works, but HushMic does not have it for itself, though the
/// settings say so: what that means for a shared screen.
pub fn shared(s: &AppState) -> Option<Words> {
    let (lead, body) = match s.outputs.shared.as_ref()? {
        // the switch says it
        Shared::Asked => return None,
        Shared::With { by } => (
            match by {
                Some(app) => tr!("way-cable-shared-win", app = app.as_str()),
                None => tr!("way-cable-shared-anon-win"),
            },
            tr!("way-cable-shared-body-win"),
        ),
        Shared::Refused => (
            tr!("way-cable-refused-win"),
            tr!("way-cable-refused-body-win"),
        ),
    };
    let button = None;
    Some(Words { lead, body, button })
}

/// What the button beside the words does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Help {
    /// The daemon starts the setup that came with HushMic.
    Setup(Output),
    /// The daemon switches VB-CABLE's two ends on, as Windows' settings do.
    SwitchOn,
    /// Take this way out instead.
    Use(Output),
    /// A page in the browser, or one of Windows' settings.
    Open(&'static str),
}

impl Help {
    pub fn act(self, cx: &Cx<'_>) {
        match self {
            Help::Setup(way) => cx.send(Action::SetupOutput(way)),
            Help::SwitchOn => cx.send(Action::SetupOutput(Output::VbCable)),
            Help::Use(way) => cx.send(Action::SetOutput(way)),
            Help::Open(url) => util::open_url(url),
        }
    }
}

/// Pages in Windows' settings.
pub mod settings {
    pub const MICROPHONE: &str = "ms-settings:privacy-microphone";
    pub const STARTUP: &str = "ms-settings:startupapps";
    /// "All sound devices": also those that are switched off.
    pub const SOUND: &str = "ms-settings:sound-devices";
}

const CABLE_PAGE: &str = "https://vb-audio.com/Cable/";
/// This window opens the page, not the daemon: the browser of a program
/// that is not in front comes up behind the one that is.
const CABLE_FROM_ITS_MAKER: Help = Help::Open(CABLE_PAGE);

/// A trouble in words: what is wrong, what to do, and its button.
#[derive(Clone, Debug, PartialEq)]
pub struct Words {
    pub lead: String,
    pub body: String,
    pub button: Option<(String, Help)>,
}

impl Words {
    fn help(&self) -> Option<Help> {
        self.button.as_ref().map(|(_, help)| *help)
    }
}

/// The button that installs what `way` needs. VB-CABLE's setup asks for
/// administrator rights itself where it came with HushMic; else its page
/// opens.
fn install(s: &AppState, way: Output) -> (String, Help) {
    match way {
        Output::VbCable if s.outputs.cable_bundled => {
            (tr!("way-cable-install-win"), Help::Setup(way))
        }
        Output::VbCable => (tr!("way-cable-get-win"), CABLE_FROM_ITS_MAKER),
        Output::UsbMic => (tr!("way-usb-install-win"), Help::Setup(way)),
    }
}

impl Trouble {
    /// First run offers both ways until the chosen one is installed as it
    /// should be, and when it doesn't start: then the other one helps. A
    /// restart, a switch in Windows or a program that has it for itself are
    /// told without a choice.
    pub fn leaves_a_choice(&self) -> bool {
        match self {
            Trouble::Missing(_)
            | Trouble::Installing(_)
            | Trouble::Old(..)
            | Trouble::New(_)
            | Trouble::SwitchedOff(_)
            | Trouble::Stuck(..)
            | Trouble::Broken(_) => true,
            Trouble::Removing(_) | Trouble::Restart(_) | Trouble::Taken(_) | Trouble::MicOff => {
                false
            }
        }
    }

    /// In first run (`first`), to get what is missing is simply the next
    /// step: no warning before its setup has failed.
    fn kind(&self, s: &AppState, first: bool) -> NoteKind {
        let failed = |way| matches!(s.outputs.setup, Setup::Failed { output, .. } if output == way);
        match self {
            Trouble::Installing(_) | Trouble::Removing(_) => NoteKind::Info,
            Trouble::Missing(way) if first && !failed(*way) => NoteKind::Info,
            _ => NoteKind::Warn,
        }
    }

    pub fn words(&self, s: &AppState) -> Words {
        use Output::{UsbMic, VbCable};
        let bundled = s.outputs.cable_bundled;
        let instead = || (tr!("way-use-cable-win"), Help::Use(VbCable));
        let (lead, body, button) = match self {
            Trouble::Missing(VbCable) => (
                tr!("way-cable-missing-win"),
                if bundled {
                    tr!("way-cable-bundled-body-win")
                } else {
                    tr!("way-cable-missing-body-win")
                },
                Some(install(s, VbCable)),
            ),
            Trouble::Missing(UsbMic) => (
                tr!("way-usb-missing-win"),
                tr!("way-usb-missing-body-win"),
                Some(install(s, UsbMic)),
            ),
            Trouble::Installing(way) => (
                match way {
                    VbCable => tr!("way-cable-setup-win"),
                    UsbMic => tr!("way-usb-setup-win"),
                },
                tr!("way-setup-body-win"),
                None,
            ),
            Trouble::Removing(way) => (
                match way {
                    VbCable => tr!("way-cable-removal-win"),
                    UsbMic => tr!("way-usb-removal-win"),
                },
                tr!("way-removal-body-win"),
                None,
            ),
            Trouble::Old(VbCable, version) => {
                let (body, label, help) = if bundled {
                    (
                        tr!("way-cable-old-bundled-body-win"),
                        tr!("way-cable-install-new-win"),
                        Help::Setup(VbCable),
                    )
                } else {
                    (
                        tr!("way-cable-old-body-win"),
                        tr!("way-cable-get-new-win"),
                        CABLE_FROM_ITS_MAKER,
                    )
                };
                (
                    tr!("way-cable-old-win", version = version.as_str()),
                    body,
                    Some((label, help)),
                )
            }
            // another program's driver: HushMic never replaces it
            Trouble::Old(UsbMic, version) => (
                tr!("way-usb-old-win"),
                tr!("way-usb-old-body-win", version = version.as_str()),
                Some(instead()),
            ),
            Trouble::New(version) => (
                tr!("way-usb-new-win"),
                tr!("way-usb-new-body-win", version = version.as_str()),
                Some(instead()),
            ),
            Trouble::SwitchedOff(VbCable) => (
                tr!("way-cable-off-win"),
                tr!("way-cable-off-body-win"),
                Some((tr!("way-cable-switch-on-win"), Help::SwitchOn)),
            ),
            Trouble::SwitchedOff(UsbMic) => {
                (tr!("way-usb-off-win"), tr!("way-usb-off-body-win"), None)
            }
            Trouble::Restart(way) => (
                tr!("way-restart-win"),
                match way {
                    VbCable => tr!("way-restart-cable-body-win"),
                    UsbMic => tr!("way-restart-usb-body-win"),
                },
                None,
            ),
            Trouble::Stuck(way, problem) => (
                match way {
                    VbCable => tr!("way-cable-stuck-win"),
                    UsbMic => tr!("way-usb-stuck-win"),
                },
                tr!("way-stuck-body-win", problem = problem.to_string()),
                Some(install(s, *way)),
            ),
            Trouble::Taken(by) => (
                match by {
                    Some(app) => tr!("way-cable-taken-win", app = app.as_str()),
                    None => tr!("way-cable-taken-anon-win"),
                },
                tr!("way-cable-taken-body-win"),
                None,
            ),
            Trouble::MicOff => (
                tr!("way-usb-mic-off-win"),
                tr!("way-usb-mic-off-body-win"),
                Some((tr!("way-sound-settings-win"), Help::Open(settings::SOUND))),
            ),
            Trouble::Broken(way) => (
                match way {
                    VbCable => tr!("way-cable-broken-win"),
                    UsbMic => tr!("way-usb-broken-win"),
                },
                tr!("way-broken-body-win"),
                None,
            ),
        };
        let words = Words { lead, body, button };
        // the button was tried: why that didn't help, in place of what it
        // would do
        match (words.help(), &s.outputs.setup) {
            (Some(Help::Setup(way)), Setup::Failed { job, output, why })
                if (*job, *output) == (Job::Install, way) =>
            {
                self.tried(words, way, *why)
            }
            _ => words,
        }
    }

    /// `words` once the setup of `way` ended and the trouble is still there.
    fn tried(&self, words: Words, way: Output, why: SetupFault) -> Words {
        let (body, button) = match (why, way) {
            (SetupFault::Declined, _) => (tr!("way-declined-body-win"), words.button),
            (SetupFault::Failed, _) => {
                let body = match self {
                    Trouble::Old(..) => tr!("way-setup-failed-old-body-win"),
                    Trouble::Stuck(..) => tr!("way-setup-failed-stuck-body-win"),
                    _ => tr!("way-setup-failed-body-win"),
                };
                (body, words.button)
            }
            // files that aren't their maker's would be refused again: a
            // fresh copy helps
            (SetupFault::Wrong, Output::VbCable) => (
                tr!("way-cable-wrong-body-win"),
                Some((tr!("way-cable-get-win"), Help::Open(CABLE_PAGE))),
            ),
            (SetupFault::Wrong, Output::UsbMic) => (
                tr!("way-usb-wrong-body-win"),
                Some((tr!("way-get-hushmic-win"), Help::Open(util::url::WEBSITE))),
            ),
        };
        Words {
            lead: words.lead,
            body,
            button,
        }
    }
}

impl Words {
    /// As a note with its button, from the top left of `at` and as wide
    /// (Live has its own place for what is wrong). It is read out when it
    /// appears or changes. Returns its bottom.
    pub fn note(&self, ui: &mut Ui, cx: &Cx<'_>, kind: NoteKind, at: Rect, primary: bool) -> f32 {
        let mut c = util::child(ui, at, "way-out");
        let (said, ()) = widgets::note_with(&mut c, kind, &self.lead, &self.body, |ui| {
            let Some((label, help)) = &self.button else {
                return;
            };
            ui.add_space(NOTE_GAP);
            let b = if primary {
                Button::primary(label)
            } else {
                Button::secondary(label)
            };
            if ui.add(b.sm()).clicked() {
                help.act(cx);
            }
        });
        util::tell(ui.ctx(), said.id, util::Speak::Live);
        c.min_rect().bottom()
    }
}

/// Between a note's words and its button.
const NOTE_GAP: f32 = 10.0;

/// A trouble as a note ([`Words::note`]), as first run (`first`) and the
/// settings show it.
pub fn note(ui: &mut Ui, cx: &Cx<'_>, t: &Trouble, at: Rect, first: bool) -> f32 {
    let kind = t.kind(cx.state, first);
    t.words(cx.state).note(ui, cx, kind, at, first)
}

/// The ways out in the order they are offered: the one that is right for
/// nearly everybody first.
const WAYS: [Output; 2] = [Output::UsbMic, Output::VbCable];
/// The arrow keys rest this long before the way out they reached is chosen.
const ARROW_SETTLE: f64 = 0.4;
/// What the way out just chosen lacks comes into view, if it is known this
/// soon.
const ANSWERS: f64 = 2.0;
/// This much of a note's foot may stay below the window's edge: its button
/// is in view, and in a window of the usual size nothing moves.
const NOTE_FOOT: f32 = 8.0;

/// The choice between the ways out: two radio cards, each with what it is
/// and whether it is on this computer.
#[derive(Default)]
pub struct Choice {
    /// The way out the arrow keys reached, sent once they rest (each change
    /// opens another device).
    arrowed: Option<(Output, f64)>,
    /// The way out chosen here, and when.
    chosen: Option<(Output, f64)>,
}

impl Choice {
    /// The cards from the top left of `at` and as wide, as one radio group
    /// named `name`. While a setup runs, the choice stands. Returns the
    /// bottom of the last card.
    pub fn ui(&mut self, ui: &mut Ui, cx: &Cx<'_>, name: &str, at: Rect) -> f32 {
        let ctx = ui.ctx().clone();
        let s = cx.state;
        let free = !matches!(
            s.outputs.setup,
            Setup::Running {
                job: Job::Install,
                ..
            }
        );
        let chosen = s.outputs.chosen;
        let selected = WAYS.iter().position(|w| *w == chosen).unwrap_or(0);
        let mut group = widgets::a11y_children(ui, at, Role::RadioGroup, name);
        let mut picks = PickGroup::begin(&group, egui::Id::new("way-out-choice"), &WAYS, selected)
            .enabled(free);
        let mut y = at.top();
        for (i, way) in WAYS.into_iter().enumerate() {
            let (name, about) = named(s, way);
            let place = util::rect(at.left(), y, at.width(), 200.0);
            let mut c = util::child(&mut group, place, ("way-out-pick", i));
            let state = state_word(s, way);
            let r = picks.pick_with_state(&mut c, i, &name, state.as_deref(), &about);
            y = r.rect.bottom() + 8.0;
        }
        match picks.end(&group) {
            Some(PickChoice {
                index,
                by: PickBy::Activate,
            }) => {
                self.arrowed = None;
                if index != selected {
                    self.choose(cx, WAYS[index]);
                }
            }
            Some(PickChoice {
                index,
                by: PickBy::Arrow,
            }) => self.arrowed = (index != selected).then(|| (WAYS[index], cx.now)),
            None => {}
        }
        if !free {
            self.arrowed = None;
        }
        if let Some((way, since)) = self.arrowed {
            let left = since + ARROW_SETTLE - cx.now;
            if left > 0.0 {
                crate::ui::motion::repaint_in(&ctx, std::time::Duration::from_secs_f64(left));
            } else {
                self.arrowed = None;
                self.choose(cx, way);
            }
        }
        y - 8.0
    }

    fn choose(&mut self, cx: &Cx<'_>, way: Output) {
        cx.send(Action::SetOutput(way));
        self.chosen = Some((way, cx.now));
    }

    /// The page or the window goes away: what the arrow keys reached is
    /// chosen now.
    pub fn flush(&mut self, link: &Link) {
        if let Some((way, _)) = self.arrowed.take() {
            link.send(Action::SetOutput(way));
        }
    }

    /// Once after a choice: HushMic has taken it, and what it lacks is known.
    pub fn answered(&mut self, cx: &Cx<'_>) -> bool {
        let chosen = cx.state.outputs.chosen;
        let new = |c: &mut (Output, f64)| c.0 == chosen && cx.now - c.1 < ANSWERS;
        self.chosen.take_if(new).is_some()
    }
}

/// What `way` is called where the user takes one, and what to know about it:
/// how it gets on this computer only as long as it isn't there.
fn named(s: &AppState, way: Output) -> (String, String) {
    let (name, about, how) = match way {
        Output::UsbMic => (
            tr!("way-usb-win"),
            tr!("set-way-usb-cap-win"),
            Some(tr!("set-way-usb-how-win")),
        ),
        Output::VbCable => (
            tr!("way-cable-win"),
            tr!("set-way-cable-cap-win"),
            (!s.outputs.cable_bundled).then(|| tr!("set-way-cable-how-win")),
        ),
    };
    let about = match how {
        Some(how) if *installed(s, way) == Installed::No => format!("{about} {how}"),
        _ => about,
    };
    (name, about)
}

/// Brings `note` into view as far as its button needs: in a low window (a
/// small screen at 200 %) that would stay below the edge.
pub fn bring_in(ui: &Ui, note: Rect) {
    let shown = Rect::from_min_max(note.min, note.max - egui::vec2(0.0, NOTE_FOOT));
    ui.scroll_to_rect(shown, None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appstate::mock::{state, Scenario, Windows as W};

    fn at(w: W) -> AppState {
        state(Scenario::Windows(w))
    }

    type Change = fn(&mut AppState);

    fn with(w: W, change: impl Fn(&mut AppState)) -> AppState {
        let mut s = at(w);
        change(&mut s);
        s
    }

    /// The pages go on as usual only while the sound really runs.
    #[test]
    fn unheard_is_a_missing_way_out_and_nothing_else() {
        assert!(unheard(&at(W::UsbRestart)));
        #[rustfmt::skip]
        let no: [(&str, Change); 9] = [
            ("the sound process has not begun", |s| s.engine.meter = None),
            ("the engine did not start", |s| s.engine.error = Some("no model file".into())),
            ("Windows keeps the microphone", |s| s.engine.deaf = Some(Fault::MicDenied)),
            ("it is about the microphone", |s| s.engine.fault = Some(Fault::MicGone)),
            ("nothing is known", |s| s.engine.fault = None),
            ("turned off", |s| s.mode = Mode::Off),
            ("it may pass", |s| s.engine.phase = Phase::Reconnecting),
            ("no sound service", |s| s.pipewire.reachable = false),
            ("Linux", |s| s.daemon.platform = Platform::Linux),
        ];
        for missing in [W::UsbMissing, W::CableMissing] {
            assert!(unheard(&at(missing)), "{missing:?}");
            for (why, change) in no {
                assert!(!unheard(&with(missing, change)), "{missing:?}: {why}");
            }
        }
    }

    #[test]
    fn what_is_missing_is_no_warning_in_first_run_before_its_setup_failed() {
        use Output::{UsbMic, VbCable};
        for (w, way, other) in [
            (W::UsbMissing, UsbMic, VbCable),
            (W::CableMissing, VbCable, UsbMic),
        ] {
            let kind = |failed: Option<Output>, first| {
                let s = with(w, |s| {
                    if let Some(output) = failed {
                        let (job, why) = (Job::Install, SetupFault::Declined);
                        s.outputs.setup = Setup::Failed { job, output, why };
                    }
                });
                trouble(&s).unwrap().kind(&s, first)
            };
            assert_eq!(kind(None, true), NoteKind::Info, "{way:?}");
            assert_eq!(kind(Some(other), true), NoteKind::Info, "{way:?}");
            assert_eq!(kind(Some(way), true), NoteKind::Warn, "{way:?}");
            assert_eq!(kind(None, false), NoteKind::Warn, "{way:?}");
        }
    }

    #[test]
    fn the_trouble_is_what_is_installed_and_then_what_the_sound_process_says() {
        for (way, there, lacks, off) in [
            (Output::UsbMic, W::InCall, W::UsbMissing, W::UsbMissingOff),
            (
                Output::VbCable,
                W::CableInCall,
                W::CableMissing,
                W::CableMissingOff,
            ),
        ] {
            let missing = Some(Trouble::Missing(way));
            assert_eq!(trouble(&at(lacks)), missing);
            assert_eq!(trouble(&at(off)), missing, "off too");
            assert_eq!(trouble(&at(there)), None);
            // nobody could look: the sound process knows it too
            let set = |s: &mut AppState, there| match way {
                Output::UsbMic => s.outputs.usb = there,
                Output::VbCable => s.outputs.cable = there,
            };
            let unknown = |s: &mut AppState| set(s, Installed::Unknown);
            assert_eq!(trouble(&with(lacks, unknown)), missing);
            assert_eq!(trouble(&with(there, unknown)), None);
            // it is installed, and the sound process can't find it
            let yes = |s: &mut AppState| {
                let version = "1".into();
                set(s, Installed::Yes { version })
            };
            let broken = trouble(&with(lacks, yes));
            assert_eq!(broken, Some(Trouble::Broken(way)));
        }
        // another program lets go of the cable again after a moment
        let taken = trouble(&at(W::CableTaken));
        assert!(matches!(taken, Some(Trouble::Taken(Some(_)))), "{taken:?}");
        let moment = with(W::CableTaken, |s| s.engine.phase = Phase::Reconnecting);
        assert_eq!(trouble(&moment), None);
        // nothing to install for what can't run
        for w in [
            W::ProcessorNoUsb,
            W::ProcessorNoCable,
            W::EngineFailedNoUsb,
            W::EngineFailedNoCable,
            W::SoundGone,
        ] {
            assert_eq!(trouble(&at(w)), None, "{w:?}");
        }
    }

    /// A setup that ended says why the trouble is still there: its own way's
    /// setup only, and with the button it was started with.
    #[test]
    fn a_setup_that_ended_says_what_is_still_wrong() {
        crate::i18n::pin_english();
        let words = |w, output, why| {
            let s = with(w, |s| {
                s.outputs.cable_bundled = true;
                let job = Job::Install;
                s.outputs.setup = Setup::Failed { job, output, why };
            });
            let words = trouble(&s).unwrap().words(&s);
            (words.body, words.button.unwrap().1)
        };
        let (cable, usb) = (Output::VbCable, Output::UsbMic);
        let gone = "The setup ended, but the device isn’t there. Restart Windows, then try again.";
        let old =
            "The setup ended, but the old version is still there. Restart Windows, then try again.";
        let stuck = "The setup ended, but that didn’t help. Restart Windows, then try again.";
        for (w, way, other, body) in [
            (W::UsbMissing, usb, cable, gone),
            (W::UsbStuck, usb, cable, stuck),
            (W::CableMissing, cable, usb, gone),
            (W::CableOld, cable, usb, old),
            (W::CableStuck, cable, usb, stuck),
        ] {
            let again = Help::Setup(way);
            let failed = words(w, way, SetupFault::Failed);
            assert_eq!(failed, (body.to_string(), again), "{w:?}");
            let (declined, button) = words(w, way, SetupFault::Declined);
            assert!(declined.contains("got a No"), "{w:?}: {declined}");
            assert_eq!(button, again);
            // the other way's setup says nothing about this one
            let (others, _) = words(w, other, SetupFault::Failed);
            assert!(!others.contains("ended"), "{w:?}: {others}");
        }
        // (switching it on is none)
        let off = |why| words(W::CableSwitchedOff, cable, why);
        let said = off(SetupFault::Declined);
        assert!(said.0.starts_with("HushMic can switch it on."), "{said:?}");
        assert_eq!(said.1, Help::SwitchOn);
        for (w, way, page) in [
            (W::UsbMissing, usb, util::url::WEBSITE),
            (W::CableMissing, cable, CABLE_PAGE),
        ] {
            let (wrong, button) = words(w, way, SetupFault::Wrong);
            assert!(wrong.starts_with("The files aren’t the ones"), "{wrong}");
            assert_eq!(button, Help::Open(page));
        }
    }

    /// The way out that is taken away says so at once, whatever else is
    /// wrong, and one that stays after all says nothing.
    #[test]
    fn a_removal_is_told_as_one() {
        crate::i18n::pin_english();
        for (w, way, lead) in [
            (W::CableRemoval, Output::VbCable, "Removing VB-CABLE…"),
            (
                W::UsbRemoval,
                Output::UsbMic,
                "Removing the HushMic microphone…",
            ),
        ] {
            let mut s = at(w);
            let words = trouble(&s).unwrap().words(&s);
            assert_eq!((words.lead.as_str(), words.button), (lead, None));
            assert!(!words.body.contains("goes on"), "{}", words.body);
            assert_eq!(state_word(&s, way).unwrap(), "Removing…");
            // it is the other one's: nothing is wrong with this one
            s.outputs.chosen = match way {
                Output::VbCable => Output::UsbMic,
                Output::UsbMic => Output::VbCable,
            };
            let there = Installed::Yes {
                version: "1".into(),
            };
            (s.outputs.usb, s.outputs.cable) = (there.clone(), there);
            assert_eq!(trouble(&s), None);
            s.outputs.chosen = way;
            s.engine.phase = Phase::Ready;
            for why in [SetupFault::Declined, SetupFault::Failed] {
                let (job, output) = (Job::Remove, way);
                s.outputs.setup = Setup::Failed { job, output, why };
                assert_eq!(trouble(&s), None);
                assert_eq!(state_word(&s, way).unwrap(), "Installed");
            }
            // gone all the same: nothing of the setup it did not have
            match way {
                Output::VbCable => s.outputs.cable = Installed::No,
                Output::UsbMic => s.outputs.usb = Installed::No,
            }
            let words = trouble(&s).unwrap().words(&s);
            assert!(!words.body.contains("ended"), "{}", words.body);
        }
    }

    #[test]
    fn the_microphone_has_the_name_windows_gives() {
        let named = with(W::InCall, |s| {
            s.outputs.microphone = Some("Mikrofon (HushMic)".into())
        });
        assert_eq!(microphone(&named), "Mikrofon (HushMic)");
        // while there is none, the name it will have
        assert_eq!(microphone(&at(W::UsbMissing)), "HushMic");
        let cable = "CABLE Output (VB-Audio Virtual Cable)";
        assert_eq!(microphone(&at(W::CableMissing)), cable);
    }
}
