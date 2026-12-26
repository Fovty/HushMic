// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The microphone's backend on Windows, with the methods the main loop calls
//! on Linux' [`Controller`](crate::controller::Controller). It owns the
//! sound process ([`super::child`]), knows which microphone HushMic takes
//! and whose settings go with it, and tells the process all of it whenever
//! any of it changes. Nothing here waits for the process, but a start for
//! the end of the one before.
//!
//! What a start of the chain is on Linux is mostly a sentence here: another
//! microphone, model or way out changes in place, and the programs that
//! record HushMic keep it.

use super::child::{Child, Ending, Heard, News, Program};
use super::cli::Mics;
use super::faults;
use super::known::Known;
use crate::config::{ActiveProfile, Config};
use crate::controller::{
    model_file, model_is_there, restart_config, Applied, ChainDelta, Paths, RunMode, LIGHT_MODEL,
};
use crate::pipewire::Source;
use hushmic_live::proto::{self, Device, Fault, Installed, Output, Settings};
use hushmic_shm::meter::MeterReader;
use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long the sound process may take to answer an order. It answers on a
/// thread that never waits for a driver, so only a hung one takes longer.
const ANSWER: Duration = Duration::from_secs(5);
/// How long it may take to say its first word: a program that was just
/// installed is looked through by the virus scanner first.
const FIRST_WORD: Duration = Duration::from_secs(20);

pub use hushmic_live::ends::Sound;

/// The microphones as the main loop's lists have them on every system.
pub fn sources(sound: &Sound) -> Vec<Source> {
    let source = |m: &Device| Source {
        name: m.id.clone(),
        description: m.name.clone(),
    };
    sound.microphones.iter().map(source).collect()
}

/// The microphone that settings with this id mean, while it is there.
fn found<'a>(sound: &'a Sound, id: &str) -> Option<&'a Device> {
    sound.microphones.iter().find(|m| m.is(id))
}

pub fn has(sound: &Sound, id: &str) -> bool {
    found(sound, id).is_some()
}

/// What "System default" is now. When Windows' default is HushMic's own
/// microphone (programs then use it without being told to), it is the one
/// from before, `last`, else the first real one.
pub fn follow<'a>(sound: &'a Sound, last: Option<&str>) -> Option<&'a str> {
    let first_real = || sound.microphones.iter().find(|m| !m.is_virtual);
    let last = || found(sound, last?);
    sound
        .default
        .as_deref()
        .or_else(|| last().or_else(first_real).map(|m| m.id.as_str()))
}

/// The microphone a start would take with these settings: the chosen one
/// while it is there, else the system's default.
pub fn would_start_with(cfg: &Config, sound: &Sound, last: Option<&str>) -> Option<String> {
    let there = |m: &&str| !sound.service || has(sound, m);
    let chosen = cfg.mic.as_deref().filter(there);
    chosen.or_else(|| follow(sound, last)).map(str::to_string)
}

/// The same while HushMic does not run (`hushmic config`).
#[cfg(windows)]
pub fn offline_device(cfg: &Config) -> Option<String> {
    let known = Known::load(&known_in(&crate::dirs::state()));
    would_start_with(cfg, &look_now(), known.last_default())
}

/// What Windows has now, for a program that looks only once.
#[cfg(windows)]
pub fn look_now() -> Sound {
    test_sound().unwrap_or_else(hushmic_live::win::devices::look)
}

/// What a test says that Windows has. Always None in a release build.
pub fn test_sound() -> Option<Sound> {
    #[cfg(any(debug_assertions, feature = "test-seams"))]
    if let Some(file) = std::env::var_os(TEST_SOUND) {
        return Some(read_test_sound(Path::new(&file)).unwrap_or_default());
    }
    None
}

/// The tests of the whole program say in this file what Windows has: a
/// [`Sound`] as JSON. Never in a release build.
#[cfg(any(debug_assertions, feature = "test-seams"))]
pub const TEST_SOUND: &str = "HUSHMIC_TEST_SOUND";

/// None: it is not there, or half written.
#[cfg(any(debug_assertions, feature = "test-seams"))]
pub fn read_test_sound(file: &Path) -> Option<Sound> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

/// Windows gave a microphone an id that outlives its updates, and the
/// settings still hold the older one, or its name, written by hand: they get
/// the new one. True: they are to be saved.
pub fn renew_ids(cfg: &mut Config, sound: &Sound) -> bool {
    let mut renewed = false;
    for m in &sound.microphones {
        let Some(old) = m.also.as_ref().filter(|old| **old != m.id) else {
            continue;
        };
        if cfg.mic.as_ref() == Some(old) {
            cfg.mic = Some(m.id.clone());
            renewed = true;
        }
        if let Some(p) = cfg.mic_prefs.remove(old) {
            // Settings made under the new id are the newer ones.
            cfg.mic_prefs.entry(m.id.clone()).or_insert(p);
            renewed = true;
        }
    }
    let written = cfg.mic.as_deref().filter(|m| !has(sound, m));
    let known = &BTreeMap::new();
    if let Some(Ok(Some(id))) = written.map(|m| Mics { sound, known }.find(m)) {
        cfg.mic = Some(id);
        renewed = true;
    }
    renewed
}

/// What the main loop hears from the sound's side.
#[derive(Clone, Debug, PartialEq)]
pub enum Audio {
    /// What Windows has now.
    Sound(Box<Sound>),
    /// News of the sound process with this generation.
    Process(u64, News),
    /// The setup or the removal of a way out has ended.
    Setup(super::setup::Done),
    /// The time the keeper wanted to look again has come.
    Due,
    /// The computer slept, or the user came back to it: what was open may
    /// be gone, though nobody said so.
    Woke,
}

