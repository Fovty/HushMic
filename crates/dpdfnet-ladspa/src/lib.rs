// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! hushmic DPDFNet LADSPA plugin: a thin PipeWire-facing wrapper around the
//! `hushmic-engine` crate. Everything here is host plumbing —
//! control-port mapping (or, in HushMic's own chain, the control file that
//! stands in for the Mode and Attenuation Limit ports), the environment
//! that names the models and the engine (issue #18), and the bundled ONNX
//! Runtime's baked default paths. It is the PipeWire side: on Windows, where
//! HushMic's own process runs the engine, this crate is empty.
#![cfg(unix)]

// The engine's own names, as the test suites and the example use them.
#[cfg(feature = "native")]
pub use hushmic_engine::load::{engine_label, load_denoiser_with};
pub use hushmic_engine::{
    gate, log, mode_from_control, required_lead, AdaptiveEngine, Aligner, EngineView, Event,
    HopEngine, Ladder, Pinned, Policy, PopPlan, ShadowKind, Step, Tier, WorkerHandle, OUTPUT_LEAD,
    PLUGIN_LATENCY_SAMPLES, RING_CAPACITY, RUN_GUARD_AFTER,
};

use hushmic_denoiser::Mode;
use hushmic_engine::{init_engine, EngineConfig, RtRequest};
use hushmic_shm::control::{
    gate_word, ControlReader, LastValid, ATTN_MAX, ATTN_MIN, GATE_MAX, GATE_MIN, GATE_OFF,
};
use ladspa::{DefaultValue, Plugin, PluginDescriptor, Port, PortConnection, PortDescriptor};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

const LABEL: &str = "dpdfnet_mono";
const UNIQUE_ID: u64 = 0x68736D31; // "hsm1"
const DEFAULT_MODEL: &str = env!("HUSHMIC_DEFAULT_MODEL");
const DEFAULT_DYLIB: &str = env!("HUSHMIC_DEFAULT_DYLIB");

fn model_path() -> PathBuf {
    model_path_from(std::env::var_os("HUSHMIC_MODEL_PATH").as_deref())
}

/// `HUSHMIC_MODEL_PATH` overrides the compiled-in default; unset or empty
/// means the default, as for `ORT_DYLIB_PATH`.
fn model_path_from(named: Option<&std::ffi::OsStr>) -> PathBuf {
    named
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_MODEL))
}

/// HushMic's own chain: the control file named in `HUSHMIC_CONTROL`, mapped
/// at the first instantiate in this process and shared by every instance
/// (see `hushmic_shm::control`). `None`: no file named (any other host),
/// or one this plugin cannot honour (one log line): the ports, as ever.
fn control() -> Option<&'static ControlReader> {
    static CONTROL: OnceLock<Option<ControlReader>> = OnceLock::new();
    CONTROL
        .get_or_init(|| {
            let path = std::env::var_os(hushmic_shm::CONTROL_ENV).filter(|p| !p.is_empty())?;
            let path = Path::new(&path);
            let reader = ControlReader::open(path)
                .map_err(|e| {
                    crate::log::contract_line(&format!(
                        "control: not available ({}: {e}); following the ports",
                        path.display()
                    ))
                })
                .ok()?;
            if !reader.locked() {
                // Still followed: a swapped-out page costs one fault on
                // the audio thread, the ports cost a silent WirePlumber.
                crate::log::contract_line(&format!(
                    "control: {} is not locked in RAM (memlock limit); a swapped-out page \
                     would stall the audio thread once",
                    path.display()
                ));
            }
            Some(reader)
        })
        .as_ref()
}

/// This cycle's (Attenuation Limit, Mode) control values: the control
/// file's newest valid words, else its last valid ones (`last`), else the
/// ports'. An invalid word reads as none, so it never turns a mute into
/// processing. RT-safe.
fn file_controls(
    last: &mut LastValid,
    file_db: Option<f32>,
    file_mode: Option<u32>,
    port_db: f32,
    port_mode: f32,
) -> (f32, f32) {
    (
        last.attn_db(file_db).unwrap_or(port_db),
        last.mode(file_mode).map_or(port_mode, |m| m as f32),
    )
}

