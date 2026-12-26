// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What `hushmic --doctor` and "Copy diagnostics" say on Windows: all that
//! is needed to help somebody whose computer nobody else sees, and nothing
//! about the person: names of devices and of programs that record or play,
//! no folder with the user's name in it.
//!
//! [`collect`] asks Windows, the files and the running HushMic;
//! [`render`] only words it, in the frame `--doctor` has on Linux.

use super::faults::{helps, installed, name, stands};
use super::live::Sound;
use crate::appstate::{Keys, Phase};
use crate::control::WindowsStatus;
use crate::diagnostics::Inference;
use hushmic_live::proto::{Fault, Installed, Job, Output, Setup};

/// The oldest Windows HushMic is made for: 11, version 24H2.
const OLDEST_BUILD: u32 = 26100;

/// What is known about this computer and the HushMic on it.
#[derive(Default)]
pub struct Report {
    pub version: String,
    pub install: String,
    pub windows: Windows,
    pub processor: String,
    /// It has what the engine needs.
    pub processor_fits: bool,

    pub config_path: String,
    pub enabled: bool,
    pub preferred_mic: Option<String>,
    pub preferred_present: Option<bool>,
    /// As `status` says it (see [`crate::diagnostics::active_words`]).
    pub active_words: String,
    pub in_use: Option<String>,
    pub model: String,
    pub attn_limit: f32,
    pub noise_gate: Option<f32>,
    /// Whose saved settings those are; None: the defaults.
    pub profile: Option<String>,
    pub mic_profiles: usize,
    pub raw: bool,
    pub voice_hold: bool,
    pub output: Output,
    pub cable_shared: bool,
    /// Action and keys.
    pub shortcuts: Vec<(String, String)>,

    pub instance_running: bool,
    pub instance_version: Option<String>,
    /// What the running one says.
    pub running: Option<Running>,

    /// The look at the devices.
    pub sound: Sound,
    /// What denies the microphone, and where that is changed.
    pub denied: Option<String>,
    /// The name of the default microphone, HushMic's own too.
    pub default_mic: Option<String>,
    /// VB-CABLE is where Windows plays: in general, or only calls.
    pub cable_is_default_output: Option<&'static str>,
    /// The programs that record HushMic's microphone, and those that play
    /// into VB-CABLE beside HushMic. None: could not be asked.
    pub recorders: Option<Vec<String>>,
    pub players: Option<Vec<String>>,
    /// What a way out is installed from came with HushMic.
    pub cable_packaged: bool,
    pub usb_packaged: bool,

    /// What, where, is it there.
    pub assets: Vec<(&'static str, String, bool)>,
    pub worker_rt: Option<Result<String, String>>,
    pub engine_cost: Option<(String, f32)>,
    pub inference: Option<Vec<Inference>>,
    /// The newest crash note: its file, and the text if it is of the last
    /// days.
    pub crash: Option<(String, Option<String>)>,
    pub engine_log: Option<String>,
    pub app_log: Option<String>,
    pub driver_log: Option<String>,
    /// Folders whose names hold the user's, and what stands for them.
    pub folders: Vec<(String, &'static str)>,
}

#[derive(Default)]
pub struct Windows {
    pub build: u32,
    pub update: Option<u32>,
    /// "25H2".
    pub release: Option<String>,
    /// "Professional".
    pub edition: Option<String>,
}

/// From the running HushMic.
#[derive(Default)]
pub struct Running {
    pub mode: String,
    /// None: it does not say (another version of HushMic).
    pub status: Option<WindowsStatus>,
    /// The programs that record the microphone itself.
    pub direct: Vec<String>,
    pub setup: Setup,
}

/// The lines so far, and how many of them are bad.
#[derive(Default)]
struct Text {
    out: String,
    problems: usize,
    warnings: usize,
}

impl Text {
    fn fact(&mut self, s: impl AsRef<str>) {
        self.out += s.as_ref();
        self.out.push('\n');
    }

    /// What keeps HushMic from working. Counts for the exit code.
    fn problem(&mut self, s: impl AsRef<str>) {
        self.problems += 1;
        self.out += "!! ";
        self.fact(s);
    }

    /// Something to know that is no fault.
    fn warning(&mut self, s: impl AsRef<str>) {
        self.warnings += 1;
        self.out += "! ";
        self.fact(s);
    }

    fn judge(&mut self, bad: bool, s: impl AsRef<str>) {
        match bad {
            true => self.problem(s),
            false => self.fact(s),
        }
    }

    fn log(&mut self, what: &str, tail: &Option<String>) {
        let Some(tail) = tail else {
            return self.fact(format!("{what}: no log file yet"));
        };
        self.fact(format!("{what} (tail):"));
        for l in tail.lines() {
            self.fact(format!("  {l}"));
        }
    }
}

fn yes_no(b: bool) -> &'static str {
    if b {
        "yes"
    } else {
        "no"
    }
}

fn on_off(b: bool) -> &'static str {
    if b {
        "on"
    } else {
        "off"
    }
}

/// The report as text, and how many problems it names.
pub fn render(r: &Report) -> (String, usize) {
    let mut t = Text::default();
    t.fact("hushmic diagnostics");
    t.fact(format!("version: {}", r.version));
    t.fact(format!("install: {}", r.install));
    system(r, &mut t);
    settings(r, &mut t);
    instance(r, &mut t);
    devices(r, &mut t);
    engine(r, &mut t);
    crash(r, &mut t);
    t.log("sound process log", &r.engine_log);
    t.log("app log", &r.app_log);
    if r.driver_log.is_some() {
        t.log("driver setup log", &r.driver_log);
    }
    match t.warnings {
        0 => {}
        1 => t.fact("1 warning (marked !)"),
        n => t.fact(format!("{n} warnings (marked !)")),
    }
    match t.problems {
        0 => t.fact("no problems found"),
        n => t.fact(format!("{n} problem(s) found")),
    }
    (without_the_user(&t.out, &r.folders), t.problems)
}