/// The microphone in use and whose settings go with it.
#[derive(Clone, Debug, PartialEq)]
struct Choice {
    /// The chosen microphone. None: what "System default" is.
    pinned: Option<String>,
    /// The microphone itself. None: there is none, or nobody knows yet.
    device: Option<String>,
    profile: ActiveProfile,
}

/// What a choice was made for: another pick is a new decision, a look at
/// the devices is not.
type Pick = (Option<String>, bool);

/// Where a backend keeps its files.
#[derive(Clone, Debug)]
pub struct Folders {
    /// The log, and what it remembers of the microphones.
    pub state: PathBuf,
    /// The engine's shared memory. None: there is no place for it, and so
    /// no level.
    pub meters: Option<PathBuf>,
}

impl Folders {
    fn own() -> Folders {
        Folders {
            state: crate::dirs::state(),
            meters: crate::meter::dir(),
        }
    }
}

/// The sound process' log in the state folder.
pub fn log_in(state: &Path) -> PathBuf {
    state.join("logs").join("live-engine.log")
}

/// What HushMic remembers of the microphones, there.
pub fn known_in(state: &Path) -> PathBuf {
    state.join("microphones.json")
}

pub struct Live {
    paths: Paths,
    folders: Folders,
    program: io::Result<Program>,
    tell: Arc<dyn Fn(Audio) + Send + Sync>,
    known: Known,
    sound: Option<Sound>,
    mode: RunMode,
    mic_fallback: bool,
    /// The driver of this way out is being taken away.
    away: Option<Output>,
    /// Our own window looks at the level.
    listen: bool,
    child: Option<Child>,
    ending: Option<Ending>,
    heard: Heard,
    /// What the running process was told last.
    told: Option<Settings>,
    choice: Option<(Pick, Choice)>,
    /// The settings last written to the log.
    logged: Option<ActiveProfile>,
    meter: Option<PathBuf>,
    reader: Option<MeterReader>,
    seen: HashMap<String, String>,
}

impl Live {
    pub fn new(paths: Paths) -> Live {
        Live::with(paths, Program::own(), Folders::own())
    }

    /// With another program for the sound process, and other folders.
    pub fn with(paths: Paths, program: io::Result<Program>, folders: Folders) -> Live {
        let known = Known::load(&known_in(&folders.state));
        Live {
            paths,
            folders,
            program,
            tell: Arc::new(|_| {}),
            seen: known
                .names()
                .iter()
                .map(|(id, name)| (id.clone(), name.clone()))
                .collect(),
            known,
            sound: None,
            mode: RunMode::default(),
            mic_fallback: false,
            away: None,
            listen: false,
            child: None,
            ending: None,
            heard: Heard::default(),
            told: None,
            choice: None,
            logged: None,
            meter: None,
            reader: None,
        }
    }

    /// Where the sound process' news go. Set once, before the first start.
    pub fn on_news(&mut self, tell: impl Fn(Audio) + Send + Sync + 'static) {
        self.tell = Arc::new(tell);
    }

    // --- what the loop asks ----------------------------------------------

    pub fn sound(&self) -> Option<&Sound> {
        self.sound.as_ref()
    }

    /// What the running process said last. Of one that has just ended, what
    /// may still be so ([`Live::ended`]).
    pub fn heard(&self) -> &Heard {
        &self.heard
    }

    pub fn chain_generation(&self) -> Option<u64> {
        self.child.as_ref().map(|c| c.generation)
    }

    pub fn is_running(&mut self) -> bool {
        self.child.as_ref().is_some_and(Child::is_running)
    }

    /// How long the present sound process has been running.
    pub fn ran(&self) -> Option<Duration> {
        self.child.as_ref().map(|c| c.started().elapsed())
    }

    /// The shared memory the running engine writes its levels into.
    pub fn meter_path(&self) -> Option<&Path> {
        self.meter.as_deref()
    }

    pub fn mode(&self) -> RunMode {
        self.mode
    }

    /// The chosen microphone, while it is the one in use.
    pub fn active_mic(&self) -> Option<&str> {
        self.running_choice()?.pinned.as_deref()
    }

    /// What "System default" is now, while it is what HushMic takes.
    pub fn in_use(&self) -> Option<&str> {
        let c = self.running_choice()?;
        c.device.as_deref().filter(|_| c.pinned.is_none())
    }

    pub fn active_profile(&self) -> Option<&ActiveProfile> {
        self.running_choice().map(|c| &c.profile)
    }

    pub fn active_model(&self) -> Option<&str> {
        self.active_profile().map(|p| p.model.as_str())
    }

    pub fn active_model_is_light(&self) -> bool {
        self.active_model() == Some(LIGHT_MODEL)
    }

    /// What "System default" is now, whatever HushMic takes.
    pub fn system_default(&self) -> Option<&str> {
        follow(self.sound.as_ref()?, self.known.last_default())
    }

    /// HushMic's USB microphone was plugged in on this computer before.
    pub fn usb_seen(&self) -> bool {
        self.known.usb_seen()
    }

    /// The microphone a start would take now.
    pub fn would_take(&self, cfg: &Config) -> Option<String> {
        self.choose(cfg).1.device
    }