/// The engine `HUSHMIC_INFERENCE` asks for: unset or empty is `auto`; an
/// unknown word is an `Err` carrying the reason ONNX runs instead.
#[cfg(feature = "native")]
pub fn inference_from(value: Option<&str>) -> Result<hushmic_denoiser::Inference, String> {
    use hushmic_denoiser::Inference;
    match value.unwrap_or("") {
        "" => Ok(Inference::Auto),
        w => Inference::parse(w)
            .ok_or_else(|| format!("HUSHMIC_INFERENCE={w} is not auto, onnx or native")),
    }
}

/// `HUSHMIC_VOICE_HOLD`: `1`, `true` or `on` turns the voice hold on in
/// every model of this instance (see `Denoiser::set_voice_hold`); anything
/// else, and no variable at all, leaves it off. The HushMic app sets it for
/// its setting; another host (EasyEffects) can set it in its environment.
fn voice_hold_from(value: Option<&str>) -> bool {
    matches!(value, Some("1" | "true" | "on"))
}

/// `HUSHMIC_NOISE_GATE`: the noise gate's threshold in dBFS (RMS, see
/// noise_gate.rs) for an instance without a control file; unset, empty or
/// `off` is off, and so is a value out of range (one log line). The
/// HushMic app sets it for its setting and changes it later through the
/// control file; another host (EasyEffects) can set it in its environment.
fn noise_gate_from(value: Option<&str>) -> Result<Option<f32>, String> {
    let v = match value.map(str::trim) {
        None | Some("" | "off") => return Ok(None),
        Some(v) => v,
    };
    v.parse::<f32>()
        .ok()
        .filter(|db| (GATE_MIN..=GATE_MAX).contains(db))
        .map(Some)
        .ok_or_else(|| {
            format!("HUSHMIC_NOISE_GATE={v} ignored (off, or {GATE_MIN} to {GATE_MAX} dBFS)")
        })
}

/// The gate word an instance starts with, from its environment.
fn initial_gate_word() -> u32 {
    let v = std::env::var("HUSHMIC_NOISE_GATE").ok();
    let db = noise_gate_from(v.as_deref()).unwrap_or_else(|why| {
        eprintln!("[dpdfnet-ladspa] {why}");
        None
    });
    gate_word(db).unwrap_or(GATE_OFF)
}

/// The ONNX Runtime to use where a model needs one: `ORT_DYLIB_PATH`, else
/// the bundled one.
fn ort_dylib() -> PathBuf {
    std::env::var("ORT_DYLIB_PATH")
        .ok()
        .filter(|s| !s.is_empty()) // empty counts as unset, as in ort itself
        .unwrap_or_else(|| DEFAULT_DYLIB.to_string())
        .into()
}

/// What the environment says about the engine.
fn engine_config() -> EngineConfig {
    let var = |name| std::env::var(name).ok();
    EngineConfig {
        fallback_model: std::env::var_os("HUSHMIC_FALLBACK_MODEL_PATH").map(PathBuf::from),
        #[cfg(feature = "native")]
        inference: inference_from(var("HUSHMIC_INFERENCE").as_deref()),
        ort_dylib: Some(ort_dylib()),
        tier_pin: var("HUSHMIC_DSP_TIER"),
        dwell_hops: var("HUSHMIC_DSP_DWELL_HOPS").and_then(|v| v.parse().ok()),
        voice_hold: voice_hold_from(var("HUSHMIC_VOICE_HOLD").as_deref()),
        debug: std::env::var_os("HUSHMIC_DSP_DEBUG").is_some(),
        ..EngineConfig::new(model_path())
    }
}

/// The engine view the host asked for in `HUSHMIC_METER`, if any.
fn engine_view() -> Option<EngineView> {
    let path = std::env::var_os(hushmic_shm::METER_ENV).filter(|p| !p.is_empty())?;
    EngineView::claim(Path::new(&path))
}

