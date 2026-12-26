// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The pump and its engine view as the window sees them: through mappings of
//! its own, in this process and in another one. The same tests on every
//! system: the meter and the tap are files on Linux and named sections of
//! the page file on Windows.
//!
//! The plugin's own tests (`dpdfnet-ladspa/tests/engine_view.rs`) run the view
//! behind the worker thread; here the pump is called directly, as the sound
//! thread on Windows does.

use hushmic_denoiser::{Mode, HOP, LATENCY_SAMPLES};
use hushmic_engine::{EngineView, HopEngine, HopPump, TapSlot};
use hushmic_shm::meter::{
    Hop, MeterReader, MODE_BYPASS, MODE_MUTE, MODE_PASSTHROUGH, MODE_PROCESS,
};
use hushmic_shm::tap::{self, TapRing, TapState};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long anything that should happen gets: only a hang waits that long.
const HANG: Duration = Duration::from_secs(60);

/// Output = input `LATENCY_SAMPLES` later, times a gain per mode (process:
/// its own, bypass 1, mute 0).
struct Delay {
    line: Vec<f32>,
    at: usize,
    gain: f32,
    mode: Mode,
    /// It passes for the passthrough tier.
    raw: bool,
}

impl Delay {
    fn new(gain: f32) -> Delay {
        Delay {
            line: vec![0.0; LATENCY_SAMPLES],
            at: 0,
            gain,
            mode: Mode::Process,
            raw: false,
        }
    }
}

impl HopEngine for Delay {
    fn process_hop(&mut self, input: &[f32; HOP], output: &mut [f32; HOP]) -> Result<(), String> {
        let gain = match self.mode {
            Mode::Mute => 0.0,
            Mode::Bypass => 1.0,
            _ => self.gain,
        };
        for (o, &x) in output.iter_mut().zip(input) {
            *o = self.line[self.at] * gain;
            self.line[self.at] = x;
            self.at = (self.at + 1) % LATENCY_SAMPLES;
        }
        Ok(())
    }
    fn reset(&mut self) {
        self.line.fill(0.0);
        self.at = 0;
    }
    fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }
    fn set_attenuation_limit_db(&mut self, _: f32) {}
    fn unfiltered(&self) -> bool {
        self.raw
    }
}

/// The input starts over after so many samples.
const PERIOD: u64 = 999_983;

/// Input sample `i`: never zero, and it says where it belongs.
fn sample(i: u64) -> f32 {
    ((i % PERIOD) + 1) as f32 / 1_000_000.0
}

/// Every sample is the one after its neighbour.
fn unbroken(samples: &[f32]) -> bool {
    let place = |s: f32| (s * 1_000_000.0).round() as u64 - 1;
    samples
        .windows(2)
        .all(|w| place(w[1]) == (place(w[0]) + 1) % PERIOD)
}

/// A sound process in small: the pump, the view's helper thread, and the
/// input above.
struct Sound {
    pump: HopPump<Delay>,
    next: u64,
    slot: Arc<TapSlot>,
    over: Arc<AtomicBool>,
    helper: Option<JoinHandle<()>>,
}

impl Sound {
    fn new(meter: &Path, engine: Delay) -> Sound {
        let view = EngineView::create(meter).expect("the meter");
        let over = Arc::new(AtomicBool::new(false));
        Sound {
            next: 0,
            slot: Arc::clone(view.tap_slot()),
            helper: view.spawn_tap_helper(Arc::clone(&over)),
            over,
            pump: HopPump::new(engine, Some(view)),
        }
    }

    /// Run `n` hops; returns what apps get for them.
    fn hops(&mut self, n: usize) -> Vec<f32> {
        let mut heard = Vec::with_capacity(n * HOP);
        let mut out = [0.0; HOP];
        for _ in 0..n {
            let input = std::array::from_fn(|k| sample(self.next + k as u64));
            self.next += HOP as u64;
            self.pump.pump(&input, &mut out, 1, 1).unwrap();
            heard.extend_from_slice(&out);
        }
        heard
    }

    /// [`tap_on`], and the pump writes into the ring from its next hop on: the
    /// helper gives it to the pump just after it has marked it mapped.
    fn tap_on(&self, meter: &Path, others: &[&TapRing]) -> TapRing {
        let ring = tap_on(meter, others);
        wait("the pump has the tap", &[&ring], || self.slot.attached());
        ring
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Release);
        if let Some(h) = self.helper.take() {
            h.thread().unpark();
            h.join().unwrap();
        }
    }
}