fn system(r: &Report, t: &mut Text) {
    let w = &r.windows;
    if w.build == 0 {
        t.fact("windows: unknown");
    } else {
        // (The registry still calls Windows 11 "Windows 10".)
        let number = if w.build >= 22000 { 11 } else { 10 };
        let update = w.update.map_or(String::new(), |u| format!(".{u}"));
        let words = [&w.release, &w.edition].into_iter().flatten();
        let words: String = words.map(|s| format!(" {s}")).collect();
        let text = format!("windows: {number}{words} (build {}{update})", w.build);
        match w.build < OLDEST_BUILD {
            true => t.warning(format!(
                "{text}; HushMic is made for Windows 11 24H2 or later"
            )),
            false => t.fact(text),
        }
    }
    t.judge(
        !r.processor_fits,
        format!(
            "processor: {} (AVX2 and FMA, which the engine needs: {})",
            r.processor,
            yes_no(r.processor_fits)
        ),
    );
}

fn settings(r: &Report, t: &mut Text) {
    t.fact(format!("config: {}", r.config_path));
    t.fact(format!("  enabled: {}", r.enabled));
    let chosen = r.preferred_mic.as_deref();
    t.fact(format!(
        "  preferred mic: {}",
        chosen.unwrap_or("(system default)")
    ));
    t.fact(format!("  active mic: {}", r.active_words));
    if let (Some(false), Some(m)) = (r.preferred_present, chosen) {
        t.warning(format!(
            "the preferred mic {m} is not plugged in; HushMic uses {} until it is back",
            r.in_use.as_deref().unwrap_or("the system default")
        ));
    }
    t.fact(format!("  model: {}", r.model));
    t.fact(format!("  attenuation limit: {} dB", r.attn_limit));
    if let Some(db) = r.noise_gate {
        t.fact(format!("  noise gate: on, silent below {db} dBFS"));
    }
    t.fact(match &r.profile {
        Some(p) => format!("  settings: {p} profile"),
        None => "  settings: defaults".into(),
    });
    t.fact(format!("  per-mic profiles: {}", r.mic_profiles));
    t.fact(format!("  without Windows' effects: {}", on_off(r.raw)));
    t.fact(format!("  voice hold: {}", on_off(r.voice_hold)));
    let shared = match (r.output, r.cable_shared) {
        (Output::VbCable, true) => ", shared with other apps",
        (Output::VbCable, false) => ", for HushMic alone",
        _ => "",
    };
    t.fact(format!("  output: {}{shared}", r.output.as_str()));
    let keys: Vec<String> = (r.shortcuts.iter())
        .map(|(action, keys)| format!("{action} {keys}"))
        .collect();
    t.fact(match keys.is_empty() {
        true => "  shortcuts: none".into(),
        false => format!("  shortcuts: {}", keys.join(", ")),
    });
}

fn instance(r: &Report, t: &mut Text) {
    let other = (r.instance_version.as_deref()).filter(|v| r.instance_running && *v != r.version);
    match other {
        Some(v) => t.warning(format!(
            "instance running: yes, version {v} (this command is {}; quit HushMic and start it \
             again to finish the update)",
            r.version
        )),
        None => t.fact(format!("instance running: {}", yes_no(r.instance_running))),
    }
    let Some(run) = &r.running else {
        if r.instance_running {
            t.problem("  it does not answer");
        }
        return;
    };
    t.fact(format!("  mode: {}", run.mode));
    let Some(s) = &run.status else {
        return;
    };
    let word = match s.phase {
        Phase::Off => "off",
        Phase::Starting => "starting",
        Phase::Ready => "running",
        Phase::Reconnecting => "reconnecting",
        Phase::Down => "not working",
    };
    let why = s.problem.as_ref();
    let marked_below = s.fault.as_ref().is_some_and(|f| has_its_line(r, f));
    t.judge(
        s.phase == Phase::Down && !marked_below,
        format!(
            "  sound: {word}{}",
            why.map_or(String::new(), |w| format!(": {w}"))
        ),
    );
    match &s.stats {
        None => t.fact("  sound flows: no (it does while an app records HushMic)"),
        Some(st) => {
            let engine = hushmic_denoiser::LATENCY_SAMPLES as f32 / 48.0;
            t.fact(format!("  microphone runs with: {}", st.mic_format));
            let refused =
                !r.cable_shared && s.output == Output::VbCable && st.way_out.starts_with("shared");
            match refused {
                true => t.warning(format!(
                    "  way out: {}: VB-CABLE could not be had alone; a screen that is shared \
                     with sound then carries your voice too",
                    st.way_out
                )),
                false if st.way_out.is_empty() => {
                    t.fact("  way out: closed (only HushMic's own window listens)")
                }
                false => t.fact(format!("  way out: {}", st.way_out)),
            }
            t.fact(format!(
                "  delay: {:.0} ms (engine {engine:.0} ms, waiting {:.0} ms), and the devices' own",
                engine + st.queued_ms,
                st.queued_ms
            ));
            t.fact(format!("  clocks: {:.0} ppm apart", st.drift_ppm));
            t.fact(format!(
                "  since sound flows: {} gaps, {} lost pieces of the microphone's",
                st.gaps, st.lost
            ));
            match st.priority {
                true => t.fact("  thread priority: yes (MMCSS)"),
                false => t.warning(
                    "  thread priority: no (MMCSS refused it); under load the audio can drop out",
                ),
            }
        }
    }
    if !run.direct.is_empty() {
        t.fact(format!(
            "  record the microphone itself, past HushMic: {}",
            run.direct.join(", ")
        ));
    }
    if let Some(keys) = s.shortcuts.as_ref().filter(|_| !r.shortcuts.is_empty()) {
        if !keys.available {
            t.warning("  shortcuts: they do nothing, HushMic could not ask Windows for the keys");
        }
        for k in &keys.keys {
            if let Keys::Taken(text) = &k.keys {
                t.warning(format!(
                    "  {} does nothing: another app has {text}",
                    k.action.id()
                ));
            }
        }
    }
    match &run.setup {
        Setup::None => {}
        Setup::Running { job, output } => t.fact(match job {
            Job::Install => format!("  the setup of {} runs", output.as_str()),
            Job::Remove => format!("  {} is being removed", output.as_str()),
        }),
        Setup::Failed { job, output, why } => {
            let what = match job {
                Job::Install => format!("the setup of {} ended without it", output.as_str()),
                Job::Remove => format!("{} was not removed", output.as_str()),
            };
            let why = super::ways::failed(*job, *output, *why);
            t.warning(format!("  {what}: {why}"));
        }
    }
}

