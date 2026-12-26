// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Windows' side of the main loop: the looks at the sound devices, the news
//! of the sound process, and the doing of what the [`Keeper`] decides about
//! them. The loop calls [`Side::turn`] once a turn, before it shows anybody
//! its state.
//!
//! [`Keeper`]: hushmic::win::keeper::Keeper

use super::{compute_status, invalidate_mic_consumers, settings_device, Event, Watched};
use hushmic::appstate::{AppState, Mode, Phase, StartReason};
use hushmic::config::{ActiveProfile, Config, Saver};
use hushmic::diagnostics::engine_generation;
use hushmic::mictest::{self, Blocked};
use hushmic::notify::{self, FailureGate, Problem, Slot};
use hushmic::pipewire::Source;
use hushmic::shortcuts::Action;
use hushmic::tray::{HushMicTray, TrayStatus};
use hushmic::traylink::TrayLink;
use hushmic::win::alarm::Alarm;
use hushmic::win::child::News;
use hushmic::win::keeper::{Beat, Loop, Tell};
use hushmic::win::live::{self, renew_ids, sources, Audio, Live, Sound};
use hushmic::win::moved::{give_back, Moved};
use hushmic::win::setup::{self, Done, Job, Means, Plan};
use hushmic::win::shell::{self, Moment};
use hushmic::win::{cli, faults, shortcuts};
use hushmic::{control, tr};
use hushmic_live::proto::{Installed, Output, Outputs, SetupFault};
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// How long the start waits for the first look at the devices. It takes some
/// 10 ms; at sign-in the sound service may still be starting, and the look
/// comes later then, as an event.
const FIRST_LOOK: Duration = Duration::from_secs(1);
/// How long `refresh` waits for a look.
const REFRESH_LIMIT: Duration = Duration::from_secs(2);

pub struct Side {
    tx: mpsc::Sender<Event>,
    devices: Devices,
    first: mpsc::Receiver<Sound>,
    alarm: Alarm,
    /// What the next turn is for.
    beat: Beat,
    /// Who asked for a look, and until when each waits for it.
    asked: Vec<(mpsc::Sender<String>, Instant)>,
    /// What the tray shows (None: not known, or nothing yet).
    shown: Option<(TrayStatus, ActiveProfile)>,
}

impl Side {
    pub fn start(tx: &mpsc::Sender<Event>, b: &mut Live) -> Side {
        let theirs = tx.clone();
        b.on_news(move |a| {
            let _ = theirs.send(Event::Audio(a));
        });
        let (first, seen) = mpsc::sync_channel(1);
        let theirs = tx.clone();
        let devices = Devices::follow(b.usb_seen(), move |sound: Sound| {
            // Full after the first one; the loop hears them all.
            let _ = first.try_send(sound.clone());
            let _ = theirs.send(Event::Audio(Audio::Sound(Box::new(sound))));
        });
        let theirs = tx.clone();
        let woke = shell::on_moment(move |m| {
            if m == Moment::Wake {
                let _ = theirs.send(Event::Audio(Audio::Woke));
            }
        });
        if let Err(e) = woke {
            eprintln!("[hushmic] nobody tells when the computer wakes up: {e}");
        }
        let theirs = tx.clone();
        let alarm = Alarm::start(move || {
            let _ = theirs.send(Event::Audio(Audio::Due));
        });
        Side {
            tx: tx.clone(),
            devices,
            first: seen,
            alarm,
            beat: Beat::Other,
            asked: Vec::new(),
            shown: None,
        }
    }

    /// What is there when HushMic starts: with it the first start takes the
    /// right microphone, and the window's first frame has the list.
    pub fn first_look(&mut self, b: &mut Live, cfg: &mut Config, saver: &Saver) -> Vec<Source> {
        match self.first.recv_timeout(FIRST_LOOK) {
            Ok(sound) => look(sound, b, cfg, saver),
            Err(_) => Vec::new(),
        }
    }

    /// Something of the sound's side happened. The microphones, after a new
    /// look at the devices.
    pub fn hear(
        &mut self,
        word: Audio,
        b: &mut Live,
        cfg: &mut Config,
        saver: &Saver,
        w: &mut Watched,
    ) -> Option<Vec<Source>> {
        match word {
            Audio::Sound(sound) => {
                let answers = sound.service;
                let mics = look(*sound, b, cfg, saver);
                let reply = if answers {
                    control::encode_ok("refreshed")
                } else {
                    control::encode_err("Windows' sound service does not answer")
                };
                for (asked, _) in self.asked.drain(..) {
                    let _ = asked.send(reply.clone());
                }
                return Some(mics);
            }
            Audio::Process(generation, News::Said) => {
                b.hear(generation);
            }
            Audio::Process(generation, News::Ended(how)) => {
                if b.ended(generation) {
                    eprintln!("[hushmic] the sound process ended ({how})");
                    w.lifecycle.failed(
                        &format!("the sound process ended ({how})"),
                        engine_generation(),
                    );
                    self.beat = Beat::Ended;
                }
            }
            Audio::Setup(done) => {
                w.keeper.setup_ended(b, &done);
                self.again();
            }
            Audio::Due => {}
            // (Without this word the next tick finds it out: see `turn`.)
            Audio::Woke => self.again(),
        }
        None
    }