/// A folder to name meters in, gone at the end. (On Windows the names are all
/// that is used of it.)
struct Folder(PathBuf);

impl Folder {
    fn new(tag: &str) -> Folder {
        let name = format!("hushmic-pump-{tag}-{}", std::process::id());
        let d = hushmic_shm::test_dir_base().join(name);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        Folder(d)
    }

    fn meter(&self) -> PathBuf {
        self.0.join("meter-1")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn read(meter: &mut MeterReader) -> Vec<Hop> {
    let mut hops = Vec::new();
    assert_eq!(meter.read(&mut hops).lost, 0);
    hops
}

/// Wait for `what`, beating for `rings` meanwhile.
fn wait(what: &str, rings: &[&TapRing], mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + HANG;
    while !done() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        rings.iter().for_each(|r| r.heartbeat());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Ask for the tap as the window does, wait until the sound side has mapped
/// it, and let go of the ring's name. `others` are windows that live on
/// meanwhile. On Windows the name is free for the next request once both sides
/// have let go of it, and the sound side does so just after it has marked the
/// ring mapped.
fn tap_on(meter: &Path, others: &[&TapRing]) -> TapRing {
    let mut asked = None;
    wait("the name is free", others, || {
        asked = TapRing::request(meter).ok();
        asked.is_some()
    });
    let ring = asked.unwrap();
    wait("the tap is mapped", &[others, &[&ring]].concat(), || {
        matches!(ring.state(), TapState::Mapped { .. })
    });
    ring.unlink_if_at(&tap::request_path(meter));
    ring
}

#[test]
fn the_meter_shows_every_hop_as_apps_get_it() {
    let dir = Folder::new("meter");
    let mut sound = Sound::new(&dir.meter(), Delay::new(0.5));
    let mut meter = MeterReader::open(&dir.meter()).unwrap();
    assert_eq!(meter.lag_hops() as usize, LATENCY_SAMPLES / HOP);
    sound.hops(LATENCY_SAMPLES / HOP);
    read(&mut meter);
    for (mode, gain, code) in [
        (Mode::Process, 0.5, MODE_PROCESS),
        (Mode::Bypass, 1.0, MODE_BYPASS),
        (Mode::Mute, 0.0, MODE_MUTE),
        (Mode::Process, 0.5, MODE_PROCESS),
    ] {
        sound.pump.set_mode(mode);
        sound.hops(20);
        let hops = read(&mut meter);
        assert_eq!(hops.len(), 20);
        for h in hops {
            assert_eq!(h.mode, code);
            assert!(h.in_peak > 0.0);
            assert_eq!(h.out_peak, h.in_peak * gain, "{h:?}");
        }
    }
    // The passthrough tier shows as what it is, only while processing.
    let mut raw = Delay::new(1.0);
    raw.raw = true;
    sound.pump.swap_engine(raw);
    for (mode, code) in [
        (Mode::Process, MODE_PASSTHROUGH),
        (Mode::Bypass, MODE_BYPASS),
        (Mode::Mute, MODE_MUTE),
    ] {
        sound.pump.set_mode(mode);
        sound.hops(6);
        assert_eq!(read(&mut meter).last().unwrap().mode, code);
    }
}

/// A reset and a new engine both start from silence: a new run, whose first
/// sound is not paired with anything from before.
#[test]
fn a_reset_and_a_swap_begin_a_new_run_on_the_meter() {
    let dir = Folder::new("runs");
    let mut sound = Sound::new(&dir.meter(), Delay::new(1.0));
    let mut meter = MeterReader::open(&dir.meter()).unwrap();
    sound.hops(20);
    let mut run = read(&mut meter).last().unwrap().epoch;
    for swap in [false, true] {
        if swap {
            sound.pump.swap_engine(Delay::new(1.0));
        } else {
            sound.pump.reset();
        }
        let heard = sound.hops(20);
        assert!(heard[..LATENCY_SAMPLES].iter().all(|&s| s == 0.0));
        let hops = read(&mut meter);
        assert!(hops[0].epoch > run, "swap: {swap}");
        run = hops[0].epoch;
        for h in hops {
            assert_eq!(h.out_peak, h.in_peak, "{h:?}");
        }
    }
}

/// Window and apps get the same: what the noise gate takes away is gone on
/// both sides, and the meter still says how loud it was.
#[test]
fn the_noise_gate_is_heard_by_apps_and_window_alike() {
    let dir = Folder::new("gate");
    let mut sound = Sound::new(&dir.meter(), Delay::new(0.5));
    let mut meter = MeterReader::open(&dir.meter()).unwrap();
    let ring = sound.tap_on(&dir.meter(), &[]);
    sound.pump.set_gate_db(Some(-30.0));
    sound.pump.reset();
    // The input rises from zero: about -50 dBFS around sample 6000.
    let heard = sound.hops(20);
    assert!(heard.iter().all(|s| s.to_bits() == 0), "exact zeros");
    assert!(read(&mut meter).iter().all(|h| h.out_peak == 0.0));
    let hidden = meter.loudest_before_gate(0).expect("a level");
    assert!((1e-7..1e-3).contains(&hidden), "{hidden}");
    let (mut raw, mut clean) = (Vec::new(), Vec::new());
    ring.read_pairs(0, usize::MAX, &mut raw, &mut clean);
    assert!(raw.len() > 10 * HOP && raw.iter().all(|&s| s != 0.0));
    assert!(clean.iter().all(|s| s.to_bits() == 0));
    // Under its threshold it opens and changes nothing.
    sound.pump.set_gate_db(Some(-70.0));
    sound.hops(2);
    read(&mut meter);
    sound.hops(20);
    for h in read(&mut meter) {
        assert!((h.out_peak - 0.5 * h.in_peak).abs() < 1e-9, "{h:?}");
    }
}

#[test]
fn the_tap_is_exact_over_wraps_resets_and_swaps() {
    let dir = Folder::new("exact");
    let mut sound = Sound::new(&dir.meter(), Delay::new(1.0));
    sound.hops(7); // the window comes later
    let ring = sound.tap_on(&dir.meter(), &[]);
    let (mut next, mut pairs) = (0, 0);
    let hops = tap::CAPACITY as usize * 5 / 2 / HOP;
    for k in 0..hops {
        match k % 700 {
            300 => sound.pump.reset(),
            600 => drop(sound.pump.swap_engine(Delay::new(1.0))),
            _ => {}
        }
        sound.hops(1);
        if k % 5 == 4 {
            ring.heartbeat();
            let (mut raw, mut clean) = (Vec::new(), Vec::new());
            let p = ring.read_pairs(next, usize::MAX, &mut raw, &mut clean);
            assert_eq!(raw, clean, "pairs at {}", p.start);
            assert!(unbroken(&raw), "a piece is missing");
            next = p.start + p.len as u64;
            pairs += p.len;
        }
    }
    let fed = hops * HOP;
    assert!(next > tap::CAPACITY * 2, "read over the wrap ({next})");
    assert!(pairs > fed - 14 * LATENCY_SAMPLES, "{pairs} of {fed}");
    assert!(ring.head().epoch >= 6, "each new start was marked");
}

#[test]
fn the_tap_ends_when_the_window_closes_it_or_dies() {
    let dir = Folder::new("life");
    let mut sound = Sound::new(&dir.meter(), Delay::new(1.0));
    // Closed.
    let ring = sound.tap_on(&dir.meter(), &[]);
    assert!(sound.slot.attached());
    sound.hops(10);
    assert_eq!(ring.head().write_frames, 10 * HOP as u64);
    ring.close();
    wait("a closed tap is released", &[], || {
        ring.state() == TapState::Released
    });
    assert!(!sound.slot.attached());
    sound.hops(10);
    assert_eq!(ring.head().write_frames, 10 * HOP as u64, "left alone");
    // No sign of life any more: after the timeout, not before.
    let ring = sound.tap_on(&dir.meter(), &[]);
    let beat = Instant::now();
    ring.heartbeat();
    wait("a silent window loses its tap", &[], || {
        ring.state() == TapState::Released
    });
    let timeout = Duration::from_millis(tap::HEARTBEAT_TIMEOUT_MS - 20);
    assert!(beat.elapsed() >= timeout, "{:?}", beat.elapsed());
    // The sound process ends first.
    let ring = sound.tap_on(&dir.meter(), &[]);
    drop(sound);
    assert_eq!(ring.state(), TapState::Released);
}

/// A window that crashed and is back asks again while its old ring is still
/// in use: the new one is served at once and starts at frame 0.
#[test]
fn a_new_window_takes_the_tap_over() {
    let dir = Folder::new("again");
    let mut sound = Sound::new(&dir.meter(), Delay::new(1.0));
    let mut old = sound.tap_on(&dir.meter(), &[]);
    for _ in 0..3 {
        sound.hops(10);
        let new = sound.tap_on(&dir.meter(), &[&old]);
        assert_eq!(old.state(), TapState::Replaced);
        let before = old.head().write_frames;
        sound.hops(20);
        assert_eq!(old.head().write_frames, before);
        assert_eq!(new.head().write_frames, 20 * HOP as u64);
        let (mut raw, mut clean) = (Vec::new(), Vec::new());
        let p = new.read_pairs(0, usize::MAX, &mut raw, &mut clean);
        assert_eq!(p.len, 20 * HOP - LATENCY_SAMPLES);
        assert_eq!(raw, clean);
        old = new;
    }
}

/// Names the meter for [`the_window`], in its process.
const WINDOW: &str = "HUSHMIC_TEST_PUMP_VIEW_WINDOW";

#[test]
fn a_window_in_another_process_sees_and_hears_the_same() {
    let dir = Folder::new("window");
    let mut sound = Sound::new(&dir.meter(), Delay::new(1.0));
    let mut window = Command::new(std::env::current_exe().unwrap());
    window
        .args(["--exact", "the_window", "--ignored", "--nocapture"])
        .env(WINDOW, dir.meter())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        window.creation_flags(CREATE_NO_WINDOW);
    }
    let mut window = window.spawn().unwrap();
    // Ten times as fast as a microphone, with everything on the way that a
    // user or a sound process does.
    let deadline = Instant::now() + HANG;
    let mut hop = 0;
    while window.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = window.kill();
            break;
        }
        match hop % 200 {
            40 => sound.pump.set_mode(Mode::Mute),
            60 => sound.pump.set_mode(Mode::Bypass),
            80 => sound.pump.set_mode(Mode::Process),
            100 => sound.pump.reset(),
            160 => drop(sound.pump.swap_engine(Delay::new(1.0))),
            _ => {}
        }
        sound.hops(1);
        hop += 1;
        std::thread::sleep(Duration::from_millis(1));
    }
    let window = window.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&window.stdout);
    assert!(
        window.status.success() && said.contains("1 passed"),
        "{:?} after {hop} hops\n{said}\n{}",
        window.status,
        String::from_utf8_lossy(&window.stderr)
    );
    assert!(!sound.slot.attached(), "it closed its tap");
}