fn devices(r: &Report, t: &mut Text) {
    let s = &r.sound;
    match s.service {
        true => t.fact("sound service: answers"),
        false => t.problem("sound service: does not answer (Windows Audio)"),
    }
    match &r.denied {
        None => t.fact("microphone access: allowed"),
        Some(why) => t.problem(format!("microphone access: denied by {why}")),
    }
    if s.service {
        let mics: Vec<String> = (s.microphones.iter())
            .map(|m| {
                let kind = if m.is_virtual { ", virtual" } else { "" };
                match m.format.is_empty() && kind.is_empty() {
                    true => m.name.clone(),
                    false => format!("{} [{}{kind}]", m.name, m.format),
                }
            })
            .collect();
        match mics.is_empty() {
            true => t.warning("microphones: none is connected"),
            false => t.fact(format!("microphones: {} ({})", mics.len(), mics.join(", "))),
        }
        t.fact(format!(
            "default microphone: {}{}",
            r.default_mic.as_deref().unwrap_or("none"),
            match s.default_is_ours {
                true => " (HushMic's own; \"System default\" is the one from before)",
                false => "",
            }
        ));
    }
    for way in [Output::UsbMic, Output::VbCable] {
        way_out(r, way, t);
    }
    if let Some(who) = &r.recorders {
        let who = match who.is_empty() {
            true => "no app".into(),
            false => who.join(", "),
        };
        t.fact(format!("HushMic is recorded by: {who}"));
    }
}

/// What keeps the sound from working is marked as a problem in a line of its
/// own: one problem, not two.
fn has_its_line(r: &Report, fault: &Fault) -> bool {
    match fault {
        Fault::AudioService => !r.sound.service,
        Fault::MicDenied => r.denied.is_some(),
        Fault::Processor => !r.processor_fits,
        Fault::CableMissing | Fault::CableOld { .. } | Fault::UsbMissing | Fault::UsbRestart => {
            unusable(r, r.output)
        }
        _ => false,
    }
}

/// The way out HushMic is to use, and it cannot.
fn unusable(r: &Report, way: Output) -> bool {
    // Without its service Windows does not say how the cable stands.
    let there = installed(way, &r.sound);
    r.output == way && !matches!(there, Installed::Yes { .. } | Installed::Unknown)
}

fn way_out(r: &Report, way: Output, t: &mut Text) {
    let (s, there) = (&r.sound, installed(way, &r.sound));
    let bad = unusable(r, way);
    let help = helps(way, there).filter(|_| r.output == way);
    let help = help.map_or(String::new(), |h| format!(" ({h})"));
    t.judge(bad, format!("{} {}{help}", name(way), stands(way, there)));
    let (listed, packaged) = match way {
        Output::VbCable => (&s.cable_microphone, r.cable_packaged),
        Output::UsbMic => (&s.usb_microphone, r.usb_packaged),
    };
    if let Some(mic) = listed {
        t.fact(format!("  your apps list it as: {mic}"));
    }
    t.fact(format!(
        "  its setup came with HushMic: {}",
        yes_no(packaged)
    ));
    if way != Output::VbCable {
        return;
    }
    if let Some([play, record]) = &s.cable_formats {
        t.fact(format!("  CABLE Input runs with: {play}"));
        t.fact(format!("  CABLE Output runs with: {record}"));
    }
    if let Some(which) = r.cable_is_default_output {
        t.warning(format!(
            "  Windows plays {which} into VB-CABLE: you do not hear it, and it goes into your \
             calls (Settings > System > Sound: choose your speakers)"
        ));
    }
    if let Some(who) = r.players.as_ref().filter(|w| !w.is_empty()) {
        t.warning(format!(
            "  other apps play into it, and into your calls: {}",
            who.join(", ")
        ));
    }
}

fn engine(r: &Report, t: &mut Text) {
    match &r.worker_rt {
        Some(Ok(how)) => t.fact(format!("engine worker: realtime priority {how}")),
        Some(Err(why)) => t.warning(format!(
            "engine worker: no realtime priority ({why}); under load the audio can drop out"
        )),
        None => {}
    }
    if let Some((tier, cost)) = &r.engine_cost {
        t.fact(format!(
            "engine: {tier} (cost {cost:.2}: a hop of audio takes {:.0} % of its own length, \
             about that share of one CPU core while audio runs)",
            cost * 100.0
        ));
    }
    for i in r.inference.iter().flatten() {
        t.fact(format!("inference: {i}"));
    }
    t.fact("assets:");
    for (what, path, there) in &r.assets {
        let word = if *there { "ok" } else { "MISSING" };
        t.judge(!there, format!("  {what}: {path} ({word})"));
    }
}

fn crash(r: &Report, t: &mut Text) {
    match &r.crash {
        None => t.fact("crash notes: none"),
        Some((file, None)) => t.fact(format!("crash notes: the newest is {file}")),
        Some((file, Some(text))) => {
            t.warning(format!("crash notes: the newest is {file}"));
            for l in text.lines() {
                t.fact(format!("  {l}"));
            }
        }
    }
}