/// `HUSHMIC_WORKER_RT=0`: the worker does not ask for realtime.
/// `HUSHMIC_WORKER_RT_BELOW=N` (1..=9): it asks for N steps below what it
/// would otherwise get, so a second chain (the speakers cleaner) always
/// gives way to the microphone's worker under contention. Unset or anything
/// else: 0.
fn rt_request_from(rt: Option<&str>, below: Option<&str>) -> RtRequest {
    RtRequest {
        disabled: rt == Some("0"),
        below: below
            .and_then(|v| v.parse().ok())
            .filter(|n| (1..=9).contains(n))
            .unwrap_or(0),
    }
}

fn rt_request() -> RtRequest {
    let var = |name| std::env::var(name).ok();
    rt_request_from(
        var("HUSHMIC_WORKER_RT").as_deref(),
        var("HUSHMIC_WORKER_RT_BELOW").as_deref(),
    )
}

struct DpdfnetPlugin {
    /// The RT-side handle to the inference worker that owns the engine
    /// (issue #10: inference must never run on the PipeWire data thread).
    /// `None` = failed init / wrong rate / unspawnable thread: the
    /// established working-but-silent degradation.
    worker: Option<WorkerHandle>,
    aligner: Aligner,
    /// The activation handshake succeeded; false degrades to silence.
    active: bool,
    /// Mid-stream recovery after an input-ring overflow: silence until
    /// the worker acks the reset, then resume fresh (see worker.rs).
    restarting: bool,
    // Control-port caches as bit patterns (NaN-proof compares).
    last_db_bits: u32,
    last_mode_bits: u32,
    /// The control file, read every cycle in place of the Mode and
    /// Attenuation Limit ports when HushMic's chain named one.
    control: Option<&'static ControlReader>,
    last: LastValid,
    /// The noise gate's word: the environment's, or the control file's
    /// newest valid one once there is a file. The worker applies it.
    gate_word: u32,
    /// Mute on this thread: cut within the cycle, reopen only on audio
    /// captured after an unmute (see gate.rs).
    gate: gate::MuteGate,
    /// Output samples of this activation so far (the gate's clock).
    frames: u64,
}

impl DpdfnetPlugin {
    /// Hand the worker the noise gate the control file names, if there is
    /// one. RT-safe: a relaxed load and an atomic store.
    fn read_gate(&mut self) {
        if let Some(c) = self.control {
            if let Some(word) = self.last.gate_db(c.gate_db()).and_then(gate_word) {
                self.gate_word = word;
            }
        }
        if let Some(w) = &self.worker {
            w.set_gate_word(self.gate_word);
        }
    }

    fn new(sample_rate: u64) -> Self {
        // The DSP constants (N_FFT/HOP) and the DPDFNet models are 48 kHz-only.
        // LADSPA instantiate cannot cleanly reject, so a mismatched host gets the
        // same degradation as a failed engine init: a working-but-silent node
        // (audibly wrong beats subtly wrong enhancement).
        let engine = if sample_rate != 48_000 {
            eprintln!(
                "[dpdfnet-ladspa] unsupported sample rate {sample_rate} (need 48000); \
                 emitting silence"
            );
            None
        } else {
            // On any failure of the main model: the silent node.
            init_engine(&engine_config())
                .map_err(|e| eprintln!("[dpdfnet-ladspa] engine init failed: {e}"))
                .ok()
        };
        DpdfnetPlugin {
            // The engine view (meter + Mic check tap) only for HushMic's
            // own chain, which names a meter file in the environment.
            worker: engine
                .and_then(|e| WorkerHandle::spawn_with_view(e, engine_view(), rt_request())),
            aligner: Aligner::new(),
            active: false,
            restarting: false,
            last_db_bits: f32::NAN.to_bits(),
            last_mode_bits: f32::NAN.to_bits(),
            // Mapped here, at instantiate, never in run().
            control: control(),
            last: LastValid::default(),
            gate_word: initial_gate_word(),
            gate: gate::MuteGate::new(),
            frames: 0,
        }
    }
}

