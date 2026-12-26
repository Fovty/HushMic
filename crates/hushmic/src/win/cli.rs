// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The command line on Windows: the help, and the commands that are more
//! than one request to the running HushMic. The microphones go by the names
//! Windows' sound settings have for them; their ids tell two of one name
//! apart.

use super::faults::{helps, name, stands};
use super::live::{has, sources, Sound};
use super::setup::Job;
use super::ways;
use crate::appstate::{Keys, ShortcutsState};
use crate::config_cli::render_devices;
use crate::controller::RunMode;
use crate::shortcuts::Action;
use hushmic_live::proto::{Installed, Output, Outputs, Setup};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// The mode a start begins with. Only the setup names one (`--tray mute`):
/// it closes HushMic for an update and starts it again, and who is muted in a
/// call meanwhile must stay muted. Takes the word out of `args`. The help does
/// not name it: any other start begins with the suppression.
pub fn first_mode(args: &mut Vec<String>) -> RunMode {
    let mode = match args.as_slice() {
        [start, mode] if start == "--tray" || start == "--headless" => match mode.as_str() {
            "mute" => RunMode::Mute,
            "bypass" => RunMode::Bypass,
            _ => return RunMode::default(),
        },
        _ => return RunMode::default(),
    };
    args.truncate(1);
    mode
}

/// `hushmic --help`.
pub const USAGE: &str = "\
usage: hushmic                 start HushMic and open its window
                               (one that runs already opens it instead)
       hushmic --tray          start it with its tray icon only (as at sign-in)
       hushmic --headless      start it without a tray icon or window
       hushmic --window [--page PAGE] [--mock SCENARIO] [--size WxH]
                    [--theme dark|light] [--reduced-motion]
                               the window alone (HushMic opens it; --mock shows a sample state)
       hushmic --version, -V   print the version and where its files are
       hushmic --doctor        print a diagnostics report (exits 1 on problems)
       hushmic --help, -h      this text (COMMAND --help or help COMMAND: that
                               command's own help)

control (talks to the running HushMic):
       hushmic status [--json]      what it is doing
       hushmic mode [STATE]         print or set: suppress|bypass|mute|off
       hushmic toggle mute|bypass   go there, or back to the state before
       hushmic unmute-to suppress|bypass
                                    what unmuting returns to (not muted: the
                                    next mute's)
       hushmic quit [--force]       stop it; returns once it is gone. Refuses while
                                    files are cleaning or cleaned and not saved
                                    (--force: quit)
       hushmic watch                its state as JSON lines, one per change
       hushmic refresh              look at the sound devices again now
       hushmic retry                retry a microphone that is down, now
       hushmic output [--json]      the ways into your apps: how each stands,
                                    and what it needs
       hushmic output setup|remove usb-mic|vb-cable
                                    install the driver of one, or take it away again
       hushmic shortcuts            the keys that work in every app
       hushmic shortcuts set ACTION KEYS|none
                                    change them: ctrl+alt+m
       hushmic miccheck             record a few seconds, play them back raw, then
                                    cleaned (no window needed; notifications guide);
                                    returns when both have played
       hushmic notice hide APP [NAME] | show APP
                                    leave APP out of the apps listed as recording
                                    the microphone directly, or list it again
       hushmic profile reset DEVICE forget a microphone's own settings

recordings:
       hushmic open-files FILE|FOLDER… [-r]
                                    put them on the Files page (starts HushMic
                                    if it is not running); -r: subfolders too
       hushmic clean FILE|FOLDER… [-r] [--strength gentle|medium|strong|maximum]
                    [--model quality|light] [--track N|all] [--out DIR] [--json]
                    [--quiet]
                                    clean them; each saves as \"NAME (cleaned).EXT\"
                                    next to it (exit 1 if any could not be)

settings (applied live while running, saved to the file otherwise):
       hushmic config [--json]           every key = value
       hushmic config get KEY [--json]
       hushmic config set [--defaults] KEY VALUE
       hushmic config path
       hushmic devices [--json]          microphones usable as `mic`
  keys: mic model attn_limit noise_gate noise_gate_level autostart tray tray_icon
        notifications voice_hold appearance output cable_shared raw

exit codes: 0 ok, 1 usage error or failed, 2 not running (control commands),
            3 already running (--tray, --headless)
";

/// The microphones a user can speak of: the ones that are there, and the
/// ones the settings know of though they are gone.
pub struct Mics<'a> {
    pub sound: &'a Sound,
    /// Name by id ([`super::known`]).
    pub known: &'a BTreeMap<String, String>,
}

impl Mics<'_> {
    /// Id and name, what is there first.
    fn all(&self) -> Vec<(&str, &str)> {
        let there = &self.sound.microphones;
        let gone = |id: &str| !there.iter().any(|m| m.is(id));
        let known = self.known.iter().filter(|(id, _)| gone(id));
        (there.iter())
            .map(|m| (m.id.as_str(), m.name.as_str()))
            .chain(known.map(|(id, name)| (id.as_str(), name.as_str())))
            .collect()
    }

    /// The id of the one the user means by `text`: its id, or its name in
    /// Windows' sound settings. None: there is no such microphone. Err:
    /// several have this name.
    pub fn find(&self, text: &str) -> Result<Option<String>, String> {
        let text = text.trim();
        // The Device Manager has the ids in capitals.
        let same = |id: &str| id.eq_ignore_ascii_case(text);
        let mut there = self.sound.microphones.iter();
        if let Some(m) = there.find(|m| same(&m.id) || m.also.as_deref().is_some_and(same)) {
            return Ok(Some(m.id.clone()));
        }
        let named: Vec<&str> = (self.all().into_iter())
            .filter(|(id, name)| same(id) || name.to_lowercase() == text.to_lowercase())
            .map(|(id, _)| id)
            .collect();
        match named[..] {
            [] => Ok(None),
            [id] => Ok(Some(id.to_string())),
            _ => Err(format!(
                "there are {} microphones called {text}; choose one by its id:\n  {}",
                named.len(),
                named.join("\n  ")
            )),
        }
    }

    /// An answer in the words people know: names in the place of ids.
    pub fn name_in(&self, said: &str) -> String {
        (self.all().iter()).fold(said.to_string(), |s, (id, name)| s.replace(id, name))
    }
}