/// `text` without the user's name: it is in the names of folders, which are
/// in paths, also in the logs. What stands for a folder can be typed into
/// Windows' Explorer.
fn without_the_user(text: &str, folders: &[(String, &'static str)]) -> String {
    let mut text = text.to_string();
    for (folder, short) in folders {
        let folder = folder.trim_end_matches('\\');
        // As printed for people, and as printed by programs.
        for way in [
            folder.to_string(),
            folder.replace('\\', "\\\\"),
            folder.replace('\\', "/"),
        ] {
            text = replace(&text, &way, short);
        }
    }
    // Another spelling of it (`JOHNDO~1`), or another user.
    for users in [":\\Users\\", ":\\\\Users\\\\", ":/Users/"] {
        text = hide_after(&text, users);
    }
    text
}

/// Where `part` is in `text`, whatever the case of its letters.
fn find(text: &str, part: &str, from: usize) -> Option<usize> {
    let (text, part) = (text.as_bytes(), part.as_bytes());
    if part.is_empty() {
        return None;
    }
    (from..text.len().saturating_sub(part.len()) + 1)
        .find(|&i| (text.get(i..i + part.len())).is_some_and(|t| t.eq_ignore_ascii_case(part)))
}

/// The folder `what`, and not one whose name only begins like it: a second
/// folder of the same user is `Jo Doe.OFFICE`.
fn replace(text: &str, what: &str, by: &str) -> String {
    let goes_on = |c: char| c.is_alphanumeric() || "-_.".contains(c);
    let (mut out, mut from) = (String::new(), 0);
    while let Some(at) = find(text, what, from) {
        let end = at + what.len();
        out += &text[from..at];
        out += match text[end..].starts_with(goes_on) {
            true => &text[at..end],
            false => by,
        };
        from = end;
    }
    out + &text[from..]
}

/// The folder after each `users` becomes "…".
fn hide_after(text: &str, users: &str) -> String {
    let (mut out, mut from) = (String::new(), 0);
    while let Some(at) = find(text, users, from) {
        let start = at + users.len();
        let rest = &text[start..];
        let end = rest.find(['\\', '/', '"', '\'', '\n']);
        let end = end.unwrap_or(rest.len());
        out += &text[from..start];
        out += match rest[..end].eq_ignore_ascii_case("Public") {
            true => &rest[..end],
            false => "…",
        };
        from = start + end;
    }
    out + &text[from..]
}

#[cfg(windows)]
pub use ask::collect;

#[cfg(windows)]
mod ask {
    use super::*;
    use crate::config::Config;
    use crate::controller::{model_file, model_is_there, Paths, LIGHT_MODEL};
    use crate::diagnostics::{self, tail};
    use crate::win::known::Known;
    use crate::win::live::{has, known_in, log_in, test_sound, would_start_with};
    use crate::win::{crash, driver, log, logs, setup};
    use hushmic_live::ends::{kind, Facts, Kind, State};
    use hushmic_live::win::privacy::{self, Denied};
    use hushmic_live::win::sessions::Sessions;
    use hushmic_live::win::{devices, policy};
    use std::path::Path;
    use std::time::Duration;
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    };

    /// How long the running HushMic, or a device's sessions, may take.
    const LIMIT: Duration = Duration::from_secs(2);
    /// How long everything may take that Windows' sound is asked.
    const SOUND_LIMIT: Duration = Duration::from_secs(10);
    const LINES: usize = 40;
    /// A note older than that is of another day's trouble.
    const NEWS: Duration = Duration::from_secs(14 * 24 * 3600);

    /// Asks for everything there is to say. Never panics and never waits
    /// long: what does not answer is a fact as well.
    pub fn collect() -> Report {
        let cfg = Config::load();
        let paths = Paths::resolve();
        let state = crate::dirs::state();
        let output = cfg.output;
        let heard = heard_within(SOUND_LIMIT, move || hear(output));
        let facts = heard.facts;
        let sound = test_sound().unwrap_or_else(|| facts.sound());
        let known = Known::load(&known_in(&state));
        let answer = crate::control::ask_within(&["status", "--json"], LIMIT);
        let engine_log = std::fs::read(log_in(&state)).ok();
        let engine_log = engine_log.map(|b| String::from_utf8_lossy(&b).into_owned());

        let in_use = would_start_with(&cfg, &sound, known.last_default());
        let profile = cfg.profile_for(in_use.as_deref());
        let names = (answer.as_deref())
            .map(diagnostics::parse_mic_names)
            .unwrap_or_default();
        let name_of = |id: &str| {
            let there = sound.microphones.iter().find(|m| m.is(id));
            let there = there.map(|m| m.name.clone());
            let told = || names.iter().find(|(n, _)| n == id).map(|(_, d)| d.clone());
            let remembered = || known.names().get(id).cloned();
            (there.or_else(told).or_else(remembered)).unwrap_or_else(|| id.to_string())
        };
        let preferred_present = (cfg.mic.as_deref())
            .filter(|_| sound.service)
            .map(|m| has(&sound, m));
        let folder = std::env::current_exe().ok();
        let folder = folder.as_deref().and_then(Path::parent);
        let asset = |what, id: &str| {
            let there = model_is_there(&paths.model_dir, id);
            let file = model_file(&paths.model_dir, id);
            (what, file.display().to_string(), there)
        };
        let mut assets = vec![asset("model file", &profile.model)];
        if profile.model != LIGHT_MODEL {
            assets.push(asset("light model file", LIGHT_MODEL));
        }
        let mut shortcuts: Vec<(String, String)> = Vec::new();
        shortcuts.extend(cfg.shortcut_keys.clone());

        Report {
            version: env!("CARGO_PKG_VERSION").into(),
            install: install(folder),
            windows: windows(),
            processor: processor(),
            processor_fits: std::is_x86_feature_detected!("avx2")
                && std::is_x86_feature_detected!("fma"),
            config_path: Config::path().display().to_string(),
            enabled: cfg.enabled,
            preferred_mic: cfg.mic.as_deref().map(name_of),
            preferred_present,
            active_words: diagnostics::active_words(
                cfg.mic.as_deref(),
                in_use.as_deref(),
                preferred_present == Some(false),
                &name_of,
            ),
            in_use: in_use.as_deref().map(name_of),
            model: profile.model.clone(),
            attn_limit: profile.attn_limit,
            noise_gate: profile.gate_db(),
            profile: (profile.device.as_deref())
                .filter(|_| profile.saved)
                .map(name_of),
            mic_profiles: cfg.mic_prefs.len(),
            raw: profile.raw,
            voice_hold: cfg.voice_hold,
            output: cfg.output,
            cable_shared: cfg.cable_shared,
            shortcuts,
            instance_running: matches!(
                crate::lock::try_lock(&crate::lock::default_lock_path()),
                Ok(None)
            ),
            instance_version: answer.as_deref().and_then(diagnostics::instance_version_of),
            running: answer.as_deref().and_then(running),
            denied: privacy::denied().map(denied),
            default_mic: (facts.default.as_ref())
                .and_then(|d| facts.ends.iter().find(|e| e.id == *d))
                .map(|e| e.name.clone()),
            cable_is_default_output: heard.cable_is_default_output,
            recorders: heard.recorders,
            players: heard.players,
            cable_packaged: setup::package(Output::VbCable).is_some(),
            usb_packaged: setup::package(Output::UsbMic).is_some(),
            assets,
            worker_rt: (engine_log.as_deref()).and_then(diagnostics::worker_rt_from_log),
            engine_cost: (engine_log.as_deref()).and_then(diagnostics::engine_cost_from_log),
            inference: engine_log.as_deref().map(diagnostics::inference_from_log),
            crash: crash::newest(&logs()).map(|file| {
                let name = file.display().to_string();
                (name, crash_text(&file))
            }),
            engine_log: engine_log.as_deref().map(|t| tail(t, LINES)),
            app_log: log::tail(&logs(), LINES),
            driver_log: (driver::log_file())
                .and_then(|f| std::fs::read(f).ok())
                .map(|b| tail(&String::from_utf8_lossy(&b), LINES)),
            folders: folders(),
            sound,
        }
    }

    /// The note, if it is news, without the end of a long backtrace.
    fn crash_text(file: &Path) -> Option<String> {
        let age = file.metadata().ok()?.modified().ok()?.elapsed();
        if age.is_ok_and(|a| a > NEWS) {
            return None;
        }
        let text = String::from_utf8_lossy(&std::fs::read(file).ok()?).into_owned();
        Some(text.lines().take(LINES).collect::<Vec<_>>().join("\n"))
    }

    /// The setup puts its uninstaller beside the program; a copy that was
    /// unpacked has only the models there.
    fn install(folder: Option<&Path>) -> String {
        let Some(folder) = folder else {
            return "unknown".into();
        };
        let kind = match folder {
            f if f.join("uninstall.exe").is_file() => "installed",
            f if f.join("models").is_dir() => "not installed, a folder",
            _ => "development build",
        };
        format!("{kind} ({})", folder.display())
    }

    fn denied(by: Denied) -> String {
        let switch = |s: &str| format!("\"{s}\" (Settings > Privacy & security > Microphone)");
        match by {
            Denied::Policy => "a rule of the organisation this computer belongs to".into(),
            Denied::Computer => switch("Microphone access"),
            Denied::Apps => switch("Let apps access your microphone"),
            Denied::DesktopApps => switch("Let desktop apps access your microphone"),
            Denied::Program => switch("HushMic"),
        }
    }

    /// What Windows' sound service says.
    #[derive(Default)]
    struct Heard {
        facts: Facts,
        cable_is_default_output: Option<&'static str>,
        recorders: Option<Vec<String>>,
        players: Option<Vec<String>>,
    }

    fn hear(output: Output) -> Heard {
        let facts = devices::facts();
        Heard {
            cable_is_default_output: cable_is_default_output(&facts),
            recorders: end_of(&facts, output, true).and_then(|id| users(&id)),
            players: end_of(&facts, Output::VbCable, false).and_then(|id| users(&id)),
            facts,
        }
    }

    /// The service can stand still, and each question to it: then what is
    /// known without it.
    fn heard_within(limit: Duration, hear: impl FnOnce() -> Heard + Send + 'static) -> Heard {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(hear());
        });
        rx.recv_timeout(limit).unwrap_or_else(|_| Heard {
            facts: devices::facts_without_service(),
            ..Default::default()
        })
    }

    /// The end of a way out: the one programs record, or the one HushMic
    /// plays into.
    fn end_of(facts: &Facts, way: Output, records: bool) -> Option<String> {
        let mut ends = facts.ends.iter().filter(|e| e.state == State::Active);
        match (way, records) {
            // Its playing end: "CABLE Input", not the second one it has.
            (Output::VbCable, false) => hushmic_live::win::cable::find().map(|c| c.play),
            _ => ends
                .find(|e| e.records && kind(e) == Kind::Own(way))
                .map(|e| e.id.clone()),
        }
    }

    /// Who uses a device now, without HushMic itself.
    fn users(id: &str) -> Option<Vec<String>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let _watch = Sessions::watch(id, move |users| {
            let _ = tx.send(users);
        })
        .ok()?;
        let users = rx.recv_timeout(LIMIT).ok()?;
        let name = |u: hushmic_live::proto::User| match u.name {
            Some(name) => format!("{name} ({})", u.id),
            None => u.id,
        };
        Some(users.others.into_iter().map(name).collect())
    }

    fn cable_is_default_output(facts: &Facts) -> Option<&'static str> {
        let ours = |id: &Option<String>| {
            let end = facts.ends.iter().find(|e| Some(&e.id) == id.as_ref());
            end.is_some_and(|e| kind(e) == Kind::Own(Output::VbCable))
        };
        let [general, _, calls] = policy::defaults().ok()?.play;
        match (ours(&general), ours(&calls)) {
            (true, _) => Some("all sound"),
            (false, true) => Some("the sound of calls"),
            _ => None,
        }
    }

    fn running(status: &str) -> Option<Running> {
        let v: serde_json::Value = serde_json::from_str(status).ok()?;
        let direct = v["apps"]["direct"].as_array().cloned().unwrap_or_default();
        let name = |app: &serde_json::Value| {
            let word = |k: &str| app[k].as_str().map(str::to_string);
            word("name").or_else(|| word("id"))
        };
        let outputs = crate::control::ask_within(&["output", "--json"], LIMIT);
        let outputs = outputs.and_then(|o| serde_json::from_str::<serde_json::Value>(&o).ok());
        let setup = outputs.and_then(|o| serde_json::from_value(o["setup"].clone()).ok());
        Some(Running {
            mode: v["mode"].as_str().unwrap_or("unknown").into(),
            status: serde_json::from_value(v["windows"].clone()).ok(),
            direct: direct.iter().filter_map(name).collect(),
            setup: setup.unwrap_or_default(),
        })
    }

    // --- the computer --------------------------------------------------------

    fn windows() -> Windows {
        const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        Windows {
            build: text(KEY, "CurrentBuildNumber")
                .and_then(|b| b.parse().ok())
                .unwrap_or(0),
            update: number(KEY, "UBR"),
            release: text(KEY, "DisplayVersion"),
            edition: text(KEY, "EditionID"),
        }
    }

    fn processor() -> String {
        const KEY: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
        let name = text(KEY, "ProcessorNameString").unwrap_or_else(|| "unknown".into());
        let threads = std::thread::available_parallelism();
        match threads {
            Ok(n) => format!("{}, {n} threads", name.trim()),
            Err(_) => name.trim().into(),
        }
    }

    fn value(key: &str, name: &str, kind: u32, buffer: &mut [u8]) -> Option<usize> {
        let (key, name) = (crate::sys::wide(key), crate::sys::wide(name));
        let mut size = buffer.len() as u32;
        // SAFETY: texts with their ends, and a buffer with its size.
        let r = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                name.as_ptr(),
                kind,
                std::ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        (r == 0).then_some(size as usize)
    }

    fn text(key: &str, name: &str) -> Option<String> {
        let mut b = [0u8; 512];
        let n = value(key, name, RRF_RT_REG_SZ, &mut b)?;
        let (units, _) = b.get(..n)?.as_chunks::<2>();
        let units: Vec<u16> = units.iter().map(|u| u16::from_le_bytes(*u)).collect();
        let text = String::from_utf16_lossy(&units);
        let text = text.trim_end_matches('\0');
        (!text.is_empty()).then(|| text.to_string())
    }

    fn number(key: &str, name: &str) -> Option<u32> {
        let mut b = [0u8; 4];
        value(key, name, RRF_RT_REG_DWORD, &mut b)?;
        Some(u32::from_le_bytes(b))
    }

    /// The folders with the user's name in them, the inner ones first.
    fn folders() -> Vec<(String, &'static str)> {
        ["LOCALAPPDATA", "APPDATA", "USERPROFILE"]
            .into_iter()
            .zip(["%LOCALAPPDATA%", "%APPDATA%", "%USERPROFILE%"])
            .filter_map(|(var, short)| Some((std::env::var(var).ok()?, short)))
            .filter(|(folder, _)| folder.len() > 3)
            .collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// On whatever computer the tests run: it answers, names Windows
        /// and the processor, and no folder with the user's name.
        #[test]
        fn it_reports_on_this_computer() {
            let r = collect();
            assert!(r.windows.build >= 22000, "{}", r.windows.build);
            assert!(!r.processor.starts_with("unknown"), "{}", r.processor);
            let (text, _) = render(&r);
            assert!(text.starts_with("hushmic diagnostics\nversion: "), "{text}");
            assert!(text.contains("\nwindows: 11 "), "{text}");
            for (folder, _) in folders() {
                assert_eq!(find(&text, &folder, 0), None, "{folder}: {text}");
            }
        }

        #[test]
        fn a_sound_service_that_stands_still_is_a_fact_as_well() {
            let heard = heard_within(Duration::from_millis(1), || loop {
                std::thread::park();
            });
            assert!(!heard.facts.service);
            let known = devices::facts();
            assert_eq!(heard.facts.devices, known.devices);
            assert_eq!(heard.facts.usb, known.usb);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appstate::ShortcutsState;
    use hushmic_live::proto::{Device, SetupFault, Stats};

    /// A computer where all is well, and Zoom hears HushMic.
    fn healthy() -> Report {
        Report {
            version: "1.2.0".into(),
            install: r"installed (C:\Users\Jo Doe\AppData\Local\Programs\HushMic)".into(),
            windows: Windows {
                build: 26200,
                update: Some(8037),
                release: Some("25H2".into()),
                edition: Some("Professional".into()),
            },
            processor: "AMD Ryzen 7 5800X 8-Core Processor, 16 threads".into(),
            processor_fits: true,
            config_path: r"C:\Users\Jo Doe\AppData\Roaming\hushmic\config.toml".into(),
            enabled: true,
            active_words: "Podcaster (system default)".into(),
            in_use: Some("Podcaster".into()),
            output: Output::VbCable,
            model: "dpdfnet8_48khz_hr".into(),
            attn_limit: 100.0,
            shortcuts: vec![("toggle-mute".into(), "Ctrl+Alt+M".into())],
            instance_running: true,
            instance_version: Some("1.2.0".into()),
            running: Some(Running {
                mode: "suppress".into(),
                status: Some(WindowsStatus {
                    phase: Phase::Ready,
                    fault: None,
                    problem: None,
                    output: Output::VbCable,
                    microphone: Some("CABLE Output".into()),
                    stats: Some(Stats {
                        mic_format: "48000 Hz, 1 ch, 10 ms".into(),
                        way_out: "exclusive, 5 ms".into(),
                        queued_ms: 12.0,
                        drift_ppm: -31.0,
                        gaps: 0,
                        lost: 0,
                        priority: true,
                    }),
                    shortcuts: Some(ShortcutsState {
                        available: true,
                        keys: ShortcutsState::unreported(),
                        ..ShortcutsState::default()
                    }),
                }),
                ..Running::default()
            }),
            sound: Sound {
                service: true,
                allowed: true,
                microphones: vec![Device {
                    name: "Podcaster".into(),
                    format: "48000 Hz, 1 ch, 16 bit".into(),
                    ..Device::default()
                }],
                cable: Installed::Yes {
                    version: "3.5.2.0".into(),
                },
                usb: Installed::No,
                cable_microphone: Some("CABLE Output (VB-Audio Virtual Cable)".into()),
                cable_formats: Some(["48000 Hz, 2 ch".into(), "48000 Hz, 1 ch".into()]),
                ..Sound::default()
            },
            default_mic: Some("Podcaster".into()),
            recorders: Some(vec!["Zoom (zoom)".into()]),
            players: Some(vec![]),
            usb_packaged: true,
            assets: vec![("model file", r"C:\m\dpdfnet8.w7a8".into(), true)],
            engine_log: Some("[dpdfnet-ladspa] engine: quality (cost 0.30)\n".into()),
            app_log: Some("== HushMic 1.2.0 starts\n".into()),
            folders: vec![
                (r"C:\Users\Jo Doe\AppData\Local".into(), "%LOCALAPPDATA%"),
                (r"C:\Users\Jo Doe\AppData\Roaming".into(), "%APPDATA%"),
                (r"C:\Users\Jo Doe".into(), "%USERPROFILE%"),
            ],
            ..Report::default()
        }
    }

    #[track_caller]
    fn has_line(text: &str, line: &str) {
        assert!(
            text.lines().any(|l| l == line),
            "no line {line:?} in\n{text}"
        );
    }

    #[test]
    fn a_computer_where_all_is_well() {
        let (text, problems) = render(&healthy());
        assert_eq!(problems, 0, "{text}");
        assert!(text.starts_with("hushmic diagnostics\nversion: 1.2.0\n"));
        assert!(text.ends_with("\nno problems found\n") && !text.contains("warning"));
        for line in [
            "windows: 11 25H2 Professional (build 26200.8037)",
            "  active mic: Podcaster (system default)",
            "  output: vb-cable, for HushMic alone",
            "  shortcuts: toggle-mute Ctrl+Alt+M",
            "instance running: yes",
            "  mode: suppress",
            "  sound: running",
            "  microphone runs with: 48000 Hz, 1 ch, 10 ms",
            "  way out: exclusive, 5 ms",
            "  delay: 62 ms (engine 50 ms, waiting 12 ms), and the devices' own",
            "  clocks: -31 ppm apart",
            "  since sound flows: 0 gaps, 0 lost pieces of the microphone's",
            "  thread priority: yes (MMCSS)",
            "microphone access: allowed",
            "microphones: 1 (Podcaster [48000 Hz, 1 ch, 16 bit])",
            "VB-CABLE is installed, version 3.5.2.0",
            "  CABLE Input runs with: 48000 Hz, 2 ch",
            "the HushMic microphone's driver is not installed",
            "HushMic is recorded by: Zoom (zoom)",
            "crash notes: none",
            "sound process log (tail):",
            "  [dpdfnet-ladspa] engine: quality (cost 0.30)",
        ] {
            has_line(&text, line);
        }
    }

    #[test]
    fn the_users_name_is_nowhere() {
        let mut r = healthy();
        r.app_log = Some(
            r#"cannot open "C:\\Users\\Jo Doe\\AppData\\Local\\hushmic\\x": denied
c:\users\jo doe\Documents\a.wav
file C:/Users/Jo Doe/b.wav
C:\Users\JODOE~1\AppData\Local\Temp\x and C:\Users\Public\y
\\?\C:\Users\Jo Doe
C:\Users\Somebody
C:\Users\Jo Doe.OFFICE\c.wav"#
                .into(),
        );
        r.crash = Some((
            r"C:\Users\Jo Doe\AppData\Local\hushmic\state\logs\crash-1.txt".into(),
            None,
        ));
        let (text, _) = render(&r);
        has_line(
            &text,
            r"install: installed (%LOCALAPPDATA%\Programs\HushMic)",
        );
        has_line(&text, r"config: %APPDATA%\hushmic\config.toml");
        has_line(
            &text,
            r"crash notes: the newest is %LOCALAPPDATA%\hushmic\state\logs\crash-1.txt",
        );
        has_line(
            &text,
            r#"  cannot open "%LOCALAPPDATA%\\hushmic\\x": denied"#,
        );
        has_line(&text, r"  %USERPROFILE%\Documents\a.wav");
        has_line(&text, "  file %USERPROFILE%/b.wav");
        has_line(
            &text,
            r"  C:\Users\…\AppData\Local\Temp\x and C:\Users\Public\y",
        );
        has_line(&text, r"  \\?\%USERPROFILE%");
        has_line(&text, r"  C:\Users\…");
        has_line(&text, r"  C:\Users\…\c.wav");
        for name in ["Jo Doe", "jo doe", "JODOE", "Somebody"] {
            assert!(!text.contains(name), "{text}");
        }
    }

    #[test]
    fn what_keeps_it_from_working_is_a_problem() {
        let one = |change: &dyn Fn(&mut Report), line: &str| {
            let mut r = healthy();
            change(&mut r);
            let (text, problems) = render(&r);
            assert_eq!(problems, 1, "{text}");
            has_line(&text, line);
            assert!(text.ends_with("\n1 problem(s) found\n"), "{text}");
        };
        one(
            &|r| r.sound.cable = Installed::No,
            "!! VB-CABLE is not installed (hushmic output setup vb-cable)",
        );
        one(
            &|r| r.output = Output::UsbMic,
            "!! the HushMic microphone's driver is not installed (hushmic output setup usb-mic)",
        );
        one(
            &|r| r.denied = Some("\"Microphone access\"".into()),
            "!! microphone access: denied by \"Microphone access\"",
        );
        one(
            &|r| {
                r.sound = Sound {
                    cable: Installed::Unknown,
                    ..Sound::default()
                }
            },
            "!! sound service: does not answer (Windows Audio)",
        );
        one(
            &|r| r.processor_fits = false,
            "!! processor: AMD Ryzen 7 5800X 8-Core Processor, 16 threads (AVX2 and FMA, which \
             the engine needs: no)",
        );
        one(
            &|r| r.assets[0].2 = false,
            r"!!   model file: C:\m\dpdfnet8.w7a8 (MISSING)",
        );
        one(&|r| r.running = None, "!!   it does not answer");
        one(
            &|r| {
                let run = r.running.as_mut().unwrap();
                let s = run.status.as_mut().unwrap();
                s.phase = Phase::Down;
                s.fault = Some(Fault::CableBusy {
                    by: Some("Teams".into()),
                });
                s.problem = Some("Teams has taken VB-CABLE for itself".into());
                s.stats = None;
            },
            "!!   sound: not working: Teams has taken VB-CABLE for itself",
        );
        // Named once by the running HushMic and once by Windows: one problem.
        one(
            &|r| {
                r.sound.cable = Installed::No;
                let s = r.running.as_mut().unwrap().status.as_mut().unwrap();
                (s.phase, s.stats) = (Phase::Down, None);
                s.fault = Some(Fault::CableMissing);
                s.problem = Some("VB-CABLE is not installed".into());
            },
            "  sound: not working: VB-CABLE is not installed",
        );
        // Windows has it again, the running HushMic does not know that yet.
        one(
            &|r| {
                let s = r.running.as_mut().unwrap().status.as_mut().unwrap();
                (s.phase, s.stats) = (Phase::Down, None);
                s.fault = Some(Fault::CableMissing);
                s.problem = Some("VB-CABLE is not installed".into());
            },
            "!!   sound: not working: VB-CABLE is not installed",
        );
    }

    #[test]
    fn what_is_worth_knowing_is_a_warning() {
        let one = |change: &dyn Fn(&mut Report), line: &str| {
            let mut r = healthy();
            change(&mut r);
            let (text, problems) = render(&r);
            assert_eq!(problems, 0, "{text}");
            assert!(text.lines().any(|l| l.starts_with(line)), "{line}: {text}");
            assert!(text.ends_with("\n1 warning (marked !)\nno problems found\n"));
        };
        fn stats(r: &mut Report) -> &mut Stats {
            let run = r.running.as_mut().unwrap();
            run.status.as_mut().unwrap().stats.as_mut().unwrap()
        }
        one(
            &|r| stats(r).way_out = "shared, 30 ms".into(),
            "!   way out: shared, 30 ms: VB-CABLE could not be had alone",
        );
        one(&|r| stats(r).priority = false, "!   thread priority: no");
        one(
            &|r| r.cable_is_default_output = Some("all sound"),
            "!   Windows plays all sound into VB-CABLE",
        );
        one(
            &|r| r.players = Some(vec!["Spotify (Spotify.exe)".into()]),
            "!   other apps play into it, and into your calls: Spotify",
        );
        one(
            &|r| r.sound.microphones.clear(),
            "! microphones: none is connected",
        );
        one(
            &|r| r.instance_version = Some("1.1.9".into()),
            "! instance running: yes, version 1.1.9 (this command is 1.2.0",
        );
        one(
            &|r| r.windows.build = 22631,
            "! windows: 11 25H2 Professional (build 22631.8037); HushMic is made for",
        );
        one(
            &|r| {
                r.preferred_mic = Some("Headset".into());
                r.preferred_present = Some(false);
            },
            "! the preferred mic Headset is not plugged in; HushMic uses Podcaster",
        );
        one(
            &|r| r.crash = Some(("crash-1.txt".into(), Some("what: no sound left\n".into()))),
            "! crash notes: the newest is crash-1.txt",
        );
        one(
            &|r| {
                r.running.as_mut().unwrap().setup = Setup::Failed {
                    job: Job::Install,
                    output: Output::UsbMic,
                    why: SetupFault::Declined,
                }
            },
            "!   the setup of usb-mic ended without it: Windows asked for permission",
        );
        one(
            &|r| {
                r.running.as_mut().unwrap().setup = Setup::Failed {
                    job: Job::Remove,
                    output: Output::VbCable,
                    why: SetupFault::Failed,
                }
            },
            "!   vb-cable was not removed: the removal did not work; restart Windows",
        );
        fn keys(r: &mut Report) -> &mut ShortcutsState {
            let run = r.running.as_mut().unwrap();
            run.status.as_mut().unwrap().shortcuts.as_mut().unwrap()
        }
        one(
            &|r| keys(r).keys[0].keys = Keys::Taken("Ctrl+Alt+M".into()),
            "!   toggle-mute does nothing: another app has Ctrl+Alt+M",
        );
        one(
            &|r| keys(r).available = false,
            "!   shortcuts: they do nothing, HushMic could not ask Windows",
        );
        // Shared as the user chose it is a fact.
        let mut r = healthy();
        r.cable_shared = true;
        stats(&mut r).way_out = "shared, 30 ms".into();
        let (text, _) = render(&r);
        has_line(&text, "  way out: shared, 30 ms");
        has_line(&text, "  output: vb-cable, shared with other apps");
    }

    #[test]
    fn without_a_running_hushmic_it_says_what_it_can() {
        let mut r = healthy();
        (r.instance_running, r.instance_version, r.running) = (false, None, None);
        (r.engine_log, r.app_log, r.recorders) = (None, None, None);
        let (text, problems) = render(&r);
        assert_eq!(problems, 0, "{text}");
        has_line(&text, "instance running: no");
        has_line(&text, "sound process log: no log file yet");
        assert!(!text.contains("recorded by") && !text.contains("driver setup log"));
    }
}