    fn running_choice(&self) -> Option<&Choice> {
        self.child.as_ref()?;
        self.choice.as_ref().map(|(_, c)| c)
    }

    pub fn note_mics(&mut self, mics: &[Source]) {
        for m in mics {
            // The present name: a device can be renamed in Windows.
            if self.seen.get(&m.name) != Some(&m.description) {
                self.seen.insert(m.name.clone(), m.description.clone());
            }
        }
    }

    pub fn seen_mics(&self) -> &HashMap<String, String> {
        &self.seen
    }

    pub fn mic_name(&self, cfg: &Config, mics: &[Source], device: &str) -> Option<String> {
        crate::snapshot::mic_names(cfg, mics, &self.seen).remove(device)
    }

    /// The settings follow the microphone at once here.
    pub fn settle_in_use(&mut self, _cfg: &Config) -> bool {
        false
    }

    /// When the running process counts as hung, unless it answers before.
    pub fn hung_at(&self) -> Option<Instant> {
        let owes = self.child.as_ref()?.owes_since()?;
        let limit = if self.heard.spoke { ANSWER } else { FIRST_WORD };
        Some(owes + limit)
    }

    /// The computer slept, and the process with it: the time it has for an
    /// answer begins anew.
    pub fn woke(&mut self) {
        if let Some(child) = &mut self.child {
            child.woke();
        }
    }

    /// When the engine last took a piece of sound (`monotonic_ms`). None: it
    /// never did.
    pub fn last_sound(&mut self) -> Option<u64> {
        let path = self.meter.as_deref()?;
        if self.reader.as_ref().is_none_or(|r| !r.valid()) {
            self.reader = MeterReader::open(path).ok();
        }
        let last = self.reader.as_ref()?.last_publish_ms();
        (last > 0).then_some(last)
    }

    // --- what the loop decides -------------------------------------------

    pub fn set_mic_fallback(&mut self, on: bool) {
        self.mic_fallback = on;
    }

    pub fn end_mic_fallback(&mut self) -> bool {
        std::mem::take(&mut self.mic_fallback)
    }

    /// The driver of this way out is being taken away: until that is over
    /// (None) no sound process runs for it, whatever is changed meanwhile.
    pub fn keep_off(&mut self, way: Option<Output>) {
        self.away = way;
    }

    pub fn set_mode_state(&mut self, mode: RunMode) {
        self.mode = mode;
    }

    /// Tells a running process the mode. False: none runs.
    pub fn write_mode_live(&mut self) -> bool {
        let mode = proto_mode(self.mode);
        self.change(|s| s.mode = mode)
    }

    /// Our window looks at the level or records a mic check: the microphone
    /// runs, though no program records HushMic.
    pub fn listen(&mut self, on: bool) {
        self.listen = on;
        self.change(|s| s.listen = on);
    }

    fn change(&mut self, change: impl FnOnce(&mut Settings)) -> bool {
        let Some(mut s) = self.told.clone().filter(|_| self.is_running()) else {
            return false;
        };
        change(&mut s);
        self.send(s);
        true
    }

    /// Try again now what waits for its next try.
    pub fn retry(&mut self) {
        if let Some(c) = &mut self.child {
            c.retry();
        }
    }

    /// Does a running process still listen? ([`Live::hung_at`] says it.)
    pub fn ask(&mut self) {
        if let Some(c) = &mut self.child {
            c.ask();
        }
    }

    /// A new look at the devices. A process that runs hears what follows
    /// from it.
    pub fn look(&mut self, sound: Sound, cfg: &Config) {
        let first = self.sound.is_none();
        // While the service is gone nothing is known, and what was known
        // stays: a device is not unplugged because nobody can be asked.
        self.sound = Some(match self.sound.take() {
            Some(old) if !sound.service => Sound {
                service: false,
                ..old
            },
            _ => sound,
        });
        if let Some(s) = self.sound.as_ref().filter(|s| s.service) {
            self.known.note(cfg, s);
            let mics = sources(s);
            self.note_mics(&mics);
        }
        if first {
            // Made without knowing what is there.
            self.choice = None;
        }
        if self.is_running() {
            self.tell_all(cfg);
        }
    }

    /// The process with this generation said something. False: it is not the
    /// running one.
    pub fn hear(&mut self, generation: u64) -> bool {
        match &mut self.child {
            Some(c) if c.generation == generation => {
                self.heard = c.heard();
                true
            }
            _ => false,
        }
    }

    /// The process with this generation ended by itself. False: it is not
    /// the last one. What it had open and measured went with it; who records
    /// HushMic, and what is wrong, only the next one knows better.
    pub fn ended(&mut self, generation: u64) -> bool {
        if self.chain_generation() != Some(generation) {
            return false;
        }
        self.heard.mic = None;
        self.heard.shared = None;
        self.heard.stats = None;
        true
    }

    // --- start, stop, change ---------------------------------------------

    pub fn delta(&mut self, cfg: &Config) -> ChainDelta {
        if !self.is_running() || self.away == Some(cfg.output) {
            return ChainDelta::Restart;
        }
        let Some(told) = &self.told else {
            return ChainDelta::Restart;
        };
        let (_, choice) = self.choose(cfg);
        let want = self.settings(cfg, &choice);
        if want == *told {
            return ChainDelta::Unchanged;
        }
        // Another microphone or engine: whoever listens to it (a mic check)
        // has to begin again.
        let other = |s: &Settings| (s.mic.clone(), s.model.clone(), s.voice_hold, s.raw);
        if other(&want) != other(told) {
            return ChainDelta::Restart;
        }
        ChainDelta::Live {
            attn: (want.attn_db != told.attn_db).then_some(want.attn_db),
            gate: (want.gate_db != told.gate_db).then_some(want.gate_db),
        }
    }