/// `hushmic devices`: the microphones by name, each with its id; the chosen
/// one is marked.
pub fn devices(sound: &Sound, chosen: Option<&str>, json: bool) -> String {
    // In the settings it may still have the id it had before.
    let chosen = chosen.and_then(|c| sound.microphones.iter().find(|m| m.is(c)));
    let chosen = chosen.map(|m| m.id.as_str());
    if json || sound.microphones.is_empty() {
        return render_devices(&sources(sound), chosen, json);
    }
    (sound.microphones.iter())
        .map(|m| {
            let mark = if chosen == Some(m.id.as_str()) {
                "*"
            } else {
                " "
            };
            format!("{mark} {}\t{}\n", m.name, m.id)
        })
        .collect()
}

/// After a microphone was chosen: a word if it is not there now. (Saved all
/// the same: it is taken once it is plugged in.)
pub fn not_there(sound: &Sound, id: &str) -> Option<String> {
    let gone = sound.service && id != "default" && !has(sound, id);
    gone.then(|| {
        format!(
            "warning: {id} is not a microphone HushMic can use now (see hushmic devices); \
             until it is, HushMic follows the system default"
        )
    })
}

/// `hushmic shortcuts`: every action with its keys. `now`: what the running
/// HushMic knows of them.
pub fn shortcuts(keys: &BTreeMap<String, String>, now: Option<&ShortcutsState>) -> String {
    let none = String::from("none");
    let row = |a: &Action| {
        let keys = keys.get(a.id()).unwrap_or(&none);
        let note = match now.and_then(|now| got(*a, keys, now)) {
            Some(false) => " (does nothing: another app has these keys)",
            _ => "",
        };
        format!("{:14} {keys:20} {}{note}\n", a.id(), a.description())
    };
    let rows: String = Action::ALL.iter().map(row).collect();
    rows + "(change one: hushmic shortcuts set ACTION KEYS, or none)\n"
}

/// The answer to `shortcuts set ACTION none`, after the action.
pub const NO_KEYS: &str = "no keys";

