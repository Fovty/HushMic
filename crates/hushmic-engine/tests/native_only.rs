// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! A host without an ONNX Runtime (`EngineConfig::ort_dylib` is none: the
//! program on Windows). It gets the native engine or an error that says what
//! is wrong, and no ONNX Runtime comes into the process on the way, not even
//! the one Windows has in System32. Nothing in this file sets one up, so every
//! test can look at the whole process.
//!
//! Without the models (scripts/setup-assets.sh) the tests skip.
#![cfg(feature = "native")]

use hushmic_denoiser::{native_supported, Inference, Mode, HOP};
use hushmic_engine::{init_engine, log, EngineConfig, HopPump, LiveEngine, LoadError, Tier};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

const QUALITY: &str = "dpdfnet8_48khz_hr";
const LIGHT: &str = "dpdfnet2_48khz_hr";

thread_local! {
    /// The log lines of this test's thread.
    static LINES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Load `cfg` and return it with the log lines it made.
fn load(cfg: &EngineConfig) -> (Result<LiveEngine, LoadError>, Vec<String>) {
    log::set_sink(|line| LINES.with_borrow_mut(|l| l.push(line.to_string())));
    LINES.take();
    let result = init_engine(cfg);
    let lines = LINES.take();
    assert!(!onnx_runtime_loaded(), "an ONNX Runtime was loaded");
    // One that is too old, as Windows' own, is unloaded again: what is said
    // about it is all that is left of the attempt.
    let said = format!("{:?} {lines:?}", result.as_ref().err());
    assert!(!said.contains("ONNX"), "{said}");
    (result, lines)
}

/// Is there an ONNX Runtime in this process, whoever loaded it?
fn onnx_runtime_loaded() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        // SAFETY: a NUL-terminated name; the module's use count is untouched.
        let module = unsafe { GetModuleHandleW(windows_sys::w!("onnxruntime.dll")) };
        !module.is_null()
    }
    #[cfg(not(windows))]
    std::fs::read_to_string("/proc/self/maps")
        .unwrap()
        .contains("libonnxruntime")
}

/// `assets/models`, if the models and the processor are there.
fn models() -> Option<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models");
    let there = [QUALITY, LIGHT].iter().all(|m| {
        dir.join(format!("{m}.onnx")).exists() && dir.join(format!("{m}.weights.f32")).exists()
    });
    let wanted = std::env::var("HUSHMIC_ASSERT_ASSETS").as_deref() == Ok("1");
    assert!(there || !wanted, "no models in {}", dir.display());
    if !there || !native_supported() {
        eprintln!("skipping: no models, or a processor without AVX2 and FMA");
        return None;
    }
    Some(dir)
}

/// An empty folder of this test's own, gone at the end.
struct Folder(PathBuf);

impl Folder {
    fn new(tag: &str) -> Folder {
        let name = format!("hushmic-native-only-{tag}-{}", std::process::id());
        let d = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Folder(d)
    }

    fn model(&self, name: &str) -> PathBuf {
        self.0.join(format!("{name}.onnx"))
    }