    pub fn apply_settings(&mut self, cfg: &Config) -> io::Result<Applied> {
        match self.delta(cfg) {
            ChainDelta::Unchanged => {
                // "System default" may have become the same microphone,
                // chosen: that one is not to be left when the default moves.
                self.choice = Some(self.choose(cfg));
                Ok(Applied::Unchanged)
            }
            ChainDelta::Live { attn, gate } => {
                self.tell_all(cfg);
                if let Some(db) = attn {
                    eprintln!("[hushmic] strength set to {db} dB");
                }
                match gate {
                    Some(Some(db)) => eprintln!("[hushmic] noise gate set to {db} dBFS"),
                    Some(None) => eprintln!("[hushmic] noise gate off"),
                    None => {}
                }
                Ok(Applied::Live)
            }
            ChainDelta::Restart => {
                self.enable(cfg)?;
                Ok(Applied::Restarted)
            }
        }
    }

    /// HushMic is on: starts the sound process unless it runs, and tells it
    /// everything. The microphone is decided anew: a chosen one that is not
    /// there gives way to the system's default.
    pub fn enable(&mut self, cfg: &Config) -> io::Result<()> {
        if self.away == Some(cfg.output) {
            self.stop();
            return Ok(());
        }
        self.bring_up(cfg).map_err(|e| {
            let fault = Fault::Engine {
                detail: e.to_string(),
            };
            let words = faults::words(&fault, &Installed::Unknown);
            // There is no process that could say it.
            self.heard.fault = Some(fault);
            io::Error::new(e.kind(), words)
        })
    }

    fn bring_up(&mut self, cfg: &Config) -> io::Result<()> {
        self.choice = None;
        let (pick, choice) = self.choose(cfg);
        let model = &choice.profile.model;
        if !model_is_there(&self.paths.model_dir, model) {
            let e = io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "the model file {} is missing",
                    model_file(&self.paths.model_dir, model).display()
                ),
            );
            // The one that runs has another model: it is not what was asked
            // for.
            self.stop();
            return Err(e);
        }
        if let (None, Some(wanted), false) = (&choice.pinned, &cfg.mic, self.mic_fallback) {
            let name = self.seen.get(wanted).unwrap_or(wanted);
            eprintln!(
                "[hushmic] saved microphone '{name}' is not present; following the system default"
            );
        }
        self.choice = Some((pick, choice));
        if !self.is_running() {
            self.start()?;
        }
        self.tell_all(cfg);
        Ok(())
    }

    /// Ends a sound process that hangs, at once.
    pub fn kill(&mut self) {
        if let Some(c) = self.child.take() {
            c.kill();
        }
        self.stop();
    }

    pub fn disable(&mut self) -> io::Result<()> {
        self.stop();
        Ok(())
    }

    fn start(&mut self) -> io::Result<()> {
        // Two at once would find the cable taken, by each other.
        if let Some(e) = self.ending.take() {
            e.wait();
        }
        self.forget();
        let program = match &self.program {
            Ok(p) => p.clone(),
            Err(e) => return Err(io::Error::new(e.kind(), e.to_string())),
        };
        let generation = crate::diagnostics::new_engine_generation();
        let tell = self.tell.clone();
        let log = log_in(&self.folders.state);
        let child = Child::start(&program, log, generation, move |n| {
            tell(Audio::Process(generation, n))
        })
        .map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("could not start {}: {e}", program.exe.display()),
            )
        })?;
        let meters = self.folders.meters.as_deref();
        self.meter = meters
            .filter(|d| crate::meter::prepare_dir(d).is_ok())
            .map(|d| crate::meter::path_for(d, crate::diagnostics::Chain::Mic, generation));
        self.child = Some(child);
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(c) = self.child.take() {
            self.ending = Some(c.end());
        }
        // What it still says is nobody's.
        crate::diagnostics::new_engine_generation();
        self.forget();
        self.choice = None;
    }

    /// Everything that was the last process'.
    fn forget(&mut self) {
        self.child = None;
        self.heard = Heard::default();
        self.told = None;
        self.reader = None;
        if let Some(m) = self.meter.take() {
            crate::meter::remove(&m);
        }
    }

    /// Tells the process everything that follows from the settings and the
    /// devices.
    fn tell_all(&mut self, cfg: &Config) {
        let (pick, choice) = self.choose(cfg);
        let s = self.settings(cfg, &choice);
        self.log(cfg, &choice);
        self.choice = Some((pick, choice));
        self.send(s);
    }

    fn send(&mut self, s: Settings) {
        if self.told.as_ref() == Some(&s) {
            return;
        }
        if let Some(c) = &mut self.child {
            c.set(s.clone());
            // Another way out has no name yet.
            self.heard = c.heard();
            self.told = Some(s);
        }
    }

    /// The microphone for these settings. Whether the chosen one is there is
    /// asked when it is chosen and at a start; from then on
    /// [`crate::watchdog::Recovery`] says when to give it up.
    fn choose(&self, cfg: &Config) -> (Pick, Choice) {
        let pick = (cfg.mic.clone(), self.mic_fallback);
        let wanted = restart_config(cfg, self.mic_fallback).mic;
        let known = self.sound.as_ref().filter(|s| s.service);
        let pinned = match &self.choice {
            Some((p, c)) if *p == pick => c.pinned.clone(),
            _ => wanted.filter(|m| known.is_none_or(|s| has(s, m))),
        };
        let device = pinned
            .clone()
            .or_else(|| self.system_default().map(str::to_string));
        let profile = cfg.profile_for(device.as_deref());
        (
            pick,
            Choice {
                pinned,
                device,
                profile,
            },
        )
    }

    fn settings(&self, cfg: &Config, choice: &Choice) -> Settings {
        let p = &choice.profile;
        let file = |id: &str| self.paths.model_dir.join(format!("{id}.onnx"));
        let light = p.model != LIGHT_MODEL && model_is_there(&self.paths.model_dir, LIGHT_MODEL);
        Settings {
            mic: choice.device.clone(),
            raw: p.raw,
            output: cfg.output,
            cable_shared: cfg.cable_shared,
            mode: proto_mode(self.mode),
            listen: self.listen,
            attn_db: crate::pipewire::attn_sanitized(p.attn_limit),
            gate_db: p.gate_db(),
            voice_hold: cfg.voice_hold,
            model: file(&p.model),
            light: light.then(|| file(LIGHT_MODEL)),
            meter: self.meter.clone(),
        }
    }

    /// The settings in effect, once each time they are others.
    fn log(&mut self, cfg: &Config, choice: &Choice) {
        if self.logged.as_ref() == Some(&choice.profile) {
            return;
        }
        let mics = self.sound.as_ref().map(sources).unwrap_or_default();
        let name = choice
            .device
            .as_deref()
            .and_then(|d| self.mic_name(cfg, &mics, d));
        eprintln!(
            "[hushmic] settings: {}",
            choice.profile.describe(name.as_deref())
        );
        self.logged = Some(choice.profile.clone());
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.stop();
        // Waits: nothing of ours sounds once the app is gone.
        self.ending = None;
    }
}