/// Zero the whole output range (the silent-node degradation).
fn emit_silence(output: &mut [f32], sample_count: usize) {
    for o in output[..sample_count].iter_mut() {
        *o = 0.0;
    }
}

impl Plugin for DpdfnetPlugin {
    fn activate(&mut self) {
        // Fresh session: reset the engine (via the worker handshake — the
        // host calls activate before streaming, so a bounded wait is fine
        // here; a stuck worker degrades to silence and the next activate
        // retries), drop stale audio, restart the alignment ledger.
        self.aligner.reset();
        self.restarting = false;
        self.last_db_bits = f32::NAN.to_bits();
        self.last_mode_bits = f32::NAN.to_bits(); // force a set on first run()
        self.gate = gate::MuteGate::new();
        self.frames = 0;
        self.read_gate(); // the reset starts the gate closed or open by it
        self.active = match self.worker.as_mut() {
            Some(w) => {
                let ok = w.request_reset_and_wait(Duration::from_secs(2));
                if ok {
                    w.drain_output();
                } else if !w.engine_dead() {
                    eprintln!("[dpdfnet-ladspa] worker did not ack activation; emitting silence");
                }
                ok
            }
            None => false,
        };
    }

    fn run<'a>(&mut self, sample_count: usize, ports: &[&'a PortConnection<'a>]) {
        let input = ports[0].unwrap_audio();
        let mut output = ports[1].unwrap_audio_mut();
        let (db, mode_ctl) = {
            let (db, mode) = (*ports[2].unwrap_control(), *ports[3].unwrap_control());
            match self.control {
                // Relaxed loads from a page faulted in at instantiate.
                Some(c) => file_controls(&mut self.last, c.attn_db(), c.mode(), db, mode),
                None => (db, mode),
            }
        };
        self.read_gate();
        let at = self.frames;
        self.frames = self.frames.wrapping_add(sample_count as u64);
        self.gate
            .set_muted(mode_from_control(mode_ctl) == Mode::Mute, at);

        // RT contract: nothing below allocates, locks, logs or panics:
        // ring pushes/pops, atomics, and one futex wake at most. The
        // degradation paths (engine death, input overflow) are reported
        // by the worker thread from flags set here.
        let w = match self.worker.as_mut() {
            Some(w) if self.active => w,
            _ => {
                emit_silence(&mut output, sample_count);
                return;
            } // silent node: failed init, wrong rate, or failed activation
        };
        if w.engine_dead() {
            emit_silence(&mut output, sample_count);
            return;
        }
        if db.to_bits() != self.last_db_bits {
            w.set_attn_db(db);
            self.last_db_bits = db.to_bits();
        }
        if mode_ctl.to_bits() != self.last_mode_bits {
            w.set_mode_control(mode_ctl);
            self.last_mode_bits = mode_ctl.to_bits();
        }
        if self.restarting {
            // Overflow recovery: silence until the worker acks the reset.
            // ORDER MATTERS: observe the ack BEFORE the final drain —
            // every worker push happens-before the ack store, so a drain
            // after an observed ack removes any stale partial hop, and
            // the worker stays parked (empty input ring) until fresh
            // input is pushed below. Draining first would let a push
            // landing in the drain->ack window survive into the fresh
            // stream: a stale blip plus permanent latency drift.
            // activate() follows the same ack-then-drain discipline.
            if w.reset_acked() {
                w.drain_output();
                self.restarting = false; // fall through: stream fresh audio
            } else {
                w.drain_output(); // housekeeping: bound ring occupancy meanwhile
                emit_silence(&mut output, sample_count);
                return;
            }
        }
        let accepted = w.push_input(&input[..sample_count]);
        if accepted < sample_count {
            // Input ring full: the worker is >680 ms behind. Restart the
            // stream — resync the mic to now instead of replaying stale
            // audio into a live call (see worker.rs).
            w.request_reset();
            self.restarting = true;
            self.aligner.reset();
            w.drain_output();
            emit_silence(&mut output, sample_count);
            return;
        }
        w.note_quantum(sample_count);
        w.wake();
        let plan = self.aligner.plan(sample_count, w.output_available());
        for _ in 0..plan.discard {
            let _ = w.pop_output();
        }
        let mut i = 0;
        for _ in 0..plan.lead_zeros {
            output[i] = 0.0;
            i += 1;
        }
        for _ in 0..plan.real {
            output[i] = w.pop_output().unwrap_or(0.0);
            i += 1;
        }
        for _ in 0..plan.tail_zeros {
            output[i] = 0.0;
            i += 1;
        }
        // The latency in force: plan() grows the lead for a longer cycle.
        self.gate.set_delay(
            (hushmic_denoiser::LATENCY_SAMPLES + self.aligner.lead_total() + gate::ENGINE_REACH)
                as u64,
        );
        self.gate.apply(&mut output[..sample_count], at);
    }
}