    fn weights(&self, name: &str) -> PathBuf {
        self.0.join(format!("{name}.weights.f32"))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn both_models_run_natively_and_say_so() {
    let Some(dir) = models() else { return };
    let cfg = EngineConfig {
        voice_hold: true,
        ..EngineConfig::new(dir.join(format!("{QUALITY}.onnx")))
    };
    let (engine, lines) = load(&cfg);
    assert_eq!(engine.unwrap().live(), Tier::Quality);
    let [hold, quality, light, light_engine] = &lines[..] else {
        panic!("{lines:#?}");
    };
    assert_eq!(hold, "[dpdfnet-ladspa] voice hold: on");
    let native = |line: &str, model: &str| {
        line.starts_with("[dpdfnet-ladspa] inference: native w7a8 av")
            && line.ends_with(&format!(" for {model}"))
    };
    assert!(native(quality, QUALITY), "{quality}");
    assert!(light.contains("light model: ") && light.contains(LIGHT));
    assert!(native(light_engine, LIGHT), "{light_engine}");
}

/// Whatever engine was asked for: there is only the one.
#[test]
fn a_request_for_onnx_runs_the_native_engine() {
    let Some(dir) = models() else { return };
    for inference in [Ok(Inference::Onnx), Err("no such word".to_string())] {
        let cfg = EngineConfig {
            inference,
            ..EngineConfig::new(dir.join(format!("{LIGHT}.onnx")))
        };
        let (engine, lines) = load(&cfg);
        assert_eq!(engine.unwrap().live(), Tier::Light);
        assert!(lines[0].contains("inference: native w7a8"), "{lines:#?}");
    }
}

#[test]
fn weights_that_are_missing_or_damaged_are_an_error_of_the_files() {
    let Some(dir) = models() else { return };
    let tmp = Folder::new("files");
    let refused = |model: &str, why: &str| {
        let (engine, lines) = load(&EngineConfig::new(tmp.model(model)));
        let e = engine.err().expect("nothing to run");
        assert!(matches!(e, LoadError::File(_)), "{e:?}");
        assert!(e.to_string().contains(why), "{e}");
        assert_eq!(lines, [""; 0], "the host says it, not the loader");
    };
    refused("some-model", "no native model");
    refused(LIGHT, "native weights not installed");
    // With the ONNX file there, an ONNX Runtime could have a try.
    std::fs::copy(dir.join(format!("{LIGHT}.onnx")), tmp.model(LIGHT)).unwrap();
    refused(LIGHT, "native weights not installed");
    let good = std::fs::read(dir.join(format!("{LIGHT}.weights.f32"))).unwrap();
    std::fs::write(tmp.weights(LIGHT), &good[..good.len() / 2]).unwrap();
    refused(LIGHT, "wrong size");
    let mut bad = good;
    bad[4242] ^= 1;
    std::fs::write(tmp.weights(LIGHT), &bad).unwrap();
    refused(LIGHT, "checksum");
    // Another file under the model's name.
    std::fs::write(tmp.model(LIGHT), b"not the exported graph").unwrap();
    refused(LIGHT, "no native build of this model file");
}

/// Without the light model the main one still runs, and the log says what
/// happens under load.
#[test]
fn the_light_model_may_be_missing() {
    let Some(dir) = models() else { return };
    let tmp = Folder::new("alone");
    let weights = dir.join(format!("{QUALITY}.weights.f32"));
    std::fs::copy(weights, tmp.weights(QUALITY)).unwrap();
    // Its ONNX file alone is of no use here.
    std::fs::copy(dir.join(format!("{LIGHT}.onnx")), tmp.model(LIGHT)).unwrap();
    let (engine, lines) = load(&EngineConfig::new(tmp.model(QUALITY)));
    assert_eq!(engine.unwrap().live(), Tier::Quality);
    assert!(lines[1].contains("no light model at "), "{lines:#?}");
    // Named by the host, it is tried.
    let cfg = EngineConfig {
        fallback_model: Some(tmp.model(LIGHT)),
        ..EngineConfig::new(tmp.model(QUALITY))
    };
    let (engine, lines) = load(&cfg);
    assert!(engine.is_ok());
    let why = "light model unavailable: native weights not installed";
    assert!(lines[1].contains(why), "{lines:#?}");
}

/// The way a sound process uses it: built on one thread, run on another
/// with 2 MiB of stack, replaced by another model between two hops.
#[test]
fn an_engine_built_elsewhere_runs_and_is_replaced() {
    let Some(dir) = models() else { return };
    let build = |model: &str| {
        let (engine, _) = load(&EngineConfig::new(dir.join(format!("{model}.onnx"))));
        engine.unwrap()
    };
    let (first, second) = (build(QUALITY), build(LIGHT));
    let run = move || {
        let mut t = 0usize;
        let mut peak = |pump: &mut HopPump<LiveEngine>| {
            let tone: [f32; HOP] = std::array::from_fn(|i| ((t + i) as f32 * 0.05).sin() * 0.25);
            let mut out = [f32::NAN; HOP];
            pump.pump(&tone, &mut out, 1, 1).unwrap();
            t += HOP;
            out.iter().fold(0f32, |m, s| m.max(s.abs()))
        };
        let mut pump = HopPump::new(first, None);
        pump.set_attn_db(100.0);
        pump.set_mode(Mode::Mute);
        assert!((0..20).all(|_| peak(&mut pump) == 0.0));
        let old = pump.swap_engine(second);
        assert!((0..20).all(|_| peak(&mut pump) == 0.0), "it stays muted");
        // The second engine did run meanwhile: the tone is there at once.
        pump.set_mode(Mode::Bypass);
        let heard = (0..40).map(|_| peak(&mut pump)).last().unwrap();
        assert!((0.24..0.26).contains(&heard), "{heard}");
        old
    };
    let sound = std::thread::Builder::new().stack_size(2 << 20).spawn(run);
    let old = sound.unwrap().join().unwrap();
    assert_eq!(old.live(), Tier::Quality);
}