    /// The loop's tick of 5 s.
    pub fn tick(&mut self) {
        if self.beat == Beat::Other {
            self.beat = Beat::Tick;
        }
    }

    /// Look at the devices and try everything again now: the user asks for
    /// it, or the computer slept.
    pub fn again(&mut self) {
        self.beat = Beat::Again;
        self.devices.look_again();
    }

    /// Look at the devices now, and answer once that is done.
    pub fn refresh(&mut self, reply: mpsc::Sender<String>) {
        self.asked.push((reply, Instant::now() + REFRESH_LIMIT));
        self.devices.look_again();
    }

    /// Everything that follows for the sound from what happened. `window`:
    /// HushMic's is open.
    #[allow(clippy::too_many_arguments)]
    pub fn turn(
        &mut self,
        b: &mut Live,
        cfg: &Config,
        w: &mut Watched,
        gate: &mut FailureGate,
        window: bool,
        testing: bool,
        mictest_cancel: &Option<Arc<AtomicBool>>,
    ) {
        // The sound process is gone by now, or will be: Windows ends it
        // before it tells HushMic. One started again would be ended too, and
        // could show an error on the way. Should the session go on after
        // all, the next tick starts it.
        if hushmic::session_end::ending() {
            return;
        }
        let now = Instant::now();
        if let Some(time) = w.keeper.slept(b, now) {
            eprintln!(
                "[hushmic] nothing ran for {} s, the computer must have slept; looking at the \
                 sound devices again",
                time.as_secs()
            );
            self.again();
        }
        if testing {
            // The microphone runs for it, also while no program listens.
            w.keeper.listen(b, true, now);
        }
        let beat = std::mem::replace(&mut self.beat, Beat::Other);
        let mut l = Loop {
            cfg,
            now,
            generation: engine_generation(),
            window,
            lifecycle: &mut w.lifecycle,
            why: &mut w.start_why,
            gate,
        };
        for tell in w.keeper.turn(b, &mut l, beat) {
            match tell {
                Tell::Interrupted => invalidate_mic_consumers(testing, mictest_cancel),
                Tell::Problem {
                    problem,
                    title,
                    body,
                } => say(problem, &title, &body),
                Tell::Over => {
                    notify::forget_failure_bubble();
                    notify::close(Slot::Chain);
                }
                Tell::Moved(body) => {
                    notify::send_transient(Slot::Mic, "audio-input-microphone", "HushMic", &body)
                }
                Tell::Lost { title, body } => {
                    notify::send(Slot::Route, "audio-input-microphone", &title, &body)
                }
            }
        }
        let heard = b.heard();
        w.using = w
            .keeper
            .using(heard, &mut w.use_mark, hushmic_shm::monotonic_ms());
        w.direct = w.keeper.direct(cfg, heard, now);
        w.system_default = b.system_default().map(str::to_string);
        self.asked.retain(|(asked, until)| {
            let waits = now < *until;
            if !waits {
                let _ = asked.send(control::encode_err("Windows did not answer in time"));
            }
            waits
        });
        let asked = self.asked.iter().map(|(_, until)| *until).min();
        self.alarm
            .set(w.keeper.due().into_iter().chain(asked).min());
    }

    /// Brings the tray's icon, title and radios to what is true now, if they
    /// show something else.
    pub fn show(&mut self, tray: &TrayLink, cfg: &Config, b: &mut Live, up: Option<bool>) {
        let status = compute_status(cfg, b, up);
        let profile = cfg.profile_for(settings_device(cfg, b, &mut None).as_deref());
        let now = (status, profile);
        if self.shown.as_ref() == Some(&now) {
            return;
        }
        let (status, profile) = now.clone();
        let landed = tray
            .update(move |t: &mut HushMicTray| {
                t.status = status;
                t.profile = profile;
            })
            .is_some();
        self.shown = landed.then_some(now);
    }