fn proto_mode(m: RunMode) -> proto::Mode {
    match m {
        RunMode::Suppress => proto::Mode::Suppress,
        RunMode::Bypass => proto::Mode::Bypass,
        RunMode::Mute => proto::Mode::Mute,
    }
}

#[cfg(test)]
mod tests {
    use super::super::fake::{until, Fake};
    use super::*;
    use crate::config::MicPrefs;
    use std::sync::mpsc::{channel, Receiver};

    const HEAVY: &str = "dpdfnet8_48khz_hr";

    struct Rig {
        live: Live,
        // Its folder goes after the process that writes there.
        fake: Fake,
        news: Receiver<Audio>,
        cfg: Config,
    }

    impl Rig {
        fn new(name: &str, how: &str) -> Rig {
            let fake = Fake::new(name);
            let model_dir = fake.dir().join("models");
            std::fs::create_dir_all(&model_dir).unwrap();
            for id in [HEAVY, LIGHT_MODEL] {
                std::fs::write(model_file(&model_dir, id), b"").unwrap();
            }
            let program = Program {
                exe: std::env::current_exe().unwrap(),
                args: fake.args(how),
            };
            let paths = Paths {
                plugin_so: PathBuf::new(),
                model_dir,
                dylib: PathBuf::new(),
            };
            let folders = Folders {
                state: fake.dir().join("state"),
                meters: Some(fake.dir().join("run")),
            };
            let mut live = Live::with(paths, Ok(program), folders);
            let (tx, news) = channel();
            live.on_news(move |a| {
                let _ = tx.send(a);
            });
            Rig {
                fake,
                live,
                news,
                cfg: Config {
                    mic: None,
                    model: HEAVY.into(),
                    output: Output::VbCable,
                    ..Config::default()
                },
            }
        }

        fn look(&mut self, s: Sound) {
            self.live.look(s, &self.cfg);
        }

        fn enable(&mut self) {
            self.live.enable(&self.cfg).unwrap();
        }

        /// What the process does now, once it has heard it all.
        fn told(&mut self) -> Settings {
            let live = &mut self.live;
            until("it answers", || {
                let g = live.chain_generation().unwrap();
                live.hear(g);
                live.hung_at().is_none()
            });
            self.fake.last()
        }

        /// The present process ends.
        fn ended(&self) -> String {
            loop {
                if let Audio::Process(_, News::Ended(how)) = self
                    .news
                    .recv_timeout(Duration::from_secs(20))
                    .expect("it ends")
                {
                    return how;
                }
            }
        }
    }

    fn device(id: &str) -> Device {
        Device {
            id: id.into(),
            name: format!("{id}'s name"),
            ..Device::default()
        }
    }

    fn sound(mics: &[&str], default: &str) -> Sound {
        Sound {
            service: true,
            allowed: true,
            microphones: mics.iter().map(|id| device(id)).collect(),
            default: (!default.is_empty()).then(|| default.to_string()),
            ..Sound::default()
        }
    }

    fn prefs(attn_limit: f32) -> MicPrefs {
        MicPrefs {
            model: LIGHT_MODEL.into(),
            attn_limit,
            noise_gate: false,
            noise_gate_level: -50.0,
            raw: false,
        }
    }