fn new_instance(_d: &PluginDescriptor, sample_rate: u64) -> Box<dyn Plugin + Send> {
    Box::new(DpdfnetPlugin::new(sample_rate))
}

// extern "C": the ladspa crate declares this symbol in an `extern {}` block and
// calls it from its C `ladspa_descriptor` entry point, so the definition must
// use the C ABI to match (a plain Rust-ABI fn is formally UB at that call).
// The Option<PluginDescriptor> signature is the ladspa crate's own contract —
// both sides are this exact Rust type, so the improper_ctypes lint is moot.
#[allow(improper_ctypes_definitions)]
#[no_mangle]
pub extern "C" fn get_ladspa_descriptor(index: u64) -> Option<PluginDescriptor> {
    if index != 0 {
        return None;
    }
    Some(PluginDescriptor {
        unique_id: UNIQUE_ID,
        label: LABEL,
        properties: ladspa::PROP_NONE,
        name: "hushmic DPDFNet Noise Suppressor (Mono)",
        maker: "hushmic",
        copyright: "MIT OR Apache-2.0",
        ports: vec![
            Port {
                name: "Input",
                desc: PortDescriptor::AudioInput,
                hint: None,
                default: None,
                lower_bound: None,
                upper_bound: None,
            },
            Port {
                name: "Output",
                desc: PortDescriptor::AudioOutput,
                hint: None,
                default: None,
                lower_bound: None,
                upper_bound: None,
            },
            Port {
                name: "Attenuation Limit (dB)",
                desc: PortDescriptor::ControlInput,
                hint: None,
                default: Some(DefaultValue::Maximum),
                lower_bound: Some(ATTN_MIN),
                upper_bound: Some(ATTN_MAX),
            },
            Port {
                // 0 = process, 1 = bypass (latency-aligned raw), 2 = mute.
                // Appended after the attn port so confs addressing controls
                // by name stay valid.
                name: "Mode",
                desc: PortDescriptor::ControlInput,
                hint: Some(ladspa::HINT_INTEGER),
                default: Some(DefaultValue::Minimum),
                lower_bound: Some(0.0),
                upper_bound: Some(2.0),
            },
        ],
        new: new_instance,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_model_path_means_the_default() {
        use std::ffi::OsStr;
        assert_eq!(model_path_from(None), PathBuf::from(DEFAULT_MODEL));
        assert_eq!(
            model_path_from(Some(OsStr::new(""))),
            PathBuf::from(DEFAULT_MODEL)
        );
        assert_eq!(
            model_path_from(Some(OsStr::new("/m/x.onnx"))),
            PathBuf::from("/m/x.onnx")
        );
    }

    #[test]
    fn the_noise_gate_variable_is_a_threshold_or_off() {
        assert_eq!(noise_gate_from(Some("-60")), Ok(Some(-60.0)));
        assert_eq!(noise_gate_from(Some(" -52.5 ")), Ok(Some(-52.5)));
        for off in [None, Some(""), Some("off")] {
            assert_eq!(noise_gate_from(off), Ok(None), "{off:?}");
        }
        for bad in ["on", "60", "-90", "-20", "nan", "-inf"] {
            assert!(noise_gate_from(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn voice_hold_is_off_unless_the_variable_says_on() {
        for on in ["1", "true", "on"] {
            assert!(voice_hold_from(Some(on)), "{on}");
        }
        for off in [
            None,
            Some(""),
            Some("0"),
            Some("false"),
            Some("off"),
            Some("yes please"),
        ] {
            assert!(!voice_hold_from(off), "{off:?}");
        }
    }

    #[test]
    fn the_realtime_variables_disable_or_step_down() {
        assert_eq!(rt_request_from(None, None), RtRequest::default());
        assert!(rt_request_from(Some("0"), None).disabled);
        for on in ["1", "", "off"] {
            assert!(!rt_request_from(Some(on), None).disabled, "{on}");
        }
        // The below knob takes one to nine only.
        for (v, want) in [
            (Some("1"), 1),
            (Some("9"), 9),
            (Some("0"), 0),
            (Some("10"), 0),
            (Some("-1"), 0),
            (Some("x"), 0),
        ] {
            assert_eq!(rt_request_from(None, v).below, want, "{v:?}");
        }
    }

    #[cfg(feature = "native")]
    #[test]
    #[allow(deprecated)]
    fn inference_env_words() {
        use hushmic_denoiser::Inference;
        assert_eq!(inference_from(None), Ok(Inference::Auto));
        assert_eq!(inference_from(Some("")), Ok(Inference::Auto));
        assert_eq!(inference_from(Some("onnx")), Ok(Inference::Onnx));
        assert_eq!(inference_from(Some("native")), Ok(Inference::NativeInt8));
        // Earlier words keep starting the chain: native-int8 and
        // native-w7a8 are the native engine, native-fp32 runs ONNX and says
        // why.
        assert_eq!(
            inference_from(Some("native-int8")),
            Ok(Inference::NativeInt8)
        );
        assert_eq!(
            inference_from(Some("native-w7a8")),
            Ok(Inference::NativeInt8)
        );
        assert_eq!(
            inference_from(Some("native-fp32")),
            Ok(Inference::NativeFp32)
        );
        let e = inference_from(Some("tensorrt")).unwrap_err();
        assert!(e.contains("HUSHMIC_INFERENCE=tensorrt"), "{e}");
    }

    #[test]
    fn mode_port_is_declared_fourth() {
        // Appended after the attn port so existing confs stay valid
        // (filter-chain addresses controls by name).
        let d = get_ladspa_descriptor(0).expect("descriptor 0 exists");
        assert_eq!(d.ports.len(), 4, "Input, Output, Attn, Mode");
        let p = &d.ports[3];
        assert_eq!(p.name, "Mode");
        assert!(matches!(p.desc, PortDescriptor::ControlInput));
        assert_eq!(p.lower_bound, Some(0.0));
        assert_eq!(p.upper_bound, Some(2.0));
        assert!(matches!(p.default, Some(DefaultValue::Minimum)));
        assert_eq!(p.hint, Some(ladspa::HINT_INTEGER), "integer-valued mode");
    }

    #[test]
    fn the_control_file_holds_its_last_valid_word() {
        use hushmic_shm::control::{MODE_BYPASS, MODE_MUTE};
        let mut last = LastValid::default();
        let mut c = |db, mode| file_controls(&mut last, db, mode, 40.0, 0.0);
        // Nothing valid yet: the ports.
        assert_eq!(c(None, None), (40.0, 0.0));
        // Valid words replace the ports.
        assert_eq!(c(Some(24.0), Some(MODE_MUTE)), (24.0, 2.0));
        // An invalid word (none) keeps the mute, never processing.
        assert_eq!(c(None, None), (24.0, 2.0));
        assert_eq!(c(Some(0.0), Some(MODE_BYPASS)), (0.0, 1.0));
        // The values map as the port's do.
        assert_eq!(mode_from_control(c(None, None).1), Mode::Bypass);
    }

    #[test]
    fn mismatched_sample_rate_disables_engine() {
        // 44.1 kHz hosts must get the silent-node degradation, never the 48 kHz
        // model running on wrongly-spaced spectra.
        let p = DpdfnetPlugin::new(44_100);
        assert!(p.worker.is_none());
    }
}