    /// Sets a way out up, or takes away what HushMic installed for it. The
    /// answer says what happens now; how it ends is in `outputs`.
    pub fn set_up(
        &mut self,
        job: Job,
        way: Output,
        b: &mut Live,
        cfg: &Config,
        w: &mut Watched,
    ) -> Result<String, String> {
        let there = b.sound().map(|s| faults::installed(way, s).clone());
        match setup::plan(job, way, &there.unwrap_or_default(), Means::of(way))? {
            Plan::Nothing(said) => return Ok(said),
            Plan::Page(page) => {
                // Returns once the browser starts, which may take seconds.
                std::thread::spawn(move || {
                    if let Err(e) = hushmic::sys::shell_open(page) {
                        eprintln!("[hushmic] could not open {page}: {e}");
                    }
                });
                return Ok(format!(
                    "the browser opens {page}; HushMic goes on by itself once {} is installed",
                    faults::name(way)
                ));
            }
            Plan::SwitchOn => {
                // Some 10 ms; the watch sees the change.
                setup::switch_on()?;
                return Ok("switched on in Windows".into());
            }
            Plan::Run => {}
        }
        let using = match cfg.output == way {
            true => hushmic::apps::of_users(&b.heard().using),
            false => Vec::new(),
        };
        let close = setup::close_first(job, way, &using);
        w.keeper.setup_begins(b, cfg, job, way)?;
        let tx = self.tx.clone();
        let started = setup::start(job, way, move |done| {
            // Whoever waits for the end sees how it stands after it.
            let _ = tx.send(Event::Audio(Audio::Sound(Box::new(live::look_now()))));
            let _ = tx.send(Event::Audio(Audio::Setup(done)));
        });
        if let Err(e) = started {
            w.keeper.setup_ended(
                b,
                &Done {
                    job,
                    output: way,
                    result: Err(SetupFault::Failed),
                },
            );
            return Err(format!("the setup did not start: {e}"));
        }
        Ok(match close {
            Some(close) => format!("{}\n{close}", control::SETUP_RUNS),
            None => control::SETUP_RUNS.into(),
        })
    }
}

/// A new look at the devices, taken in. The microphones that are there.
fn look(sound: Sound, b: &mut Live, cfg: &mut Config, saver: &Saver) -> Vec<Source> {
    if renew_ids(cfg, &sound) {
        saver.save(cfg);
    }
    b.look(sound, cfg);
    b.sound().map(sources).unwrap_or_default()
}

fn say(problem: Problem, title: &str, body: &str) {
    match problem {
        // About a change that is over once it is read.
        Problem::MicFallback | Problem::MicBack => {
            notify::send_problem_transient(problem, "audio-input-microphone", title, body)
        }
        Problem::Recovered => notify::send_problem(problem, "audio-input-microphone", title, body),
        _ => notify::send_problem(problem, "dialog-error", title, body),
    }
}

// --- what the loop's own functions ask, where Linux has the graph -----------

/// Where the sound is in its life, as the window shows it. (`up` is the last
/// turn's word; what is wrong now counts.)
pub fn phase_of(
    w: &Watched,
    cfg: &Config,
    b: &mut Live,
    _up: Option<bool>,
) -> (Phase, Option<StartReason>) {
    let now = Instant::now();
    let ready = Some(b.heard().microphone.is_some());
    let process = w
        .lifecycle
        .phase(cfg.enabled, b.is_running(), engine_generation(), ready, now);
    w.keeper.phase(process, now)
}

/// For the tray and `status`: is the sound up? None while HushMic is off.
pub fn is_up_in(state: &AppState) -> Option<bool> {
    match state.engine.phase {
        Phase::Off => None,
        phase => Some(phase != Phase::Down),
    }
}

pub fn is_up(_: &mut Live, up: Option<bool>) -> bool {
    up != Some(false)
}

pub fn outputs(w: &Watched, cfg: &Config, b: &Live) -> Outputs {
    w.keeper.outputs(cfg.output, b.sound(), b.heard())
}

/// Another way out was chosen while programs used the one from before
/// (`before`: the last state): says what they hear now and what to choose in
/// them, also for the command line. None: nobody has to do anything, or the
/// new one has to be installed first, and then it is said after that.
pub fn way_changed(
    before: Option<AppState>,
    w: &mut Watched,
    cfg: &Config,
    b: &Live,
) -> Option<String> {
    let before = before.filter(|s| cfg.enabled && s.outputs.chosen != cfg.output)?;
    // What the change before this one said to choose holds no more.
    notify::close(Slot::Route);
    if !matches!(
        faults::installed(cfg.output, b.sound()?),
        Installed::Yes { .. }
    ) {
        if before.mode != Mode::Off {
            w.keeper
                .moved(before.apps.using, before.outputs.chosen, cfg.output);
        }
        return None;
    }
    let now = outputs(w, cfg, b).listed();
    let (title, body) = faults::after_change(&before, &now)?;
    notify::send(Slot::Route, "audio-input-microphone", &title, &body);
    Some(format!("{title}. {body}"))
}