    #[test]
    fn a_process_that_starts_is_told_everything() {
        let mut r = Rig::new("everything", "good");
        r.look(sound(&["usb", "array"], "array"));
        r.cfg.mic = Some("usb".into());
        r.cfg.attn_limit = 24.0;
        r.live.set_mode_state(RunMode::Suppress);
        r.enable();
        let s = r.told();
        assert_eq!(s.mic.as_deref(), Some("usb"));
        assert_eq!((s.mode, s.attn_db), (proto::Mode::Suppress, 24.0));
        assert!(s.model.ends_with(format!("{HEAVY}.onnx")), "{s:?}");
        assert!(s
            .light
            .is_some_and(|l| l.ends_with(format!("{LIGHT_MODEL}.onnx"))));
        assert_eq!(s.meter.as_deref(), r.live.meter_path());
        assert!(!s.listen);
        assert_eq!(r.live.active_mic(), Some("usb"));
        assert_eq!(r.live.in_use(), None);
        assert_eq!(r.live.active_model(), Some(HEAVY));
    }

    #[test]
    fn everything_changes_in_place() {
        let mut r = Rig::new("in-place", "good");
        r.look(sound(&["usb", "array"], "array"));
        r.enable();
        assert_eq!(r.told().mode, proto::Mode::Suppress);
        r.live.set_mode_state(RunMode::Bypass);
        assert!(r.live.write_mode_live());
        r.live.listen(true);
        let s = r.told();
        assert_eq!((s.mode, s.listen), (proto::Mode::Bypass, true));

        // The strength and the noise gate.
        assert_eq!(r.live.delta(&r.cfg), ChainDelta::Unchanged);
        r.cfg.attn_limit = 6.0;
        assert_eq!(r.live.apply_settings(&r.cfg).unwrap(), Applied::Live);
        assert_eq!(r.told().attn_db, 6.0);
        r.cfg.noise_gate = true;
        assert_eq!(r.live.apply_settings(&r.cfg).unwrap(), Applied::Live);
        assert_eq!(r.told().gate_db, Some(r.cfg.noise_gate_level));

        // What belongs to the engine and to the microphone's drivers.
        assert_eq!((s.raw, s.voice_hold), (false, false));
        r.cfg.voice_hold = true;
        r.cfg.raw = true;
        assert_eq!(r.live.apply_settings(&r.cfg).unwrap(), Applied::Restarted);
        let s = r.told();
        assert_eq!((s.raw, s.voice_hold), (true, true));

        // The way out, the cable's sharing: no other sound for a listener.
        r.cfg.output = proto::Output::UsbMic;
        r.cfg.cable_shared = true;
        assert!(matches!(r.live.delta(&r.cfg), ChainDelta::Live { .. }));
        r.live.apply_settings(&r.cfg).unwrap();
        let s = r.told();
        assert_eq!((s.output, s.cable_shared), (r.cfg.output, true));

        // Another microphone or engine begins anew for whoever listens.
        r.cfg.model = LIGHT_MODEL.into();
        assert_eq!(r.live.apply_settings(&r.cfg).unwrap(), Applied::Restarted);
        let s = r.told();
        assert!(s.model.ends_with(format!("{LIGHT_MODEL}.onnx")) && s.light.is_none());
        r.cfg.mic = Some("usb".into());
        assert_eq!(r.live.apply_settings(&r.cfg).unwrap(), Applied::Restarted);
        let s = r.told();
        assert_eq!(s.mic.as_deref(), Some("usb"));
        // Nothing of what was said before is lost.
        assert_eq!((s.mode, s.listen), (proto::Mode::Bypass, true));
        assert_eq!(r.fake.starts(), 1, "and all that was one process");
    }

    #[test]
    fn system_default_follows_windows_with_the_settings_of_each_microphone() {
        let mut r = Rig::new("follows", "good");
        r.cfg.mic_prefs.insert("usb".into(), prefs(12.0));
        // Nobody has looked yet: the process waits without a microphone.
        r.enable();
        assert_eq!(r.told().mic, None);
        r.look(sound(&["usb", "array"], "array"));
        let s = r.told();
        assert_eq!((s.mic.as_deref(), s.attn_db), (Some("array"), 100.0));
        assert_eq!(r.live.in_use(), Some("array"));
        r.look(sound(&["usb", "array"], "usb"));
        let s = r.told();
        assert_eq!((s.mic.as_deref(), s.attn_db), (Some("usb"), 12.0));
        assert_eq!(r.live.active_model(), Some(LIGHT_MODEL));

        // HushMic's own microphone became the default: the one from before.
        let ours = Sound {
            default_is_ours: true,
            ..sound(&["array", "usb"], "")
        };
        r.look(ours.clone());
        assert_eq!(r.told().mic.as_deref(), Some("usb"));
        // That one is unplugged: the first that is no other program's.
        let mut left = Sound {
            default_is_ours: true,
            ..sound(&["virtual", "array"], "")
        };
        left.microphones[0].is_virtual = true;
        r.look(left);
        assert_eq!(r.told().mic.as_deref(), Some("array"));

        // The service is away: what was there still counts.
        r.look(Sound::default());
        assert_eq!(r.live.in_use(), Some("array"));
        assert!(!r.live.sound().unwrap().service);
        // Nothing left.
        r.look(sound(&[], ""));
        assert_eq!(r.told().mic, None);

        // The next run knows the last real default. (It is written on a
        // thread of its own.)
        let file = r.fake.dir().join("state").join("microphones.json");
        until("it is written", || {
            Known::load(&file).last_default() == Some("usb")
        });
        assert_eq!(follow(&ours, Some("usb")), Some("usb"));
    }