/// Whether HushMic got these keys from Windows, or another program has
/// them. None: that has not been said.
fn got(action: Action, keys: &str, now: &ShortcutsState) -> Option<bool> {
    match &now.keys.iter().find(|k| k.action == action)?.keys {
        Keys::Text(k) if k == keys => Some(true),
        Keys::Taken(k) if k == keys => Some(false),
        _ => None,
    }
}

/// Windows says within some milliseconds whether HushMic gets the keys it
/// asks for. How long to wait for that, and how often to look.
const KEYS_WITHIN: Duration = Duration::from_secs(1);
const KEYS_EVERY: Duration = Duration::from_millis(50);

/// What to add to the answer to `shortcuts set`, whose keys are saved in any
/// case. `now`: what the running HushMic knows of them.
fn after_keys(said: &str, mut now: impl FnMut() -> Option<ShortcutsState>) -> Option<String> {
    let (action, keys) = said.trim_end().split_once(": ")?;
    let action = Action::from_id(action)?;
    let end = Instant::now() + KEYS_WITHIN;
    while keys != NO_KEYS && Instant::now() < end {
        // While nobody asks Windows for keys, nothing comes.
        match got(action, keys, &now().filter(|now| now.available)?) {
            Some(true) => return None,
            Some(false) => {
                return Some(
                    "warning: another app has these keys; HushMic gets them once that one \
                     lets go"
                        .into(),
                );
            }
            None => std::thread::sleep(KEYS_EVERY),
        }
    }
    None
}

/// How a setup or a removal went, once none runs any more: the exit code
/// and what to say. None: it still runs.
pub fn setup_ended(job: Job, way: Output, now: &Outputs) -> Option<(i32, String)> {
    match now.setup {
        Setup::Running { .. } => return None,
        Setup::Failed {
            job: done,
            output,
            why,
        } if (done, output) == (job, way) => {
            return Some((1, format!("hushmic: {}", ways::failed(job, way, why))));
        }
        _ => {}
    }
    let there = match way {
        Output::VbCable => &now.cable,
        Output::UsbMic => &now.usb,
    };
    let is = format!("{} {}", name(way), stands(way, there));
    let said = match (job, there, helps(way, there)) {
        (Job::Install, Installed::Restart, _) => {
            format!("{} works after a restart of Windows", name(way))
        }
        (Job::Remove, Installed::No, _) => format!("{} was removed", name(way)),
        (Job::Remove, Installed::Restart, _) => {
            format!("{} is gone after a restart of Windows", name(way))
        }
        (Job::Install, _, Some(help)) => format!("{is} ({help})"),
        _ => is,
    };
    Some((0, said))
}

/// How often it is asked whether a setup still runs.
const PAUSE: Duration = Duration::from_millis(300);
/// How long there may be no answer meanwhile. (Windows is busy with a new
/// driver.)
const SILENT: Duration = Duration::from_secs(30);

/// Stays until a setup has ended: the user may take a while to answer
/// Windows' question, and the driver's setup takes its time. `ask`: what the
/// running HushMic answers to `output --json`.
fn until_ended(
    job: Job,
    way: Output,
    silent: Duration,
    mut ask: impl FnMut() -> (i32, String),
) -> (i32, String) {
    let mut answered = Instant::now();
    loop {
        std::thread::sleep(PAUSE);
        let now = match ask() {
            (0, text) => {
                answered = Instant::now();
                serde_json::from_str::<Outputs>(&text).ok()
            }
            (2, _) => return (1, "hushmic stopped during the setup".into()),
            hangs if answered.elapsed() > silent => return hangs,
            _ => None,
        };
        if let Some(end) = now.and_then(|now| setup_ended(job, way, &now)) {
            return end;
        }
    }
}

#[cfg(windows)]
pub use answer::{after, answer, Answer};

#[cfg(windows)]
mod answer {
    use super::*;
    use crate::apps::id_of_program;
    use crate::cli_help::usage;
    use crate::config::Config;
    use crate::control;
    use crate::win::child::Heard;
    use crate::win::keeper::Keeper;
    use crate::win::known::Known;
    use crate::win::live::{known_in, look_now};
    use serde_json::Value;