/// PipeWire's word for a chain that runs, or that nobody listens to.
pub fn node_state(b: &mut Live) -> Option<String> {
    let running = b.is_running();
    let word = match b.heard().mic {
        Some(_) => "running",
        None => "idle",
    };
    running.then(|| word.to_string())
}

pub fn status(w: &Watched, cfg: &Config, b: &mut Live) -> Option<control::WindowsStatus> {
    let fault = w.keeper.fault().cloned();
    let there = b.sound().map_or(Installed::Unknown, |s| {
        faults::installed(cfg.output, s).clone()
    });
    Some(control::WindowsStatus {
        phase: phase_of(w, cfg, b, None).0,
        problem: fault.as_ref().map(|f| faults::words(f, &there)),
        fault,
        output: cfg.output,
        microphone: outputs(w, cfg, b).microphone,
        stats: b.heard().stats.clone(),
        shortcuts: Some(w.shortcuts.clone()),
    })
}

/// Where the mic test finds its sound: beside the engine's meter. Err: why
/// there is none.
pub fn mictest_source(cfg: &Config, b: &mut Live, testing: bool) -> Result<String, String> {
    let runs = b.is_running();
    let meter = b.meter_path().filter(|_| runs);
    let ready = mictest::precondition(cfg.enabled, Some(meter.is_some()), testing);
    if let Ok(()) | Err(Blocked::NodeMissing) = ready {
        // Else it would record nothing, and say so after many seconds.
        if let Some(f) = faults::deaf(b.sound(), b.heard()) {
            let (what, help) = faults::note(&f, &Installed::Unknown);
            return Err(format!("{what}. {help}"));
        }
    }
    ready.map_err(|b| b.message())?;
    meter
        .map(|m| m.display().to_string())
        .ok_or_else(|| tr!("notify-no-feeder-body"))
}

/// An action's keys, or none. What the command line says to it.
pub fn set_shortcut(
    cfg: &mut Config,
    action: Action,
    keys: Option<&str>,
) -> Result<String, String> {
    let keys = keys.map(|k| shortcuts::spelled(action, k)).transpose()?;
    let said = match &keys {
        Some(k) => format!("{}: {k}", action.id()),
        None => format!("{}: {}", action.id(), cli::NO_KEYS),
    };
    cfg.set_shortcut(action.id(), keys)
        .map_err(|other| format!("{other} has these keys already"))?;
    Ok(said)
}

// --- the devices -------------------------------------------------------------

/// Who looks at the devices.
enum Devices {
    Windows(hushmic_live::win::devices::Watch),
    /// The tests of the whole app: a file says what is there.
    #[cfg(any(debug_assertions, feature = "test-seams"))]
    File(mpsc::Sender<()>),
}

impl Devices {
    /// `usb_seen`: Windows knows HushMic's USB microphone.
    fn follow(usb_seen: bool, mut tell: impl FnMut(Sound) + Send + 'static) -> Devices {
        #[cfg(any(debug_assertions, feature = "test-seams"))]
        if let Some(file) = std::env::var_os(live::TEST_SOUND) {
            return Devices::file(file.into(), tell);
        }
        let mut moved = Moved::new(usb_seen);
        let defaults = || hushmic_live::win::policy::defaults().ok();
        Devices::Windows(hushmic_live::win::devices::Watch::start(move |sound| {
            if let Some(before) = moved.look(&sound, defaults) {
                give_back(before);
            }
            tell(sound);
        }))
    }

    fn look_again(&self) {
        match self {
            Devices::Windows(w) => w.look_again(),
            #[cfg(any(debug_assertions, feature = "test-seams"))]
            Devices::File(asks) => {
                let _ = asks.send(());
            }
        }
    }

    /// Tells what is in the file whenever that changes, and when asked.
    #[cfg(any(debug_assertions, feature = "test-seams"))]
    fn file(file: std::path::PathBuf, mut tell: impl FnMut(Sound) + Send + 'static) -> Devices {
        let (asks, asked) = mpsc::channel();
        std::thread::spawn(move || {
            let mut told = None;
            loop {
                let again = match asked.recv_timeout(Duration::from_millis(50)) {
                    Ok(()) => true,
                    Err(mpsc::RecvTimeoutError::Timeout) => false,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                };
                // Half written: the next look has all of it.
                let Some(sound) = live::read_test_sound(&file) else {
                    continue;
                };
                if again || told.as_ref() != Some(&sound) {
                    told = Some(sound.clone());
                    tell(sound);
                }
            }
        });
        Devices::File(asks)
    }
}