    #[test]
    fn a_chosen_microphone_that_is_missing_gives_way_only_when_it_is_decided() {
        let mut r = Rig::new("missing", "good");
        r.cfg.mic = Some("usb".into());
        r.look(sound(&["array"], "array"));
        r.enable();
        assert_eq!(r.told().mic.as_deref(), Some("array"));
        assert_eq!(r.live.active_mic(), None);
        // It is back; that alone changes nothing.
        r.look(sound(&["array", "usb"], "array"));
        assert_eq!(r.told().mic.as_deref(), Some("array"));
        r.enable();
        assert_eq!(r.told().mic.as_deref(), Some("usb"));
        // It is gone; nor does that.
        r.look(sound(&["array"], "array"));
        assert_eq!(r.told().mic.as_deref(), Some("usb"));
        r.live.set_mic_fallback(true);
        r.enable();
        assert_eq!(r.told().mic.as_deref(), Some("array"));
        // Also when it is back meanwhile: the fallback was decided.
        r.look(sound(&["array", "usb"], "array"));
        r.enable();
        assert_eq!(r.live.active_mic(), None);
        assert!(r.live.end_mic_fallback());
        r.enable();
        assert_eq!(r.live.active_mic(), Some("usb"));
        // The name is known without the device.
        r.look(sound(&["array"], "array"));
        assert_eq!(
            r.live.mic_name(&r.cfg, &[], "usb").as_deref(),
            Some("usb's name")
        );
    }

    /// The user chooses the microphone that is the system default anyway:
    /// nothing changes for the process, but from now on it is the chosen
    /// one.
    #[test]
    fn the_default_microphone_can_be_chosen() {
        let mut r = Rig::new("chosen", "good");
        r.look(sound(&["usb", "array"], "usb"));
        r.enable();
        assert_eq!(r.live.in_use(), Some("usb"));
        r.cfg.mic = Some("usb".into());
        assert_eq!(r.live.apply_settings(&r.cfg).unwrap(), Applied::Unchanged);
        assert_eq!(r.live.active_mic(), Some("usb"));
        r.look(sound(&["usb", "array"], "array"));
        assert_eq!(r.told().mic.as_deref(), Some("usb"));
        r.cfg.mic = None;
        r.live.apply_settings(&r.cfg).unwrap();
        assert_eq!(r.live.in_use(), Some("array"));
    }

    #[test]
    fn after_a_crash_the_next_one_is_told_all_of_it_again() {
        let mut r = Rig::new("again", "crash");
        r.look(sound(&["array"], "array"));
        r.live.set_mode_state(RunMode::Suppress);
        r.live.listen(true);
        r.enable();
        let before = r.told();
        assert!(before.listen, "asked for before it was there");
        let generation = r.live.chain_generation().unwrap();
        let meter = r.live.meter_path().unwrap().to_path_buf();
        r.live.retry();
        assert_eq!(r.ended(), "exit code 101");
        assert!(!r.live.is_running());
        assert!(!r.live.ended(generation + 1), "another one");
        assert!(r.live.ended(generation));
        assert!(!r.live.write_mode_live(), "nobody is there to hear it");
        r.enable();
        assert_ne!(r.live.chain_generation(), Some(generation));
        assert_ne!(r.live.meter_path(), Some(&*meter));
        let after = r.told();
        assert_eq!(
            after,
            Settings {
                meter: after.meter.clone(),
                ..before
            }
        );
        // The dead one's news are nobody's.
        assert!(!r.live.hear(generation));
        assert_eq!(r.fake.starts(), 2);
    }

    /// What it measured is not true of one that is gone; what is wrong and
    /// who records HushMic may be.
    #[test]
    fn what_an_ended_process_had_open_goes_with_it() {
        let mut r = Rig::new("numbers", "crash");
        r.look(sound(&["array"], "array"));
        r.enable();
        r.told();
        let stats = proto::Stats {
            mic_format: "48000 Hz, 1 ch, 16 bit".into(),
            ..proto::Stats::default()
        };
        let user = proto::User {
            pid: 4,
            id: "zoom".into(),
            name: None,
        };
        let busy = Fault::CableBusy { by: None };
        for e in [
            proto::Event::Mic {
                open: Some("array".into()),
            },
            proto::Event::Shared {
                why: Some(proto::Shared::Refused),
            },
            proto::Event::Using { by: vec![user] },
            proto::Event::Stats(stats),
            proto::Event::Fault {
                fault: Some(busy.clone()),
            },
        ] {
            r.fake.say(&e);
        }
        let generation = r.live.chain_generation().unwrap();
        let live = &mut r.live;
        until("it said all that", || {
            live.hear(generation);
            live.heard().fault.is_some()
        });
        let said = live.heard().clone();
        assert!(said.mic.is_some() && said.stats.is_some() && said.shared.is_some());
        live.retry();
        r.ended();
        assert!(r.live.ended(generation));
        let left = r.live.heard();
        assert_eq!(
            (&left.mic, &left.stats, &left.shared),
            (&None, &None, &None)
        );
        assert_eq!((&left.using, &left.fault), (&said.using, &Some(busy)));
    }

    #[test]
    fn off_ends_it_and_waits_for_nobody() {
        let mut r = Rig::new("off", "stubborn");
        r.look(sound(&["array"], "array"));
        r.enable();
        until("it runs", || !r.fake.told().is_empty());
        let first = r.live.chain_generation();
        let begun = Instant::now();
        r.live.disable().unwrap();
        assert!(begun.elapsed() < Duration::from_millis(300));
        assert!(!r.live.is_running() && r.live.chain_generation().is_none());
        assert_eq!(r.live.meter_path(), None);
        assert_eq!(*r.live.heard(), Heard::default());
        // On again: only once the other one is gone. (Two of them would
        // keep each other from the cable.)
        r.enable();
        assert!(begun.elapsed() >= Duration::from_millis(500), "too early");
        assert_ne!(r.live.chain_generation(), first);
        assert_eq!(r.ended(), "ended by HushMic");
        assert_eq!(r.told().mic.as_deref(), Some("array"));
    }