    pub enum Answer {
        /// The exit code, and what to print.
        Here(i32, String),
        /// It is for the running HushMic, in these words.
        Ask(Vec<String>),
    }

    fn ask(words: &[&str]) -> (i32, String) {
        let words: Vec<String> = words.iter().map(|w| w.to_string()).collect();
        control::client_run(&words)
    }

    fn ask_json(words: &[&str]) -> Option<Value> {
        match ask(words) {
            (0, text) => serde_json::from_str(&text).ok(),
            _ => None,
        }
    }

    fn known() -> BTreeMap<String, String> {
        Known::load(&known_in(&crate::dirs::state()))
            .names()
            .clone()
    }

    /// What a command says that is answered here, and the words of the
    /// others as the running HushMic takes them.
    pub fn answer(words: &[&str]) -> Answer {
        let (code, text) = match words {
            ["devices"] => devices(false),
            ["devices", "--json"] => devices(true),
            ["devices", ..] => (1, usage("devices").unwrap_or_default()),
            ["output"] => output(false),
            ["output", "--json"] => output(true),
            ["output", "setup", way] => set_up(Job::Install, way),
            ["output", "remove", way] => set_up(Job::Remove, way),
            ["shortcuts"] => shortcuts(),
            ["config", "set", "mic", name @ ..] if !name.is_empty() => {
                return by_name(&["config", "set", "mic"], &name.join(" "));
            }
            ["profile", "reset", name @ ..] if !name.is_empty() => {
                return by_name(&["profile", "reset"], &name.join(" "));
            }
            ["notice", verb @ ("hide" | "show"), app, name @ ..] => {
                let app = id_of_program(app);
                let words = ["notice", verb, &app]
                    .into_iter()
                    .chain(name.iter().copied());
                return Answer::Ask(words.map(str::to_string).collect());
            }
            _ => return Answer::Ask(words.iter().map(|w| w.to_string()).collect()),
        };
        Answer::Here(code, text)
    }

    /// The command with the id of the microphone that is meant.
    fn by_name(command: &[&str], text: &str) -> Answer {
        let (sound, known) = (&look_now(), &known());
        let id = match (Mics { sound, known }).find(text) {
            Ok(id) => id.unwrap_or_else(|| text.to_string()),
            Err(several) => return Answer::Here(1, several),
        };
        let words = command.iter().map(|w| w.to_string());
        Answer::Ask(words.chain([id]).collect())
    }

    /// What was answered to `words` (it went well), as people read it.
    pub fn after(words: &[&str], said: String) -> String {
        if let ["shortcuts", "set", ..] = words {
            return match after_keys(&said, shortcuts_now) {
                Some(warning) => format!("{}\n{warning}", said.trim_end()),
                None => said,
            };
        }
        if !matches!(words, ["config"] | ["config", "set", ..] | ["profile", ..]) {
            return said;
        }
        let (sound, known) = (&look_now(), &known());
        let named = Mics { sound, known }.name_in(&said);
        match words {
            ["config", "set", "mic", id] => match not_there(sound, id) {
                Some(warning) => {
                    let warning = Mics { sound, known }.name_in(&warning);
                    format!("{}\n{warning}", named.trim_end())
                }
                None => named,
            },
            _ => named,
        }
    }

    fn devices(json: bool) -> (i32, String) {
        let sound = look_now();
        if !sound.service {
            let text =
                "hushmic: Windows' sound service does not answer (is Windows Audio running?)";
            return (1, text.into());
        }
        // The running HushMic has the settings, else the file.
        let chosen = match ask_json(&["status", "--json"]) {
            Some(v) => v["mic"]["configured"].as_str().map(str::to_string),
            None => Config::load().mic,
        };
        (0, super::devices(&sound, chosen.as_deref(), json))
    }

    /// Also answered while HushMic does not run: what is installed does not
    /// depend on it.
    fn output(json: bool) -> (i32, String) {
        let words: &[&str] = match json {
            true => &["output", "--json"],
            false => &["output"],
        };
        match ask(words) {
            (2, _) => {
                let (chosen, sound) = (Config::load().output, look_now());
                let o = Keeper::new().outputs(chosen, Some(&sound), &Heard::default());
                (0, ways::render(&o, None, json))
            }
            answer => answer,
        }
    }