/// The other process of the test above.
#[test]
#[ignore = "runs as a child of a_window_in_another_process_sees_and_hears_the_same"]
fn the_window() {
    let Some(path) = std::env::var_os(WINDOW) else {
        return;
    };
    let path = Path::new(&path);
    let mut meter = MeterReader::open(path).expect("the meter of the other process");
    let ring = tap_on(path, &[]);
    let mut hops = Vec::new();
    let mut next = 0;
    let (mut same, mut muted, mut runs) = (0, 0, 0);
    let mut epoch = None;
    wait("a second of sound and every event", &[&ring], || {
        let (mut raw, mut clean) = (Vec::new(), Vec::new());
        let p = ring.read_pairs(next, usize::MAX, &mut raw, &mut clean);
        next = p.start + p.len as u64;
        if p.len > 0 && epoch != Some(p.epoch) {
            epoch = Some(p.epoch);
            runs += 1;
        }
        for (r, c) in raw.iter().zip(&clean) {
            if *c == 0.0 {
                muted += 1;
            } else {
                assert_eq!(r, c, "a pair is one sample, or muted");
                same += 1;
            }
        }
        assert!(unbroken(&raw), "a piece is missing");
        meter.read(&mut hops);
        same > 48_000 && muted > 5_000 && runs >= 3
    });
    for (code, gain) in [(MODE_PROCESS, 1.0), (MODE_BYPASS, 1.0), (MODE_MUTE, 0.0)] {
        let mut of_mode = hops.iter().filter(|h| h.mode == code).peekable();
        assert!(of_mode.peek().is_some(), "mode {code} was never shown");
        for h in of_mode {
            assert_eq!(h.out_peak, h.in_peak * gain, "{h:?}");
        }
    }
    ring.close();
    wait("the other process lets go", &[], || {
        ring.state() == TapState::Released
    });
}