    #[test]
    fn a_model_that_is_missing_is_said_with_its_file() {
        let mut r = Rig::new("no-model", "good");
        r.look(sound(&["array"], "array"));
        r.enable();
        r.told();
        r.cfg.model = "dpdfnet9_48khz_hr".into();
        let e = r.live.apply_settings(&r.cfg).unwrap_err().to_string();
        let file = model_file(&r.live.paths.model_dir, &r.cfg.model);
        assert!(e.contains(&*file.to_string_lossy()), "{e}");
        assert!(e.contains("installing HushMic again may help"), "{e}");
        assert!(!r.live.is_running());
        // Nobody else could say it: there is no process.
        let fault = |live: &Live| match &live.heard().fault {
            Some(Fault::Engine { detail }) => detail.clone(),
            other => panic!("{other:?}"),
        };
        assert!(e.contains(&fault(&r.live)));
        let program = std::mem::replace(&mut r.live.program, Err(io::Error::other("no program")));
        r.cfg.model = HEAVY.into();
        assert!(r.live.enable(&r.cfg).is_err());
        assert_eq!(fault(&r.live), "no program");
        // It is over with the next one, and when HushMic is turned off.
        r.live.program = program;
        r.enable();
        assert_eq!(r.live.heard().fault, None);
        r.cfg.model = "dpdfnet9_48khz_hr".into();
        assert!(r.live.enable(&r.cfg).is_err());
        r.live.disable().unwrap();
        assert_eq!(r.live.heard().fault, None);
    }

    /// Windows takes no driver away from under a program that plays into it.
    #[test]
    fn no_process_runs_for_a_way_out_that_is_taken_away() {
        let mut r = Rig::new("away", "good");
        r.look(sound(&["array"], "array"));
        r.enable();
        r.told();
        r.live.disable().unwrap();
        r.live.keep_off(Some(Output::VbCable));
        r.cfg.attn_limit = 6.0;
        r.live.apply_settings(&r.cfg).unwrap();
        r.enable();
        assert!(!r.live.is_running());
        // The other one may be used, until the user chooses this one again.
        r.cfg.output = Output::UsbMic;
        r.live.apply_settings(&r.cfg).unwrap();
        assert_eq!(r.told().output, Output::UsbMic);
        r.cfg.output = Output::VbCable;
        r.live.apply_settings(&r.cfg).unwrap();
        assert!(!r.live.is_running());
        assert_eq!(r.fake.last().output, Output::UsbMic, "it never heard of it");
        r.live.keep_off(None);
        r.enable();
        assert_eq!(r.told().output, Output::VbCable);
    }

    #[test]
    fn one_that_does_not_answer_counts_as_hung_after_a_while() {
        let mut r = Rig::new("hung", "deaf");
        r.look(sound(&["array"], "array"));
        r.enable();
        let started = r.live.hung_at().unwrap();
        assert!(started > Instant::now() + FIRST_WORD - Duration::from_secs(5));
        let live = &mut r.live;
        until("it speaks", || {
            let g = live.chain_generation().unwrap();
            live.hear(g);
            live.heard().spoke
        });
        // Its first settings are what it does not answer.
        let hung = live.hung_at().unwrap();
        assert!(hung <= Instant::now() + ANSWER);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(live.hung_at(), Some(hung));
        live.woke();
        assert!(live.hung_at().unwrap() >= hung + Duration::from_millis(20));
        live.kill();
        assert!(!live.is_running() && live.hung_at().is_none());
    }

    #[test]
    fn settings_get_the_id_that_lasts() {
        let mut s = sound(&["lasting", "array"], "array");
        s.microphones[0].also = Some("old".into());
        let mut cfg = Config {
            mic: Some("old".into()),
            ..Config::default()
        };
        cfg.mic_prefs.insert("old".into(), prefs(6.0));
        cfg.mic_prefs.insert("array".into(), prefs(9.0));
        assert!(has(&s, "old") && has(&s, "lasting") && !has(&s, "older"));
        assert!(renew_ids(&mut cfg, &s));
        assert_eq!(cfg.mic.as_deref(), Some("lasting"));
        assert_eq!(cfg.mic_prefs["lasting"].attn_limit, 6.0);
        assert_eq!(cfg.mic_prefs.len(), 2);
        assert!(!renew_ids(&mut cfg, &s), "once");
        // What was made under the new one is newer.
        cfg.mic_prefs.insert("old".into(), prefs(1.0));
        assert!(renew_ids(&mut cfg, &s));
        assert_eq!(cfg.mic_prefs["lasting"].attn_limit, 6.0);
        // Written by hand, as Windows' settings and its Device Manager have
        // it. One that is not there stays as it is.
        let named = s.microphones[1].name.clone();
        for (written, id) in [
            (named.as_str(), "array"),
            ("ARRAY", "array"),
            ("gone", "gone"),
        ] {
            cfg.mic = Some(written.into());
            assert_eq!(renew_ids(&mut cfg, &s), written != id, "{written}");
            assert_eq!(cfg.mic.as_deref(), Some(id));
        }
    }
}