    /// Starts it and stays until it has ended.
    fn set_up(job: Job, way: &str) -> (i32, String) {
        let Some(way) = Output::parse(way) else {
            return (1, usage("output").unwrap_or_default());
        };
        let verb = match job {
            Job::Install => "setup",
            Job::Remove => "remove",
        };
        let (code, said) = ask(&["output", verb, way.as_str()]);
        // (A second line says what to do meanwhile.)
        if code != 0 || said.lines().next() != Some(control::SETUP_RUNS) {
            return (code, said);
        }
        println!("{}", said.trim_end());
        until_ended(job, way, SILENT, || ask(&["output", "--json"]))
    }

    fn shortcuts() -> (i32, String) {
        let keys = match ask_json(&["config", "get", "shortcut_keys", "--json"]) {
            Some(mut v) => serde_json::from_value(v["shortcut_keys"].take()).unwrap_or_default(),
            None => Config::load().shortcut_keys,
        };
        (0, super::shortcuts(&keys, shortcuts_now().as_ref()))
    }

    fn shortcuts_now() -> Option<ShortcutsState> {
        let mut status = ask_json(&["status", "--json"])?;
        serde_json::from_value(status["windows"]["shortcuts"].take()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hushmic_live::proto::{Device, SetupFault};

    fn mic(id: &str, name: &str) -> Device {
        Device {
            id: id.into(),
            name: name.into(),
            ..Device::default()
        }
    }

    #[test]
    fn the_setup_names_the_mode_a_start_begins_with() {
        for (given, mode, left) in [
            ("--tray", RunMode::Suppress, "--tray"),
            ("--tray mute", RunMode::Mute, "--tray"),
            ("--headless bypass", RunMode::Bypass, "--headless"),
            // for the rest somebody else says what is wrong
            ("--tray suppress", RunMode::Suppress, "--tray suppress"),
            ("--tray mute mute", RunMode::Suppress, "--tray mute mute"),
            ("mode mute", RunMode::Suppress, "mode mute"),
            ("", RunMode::Suppress, ""),
        ] {
            let mut args: Vec<String> = given.split_whitespace().map(str::to_string).collect();
            assert_eq!(first_mode(&mut args), mode, "{given}");
            assert_eq!(args.join(" "), left);
        }
    }

    fn two_alike() -> Sound {
        Sound {
            service: true,
            microphones: vec![
                Device {
                    also: Some("{old}".into()),
                    ..mic("{a}", "Microphone (Yeti)")
                },
                mic("{b}", "Headset (Jabra)"),
                mic("{c}", "Headset (Jabra)"),
            ],
            ..Sound::default()
        }
    }

    #[test]
    fn a_microphone_goes_by_its_id_or_its_name() {
        let sound = &two_alike();
        // A name it had before, and one that is gone.
        let known = &BTreeMap::from([
            ("{a}".to_string(), "Yeti".to_string()),
            ("{gone}".to_string(), "Webcam".to_string()),
        ]);
        let mics = Mics { sound, known };
        let id = |text| mics.find(text).unwrap();
        assert_eq!(id("{c}").as_deref(), Some("{c}"));
        assert_eq!(id("{C}").as_deref(), Some("{c}"));
        assert_eq!(id("{old}").as_deref(), Some("{a}"), "its id from before");
        assert_eq!(id("microphone (yeti)").as_deref(), Some("{a}"));
        assert_eq!(id("webcam").as_deref(), Some("{gone}"));
        assert_eq!(id("{gone}").as_deref(), Some("{gone}"));
        assert_eq!(id("default"), None);
        assert_eq!(id("Yeti"), None);
        assert_eq!(
            mics.find("Headset (Jabra)").unwrap_err(),
            "there are 2 microphones called Headset (Jabra); choose one by its id:\n  {b}\n  {c}"
        );
        assert_eq!(
            mics.name_in("attn_limit = 24 (saved for {a}; the defaults stay 100)"),
            "attn_limit = 24 (saved for Microphone (Yeti); the defaults stay 100)"
        );
        assert_eq!(mics.name_in("mic = {gone}"), "mic = Webcam");
    }

    #[test]
    fn devices_marks_the_chosen_one() {
        let s = two_alike();
        assert_eq!(
            devices(&s, Some("{old}"), false),
            "* Microphone (Yeti)\t{a}\n  Headset (Jabra)\t{b}\n  Headset (Jabra)\t{c}\n"
        );
        let v: serde_json::Value = serde_json::from_str(&devices(&s, Some("{b}"), true)).unwrap();
        assert_eq!(v[1]["name"], "{b}");
        assert_eq!(v[1]["description"], "Headset (Jabra)");
        assert_eq!(v[1]["selected"], true);
        assert_eq!(v[0]["selected"], false);
        let none = Sound::default();
        assert_eq!(devices(&none, None, false), "(no microphones found)\n");
        assert_eq!(devices(&none, None, true), "[]");
    }

    #[test]
    fn a_choice_that_is_not_there_gets_a_word() {
        let mut s = two_alike();
        assert_eq!(not_there(&s, "{b}"), None);
        assert_eq!(not_there(&s, "default"), None);
        let w = not_there(&s, "Webcam").unwrap();
        assert!(w.starts_with("warning: Webcam is not a microphone"), "{w}");
        s.service = false;
        assert_eq!(not_there(&s, "Webcam"), None, "nobody knows");
    }

    #[test]
    fn shortcuts_are_listed_with_their_actions() {
        let keys = BTreeMap::from([("toggle-mute".to_string(), "Ctrl+Alt+M".to_string())]);
        let all = "toggle-mute    Ctrl+Alt+M           Toggle mute\n\
             toggle-bypass  none                 Toggle bypass\n\
             push-to-talk   none                 Push to talk\n\
             push-to-mute   none                 Push to mute\n\
             (change one: hushmic shortcuts set ACTION KEYS, or none)\n";
        assert_eq!(shortcuts(&keys, None), all);

        let mut now = ShortcutsState {
            available: true,
            keys: ShortcutsState::unreported(),
            ..ShortcutsState::default()
        };
        assert_eq!(
            shortcuts(&keys, Some(&now)),
            all,
            "nobody said anything yet"
        );
        now.keys[0].keys = Keys::Text("Ctrl+Alt+M".into());
        assert_eq!(got(Action::ToggleMute, "Ctrl+Alt+M", &now), Some(true));
        assert_eq!(shortcuts(&keys, Some(&now)), all);
        now.keys[0].keys = Keys::Taken("Ctrl+Alt+M".into());
        let text = shortcuts(&keys, Some(&now));
        assert!(
            text.starts_with(
                "toggle-mute    Ctrl+Alt+M           Toggle mute (does nothing: another app \
                 has these keys)\n"
            ),
            "{text}"
        );
        assert_eq!(got(Action::ToggleBypass, "none", &now), None);
    }

    /// Windows' word on new keys comes a moment after they are saved.
    #[test]
    fn keys_that_another_program_has_get_a_word() {
        let state = |keys: Keys| {
            let mut s = ShortcutsState {
                available: true,
                keys: ShortcutsState::unreported(),
                ..ShortcutsState::default()
            };
            s.keys[0].keys = keys;
            s
        };
        // What it still says of the keys from before is nothing about these.
        let old = state(Keys::Text("Ctrl+Alt+N".into()));
        let after = |said: &str, last: ShortcutsState| {
            let mut told = vec![last, old.clone(), old.clone()];
            let warning = after_keys(said, || match told.len() {
                1 => told.first().cloned(),
                _ => told.pop(),
            });
            (warning, told.len())
        };
        let mine = "toggle-mute: Ctrl+Alt+M\n";
        let taken = state(Keys::Taken("Ctrl+Alt+M".into()));
        let (warning, left) = after(mine, taken.clone());
        assert!(warning.unwrap().starts_with("warning: another app has"));
        assert_eq!(left, 1, "it waited for the news");
        let got = state(Keys::Text("Ctrl+Alt+M".into()));
        assert_eq!(after(mine, got), (None, 1));
        assert_eq!(after("toggle-mute: no keys", taken), (None, 3), "no wait");
        // Nobody asks Windows for keys here, or HushMic is gone meanwhile.
        assert_eq!(after_keys(mine, || Some(ShortcutsState::default())), None);
        assert_eq!(after_keys(mine, || None), None);
        // Nothing is said for a whole second: no word either.
        assert_eq!(after_keys(mine, || Some(old.clone())), None);
    }

    #[test]
    fn a_setup_is_waited_for_and_says_how_it_ended() {
        let mut o = Outputs {
            usb: Installed::Yes {
                version: "0.9.8.1".into(),
            },
            setup: Setup::Running {
                job: Job::Install,
                output: Output::UsbMic,
            },
            ..Outputs::default()
        };
        let end = |job, o: &Outputs| setup_ended(job, Output::UsbMic, o);
        assert_eq!(end(Job::Install, &o), None);
        o.setup = Setup::None;
        let is = "the HushMic microphone's driver is installed, version 0.9.8.1";
        assert_eq!(end(Job::Install, &o), Some((0, is.into())));
        o.usb = Installed::No;
        let is = "the HushMic microphone's driver was removed";
        assert_eq!(end(Job::Remove, &o), Some((0, is.into())));
        o.usb = Installed::Restart;
        let is = "the HushMic microphone's driver is gone after a restart of Windows";
        assert_eq!(end(Job::Remove, &o), Some((0, is.into())));
        let is = "the HushMic microphone's driver works after a restart of Windows";
        assert_eq!(end(Job::Install, &o), Some((0, is.into())));
        for (job, there) in [
            (Job::Install, Installed::No),
            (
                Job::Remove,
                Installed::Yes {
                    version: "0.9.8.1".into(),
                },
            ),
        ] {
            o.usb = there;
            o.setup = Setup::Failed {
                job,
                output: Output::UsbMic,
                why: SetupFault::Declined,
            };
            let (code, said) = end(job, &o).unwrap();
            assert_eq!(code, 1);
            assert!(said.starts_with("hushmic: Windows asked for permission"));
        }
        // Of the other one, or of an earlier job: this one is done.
        for output in [Output::VbCable, Output::UsbMic] {
            o.setup = Setup::Failed {
                job: Job::Install,
                output,
                why: SetupFault::Failed,
            };
            assert_eq!(end(Job::Remove, &o).unwrap().0, 0);
        }
    }

    #[test]
    fn nobody_waits_for_ever_for_a_setup() {
        let says = |o: &Outputs| (0, serde_json::to_string(o).unwrap());
        let mut o = Outputs {
            cable: Installed::No,
            setup: Setup::Running {
                job: Job::Remove,
                output: Output::VbCable,
            },
            ..Outputs::default()
        };
        let runs = says(&o);
        o.setup = Setup::None;
        let hangs = (1, String::from(crate::control::NO_REPLY));
        let gone = (2, String::from(crate::control::NOT_RUNNING));
        let end = |silent, answers: Vec<(i32, String)>| {
            let mut answers = answers.into_iter();
            let ask = || answers.next().expect("asked too often");
            until_ended(Job::Remove, Output::VbCable, silent, ask)
        };
        // Busy with the new driver for a moment.
        let ended = end(SILENT, vec![runs.clone(), hangs.clone(), says(&o)]);
        assert_eq!(ended, (0, "VB-CABLE was removed".into()));
        let ended = end(Duration::ZERO, vec![runs.clone(), hangs.clone()]);
        assert_eq!(ended, hangs);
        let ended = end(SILENT, vec![runs, gone]);
        assert_eq!(ended, (1, "hushmic stopped during the setup".into()));
    }

    /// Every key and every command has its place, and nothing only Linux
    /// has is named.
    #[test]
    fn the_help_fits_this_system() {
        for word in [
            "PipeWire",
            "systemd",
            "service",
            "set_default",
            "inference",
            "journal",
            "D-Bus",
            "portal",
        ] {
            assert!(!USAGE.contains(word), "{word}");
        }
        assert!(USAGE.lines().all(|l| l.chars().count() <= 95));
        #[cfg(windows)]
        for k in crate::config_cli::listed().filter(|k| k.settable()) {
            let keys = USAGE.split("keys:").nth(1).unwrap();
            assert!(
                keys.split_whitespace().any(|w| w == k.name()),
                "{}",
                k.name()
            );
        }
    }
}
