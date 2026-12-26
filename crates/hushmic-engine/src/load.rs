// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Loading the live engine: which models run, on what, under which policy,
//! and what the log says about it.
//!
//! The host fills an [`EngineConfig`] from what it was told: the LADSPA
//! plugin from its environment, the sound process on Windows from the app's
//! settings. Nothing in this crate reads the environment.

use crate::adaptive::AdaptiveEngine;
use crate::ladder::{Ladder, Pinned, Policy, Tier};
use crate::log::contract_line;
#[cfg(feature = "native")]
use hushmic_denoiser::Inference;
use hushmic_denoiser::{Denoiser, RuntimeInit};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// What a host runs per hop: the denoisers under the overload ladder. It can
/// be built on one thread and run on another; the one that runs it needs at
/// least 1 MiB of stack (see `Denoiser::from_file_with`).
pub type LiveEngine = AdaptiveEngine<Denoiser, Box<dyn Policy>>;

/// What to load. [`EngineConfig::new`] gives the usual one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineConfig {
    /// The main model (`….onnx`). The native engine reads the weights next to
    /// it (`….weights.f32`) and does without the ONNX file.
    pub model: PathBuf,
    /// The light model, the main one's fallback under CPU pressure (issue
    /// #14). None: the one next to the main model, if there is one.
    pub fallback_model: Option<PathBuf>,
    /// The engine asked for. `Err` is a word that names none, with the reason
    /// ONNX runs instead. Without [`EngineConfig::ort_dylib`] it does not
    /// matter: there is only the native engine then.
    #[cfg(feature = "native")]
    pub inference: Result<Inference, String>,
    /// ONNX Runtime's library. None: the native engine or an error; no ONNX
    /// Runtime is looked for, let alone loaded. (Windows has one of its own
    /// in System32, too old for the models.)
    pub ort_dylib: Option<PathBuf>,
    /// Stay on one tier: `quality`, `light` or `passthrough`.
    pub tier_pin: Option<String>,
    /// The ladder's first wait before it tries a better tier again, in hops.
    pub dwell_hops: Option<u32>,
    /// See `Denoiser::set_voice_hold`.
    pub voice_hold: bool,
    /// Log the ladder's state (see [`AdaptiveEngine::set_debug`]).
    pub debug: bool,
}

impl EngineConfig {
    /// The native engine for `model`, the light model from next to it, and
    /// the ladder free to choose.
    pub fn new(model: impl Into<PathBuf>) -> EngineConfig {
        EngineConfig {
            model: model.into(),
            fallback_model: None,
            #[cfg(feature = "native")]
            inference: Ok(Inference::Auto),
            ort_dylib: None,
            tier_pin: None,
            dwell_hops: None,
            voice_hold: false,
            debug: false,
        }
    }
}

/// Why there is no engine. The text says what is wrong in the log's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// This processor cannot run the native engine (it needs AVX2 and FMA),
    /// and there is no other engine here.
    Processor(String),
    /// The model or its weights are missing, damaged or not the ones this
    /// build knows.
    File(String),
    Other(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Processor(why) | LoadError::File(why) | LoadError::Other(why) => {
                f.write_str(why)
            }
        }
    }
}

impl std::error::Error for LoadError {}

impl From<hushmic_denoiser::Error> for LoadError {
    fn from(e: hushmic_denoiser::Error) -> LoadError {
        match e {
            hushmic_denoiser::Error::Model(why) => LoadError::File(why),
            e => LoadError::Other(e.to_string()),
        }
    }
}

#[cfg(feature = "native")]
impl LoadError {
    /// The same kind, `text` made of the one it had.
    fn reworded(self, text: impl FnOnce(&str) -> String) -> LoadError {
        match self {
            LoadError::Processor(why) => LoadError::Processor(text(&why)),
            LoadError::File(why) => LoadError::File(text(&why)),
            LoadError::Other(why) => LoadError::Other(text(&why)),
        }
    }
}

/// Which tiers a main model file and an optional light engine yield, and
/// which slot the main model occupies. The file name decides: a main model
/// named `dpdfnet2*` IS the light tier, so the ladder is `[Light, Raw]`.
fn plan_tiers(main: &Path, light_loaded: bool) -> (Vec<Tier>, Tier) {
    let main_is_light = main
        .file_name()
        .and_then(|f| f.to_str())
        .is_some_and(|f| f.starts_with("dpdfnet2"));
    if main_is_light {
        (vec![Tier::Light, Tier::Raw], Tier::Light)
    } else if light_loaded {
        (vec![Tier::Quality, Tier::Light, Tier::Raw], Tier::Quality)
    } else {
        (vec![Tier::Quality, Tier::Raw], Tier::Quality)
    }
}

/// File stem of the light model, the fallback tier under CPU pressure.
const LIGHT_MODEL: &str = "dpdfnet2_48khz_hr";

/// Where the light model comes from, before any file is touched.
#[derive(Debug, PartialEq)]
enum LightModel {
    /// The main model already is the light one: no fallback model.
    None,
    /// `HUSHMIC_DSP_TIER=quality` pins the engine to the main model: the
    /// light one would never run, so it is not loaded (issue #36).
    Unused,
    /// Named by the host (`HUSHMIC_FALLBACK_MODEL_PATH`; the HushMic app
    /// sets it).
    Named(PathBuf),
    /// No host named one: the light model's file next to the main model,
    /// with the main model's extension. Hosts that set no variables
    /// (EasyEffects) get the light tier this way.
    Sibling(PathBuf),
}

/// `named` is `HUSHMIC_FALLBACK_MODEL_PATH`; unset or empty means "find
/// it". A named path always wins, so a host can still point the plugin at
/// another file. `pin` is `HUSHMIC_DSP_TIER`.
fn light_model(named: Option<&Path>, main: &Path, pin: Option<&str>) -> LightModel {
    if plan_tiers(main, false).1 == Tier::Light {
        return LightModel::None;
    }
    if pin == Some("quality") {
        return LightModel::Unused;
    }
    if let Some(p) = named.filter(|p| !p.as_os_str().is_empty()) {
        return LightModel::Named(p.to_path_buf());
    }
    let file = match main.extension() {
        Some(ext) => {
            let mut f = std::ffi::OsString::from(format!("{LIGHT_MODEL}."));
            f.push(ext);
            f
        }
        None => LIGHT_MODEL.into(),
    };
    LightModel::Sibling(main.with_file_name(file))
}

/// `HUSHMIC_DSP_TIER=quality|light|passthrough` pins the policy; a word
/// that names a tier this ladder does not have is ignored with a log line.
fn pinned_tier(value: Option<&str>, tiers: &[Tier]) -> Option<Tier> {
    let v = value?;
    let tier = match v {
        "quality" => Some(Tier::Quality),
        "light" => Some(Tier::Light),
        "passthrough" => Some(Tier::Raw),
        _ => None,
    };
    match tier {
        Some(t) if tiers.contains(&t) => Some(t),
        _ => {
            contract_line(&format!(
                "HUSHMIC_DSP_TIER={v} ignored (not one of this chain's tiers)"
            ));
            None
        }
    }
}

/// What a loaded denoiser runs on, as the contract line names it: `onnx`,
/// or `native w7a8` plus the kernel set the runtime picked (`avx-vnni` or
/// `avx2`). No parentheses: those hold the reason ONNX runs.
#[cfg(feature = "native")]
pub fn engine_label(d: &Denoiser) -> String {
    match d.native_kernels() {
        Some(kernels) => format!("{} {kernels}", d.engine()),
        None => d.engine().to_string(),
    }
}

/// The inference contract line for one model: `inference: native w7a8 avx2
/// for <model>` or `inference: onnx (<reason>) for <model>`. The app parses it
/// for `status` and `--doctor`; it must never start with `engine: `, which
/// is the tier contract.
pub fn inference_line(model: &str, engine: &str, reason: Option<&str>) -> String {
    match reason {
        Some(why) => format!("inference: {engine} ({why}) for {model}"),
        None => format!("inference: {engine} for {model}"),
    }
}

fn model_name(path: &Path) -> &str {
    path.file_stem().and_then(|f| f.to_str()).unwrap_or("?")
}

/// Load one model. With an ONNX Runtime at hand: on the engine asked for,
/// where every native failure falls back to ONNX. Without: on the native
/// engine or not at all. One contract line per model says what runs and, for
/// ONNX, why.
#[cfg(feature = "native")]
fn load_denoiser(path: &Path, cfg: &EngineConfig) -> Result<Denoiser, LoadError> {
    match &cfg.ort_dylib {
        Some(dylib) => load_with(path, cfg.inference.clone(), &|| bring_up_runtime(dylib)),
        None => load_native(path, hushmic_denoiser::native_supported),
    }
}

#[cfg(not(feature = "native"))]
fn load_denoiser(path: &Path, cfg: &EngineConfig) -> Result<Denoiser, LoadError> {
    const WHY: &str = "built without the native engine";
    let Some(dylib) = &cfg.ort_dylib else {
        return Err(LoadError::Other(WHY.into()));
    };
    bring_up_runtime(dylib)?;
    let d = Denoiser::from_file(path)?;
    contract_line(&inference_line(model_name(path), "onnx", Some(WHY)));
    Ok(d)
}

/// The native engine and nothing else. `supported`: the processor can run it
/// (tests put another answer in).
#[cfg(feature = "native")]
fn load_native(path: &Path, supported: fn() -> bool) -> Result<Denoiser, LoadError> {
    if !supported() {
        return Err(LoadError::Processor(
            "this processor lacks AVX2 or FMA, which the native engine needs".into(),
        ));
    }
    let d = Denoiser::native_from_file(path, Inference::NativeInt8)?;
    contract_line(&inference_line(model_name(path), &engine_label(&d), None));
    Ok(d)
}

/// Brings ONNX Runtime up; called before a model is loaded on ONNX, never
/// for one that runs natively.
#[cfg(feature = "native")]
type Runtime<'a> = dyn Fn() -> Result<(), LoadError> + 'a;

/// Load one model on the engine asked for, for tests and tools that brought
/// ONNX Runtime up themselves.
#[cfg(all(feature = "native", unix))]
pub fn load_denoiser_with(
    path: &Path,
    requested: Result<Inference, String>,
) -> Result<Denoiser, String> {
    load_with(path, requested, &|| Ok(())).map_err(|e| e.to_string())
}

#[cfg(feature = "native")]
fn load_with(
    path: &Path,
    requested: Result<Inference, String>,
    runtime: &Runtime,
) -> Result<Denoiser, LoadError> {
    let asked_onnx = matches!(requested, Ok(Inference::Onnx));
    let native = match requested {
        Ok(Inference::Onnx) => Err("requested".to_owned()),
        Ok(i) => Denoiser::native_from_file(path, i).map_err(|e| e.to_string()),
        Err(why) => Err(why),
    };
    let (d, reason) = match native {
        Ok(d) => (d, None),
        Err(why) => {
            let d = runtime()
                .and_then(|()| Ok(Denoiser::from_file(path)?))
                .map_err(|e| {
                    e.reworded(|e| match asked_onnx {
                        true => format!("ONNX: {e}"),
                        false => format!("native engine: {why}; ONNX: {e}"),
                    })
                })?;
            (d, Some(why))
        }
    };
    contract_line(&inference_line(
        model_name(path),
        &engine_label(&d),
        reason.as_deref(),
    ));
    Ok(d)
}

fn build_policy(tiers: &[Tier], cfg: &EngineConfig) -> Box<dyn Policy> {
    if let Some(t) = pinned_tier(cfg.tier_pin.as_deref(), tiers) {
        return Box::new(Pinned(t));
    }
    let mut ladder = Ladder::new(tiers);
    if let Some(hops) = cfg.dwell_hops {
        ladder = ladder.with_dwell_base(hops);
    }
    Box::new(ladder)
}

/// The runtime this library committed, when it was this library (the first
/// instance in the process; later ones find it already committed).
static OUR_RUNTIME: OnceLock<String> = OnceLock::new();

/// What to say when an instance finds a runtime already committed: nothing
/// when it is the one this library loaded for the same path, otherwise which
/// runtime is in use instead of the requested one.
fn runtime_note(ours: Option<&str>, requested: &str) -> Option<String> {
    match ours {
        Some(p) if p == requested => None,
        Some(p) => Some(format!(
            "ONNX Runtime from {p} is already in use in this process; {requested} was not loaded"
        )),
        None => Some(format!(
            "another component of this process set up ONNX Runtime first; it is used \
             instead of {requested}"
        )),
    }
}

/// Bring up the host's ONNX Runtime. The commit is gated on the path it
/// named: a failed init must never fall through to a random system
/// libonnxruntime replacing the pinned bundled one, so no `Denoiser`
/// constructor that needs the runtime (whose implicit resolution would try
/// exactly that) is ever reached without this having succeeded.
fn bring_up_runtime(dylib: &Path) -> Result<(), LoadError> {
    let requested = dylib.display().to_string();
    match hushmic_denoiser::init_runtime(dylib)? {
        RuntimeInit::AlreadyInitialized => {
            if let Some(note) = runtime_note(OUR_RUNTIME.get().map(String::as_str), &requested) {
                contract_line(&format!("note: {note}"));
            }
        }
        RuntimeInit::Committed => {
            let _ = OUR_RUNTIME.set(requested);
        }
        // RuntimeInit is non_exhaustive: any future variant still means "a
        // runtime is committed", so proceeding is the right default.
        _ => {}
    }
    Ok(())
}

/// Whether there is something to load for the model at `path`: its ONNX
/// file where ONNX can run, or the native engine's weights next to where
/// that would be, unless ONNX is asked for.
fn model_present(path: &Path, cfg: &EngineConfig) -> bool {
    let onnx = cfg.ort_dylib.is_some();
    #[cfg(feature = "native")]
    let weights = !(onnx && cfg.inference == Ok(Inference::Onnx))
        && path.with_extension("weights.f32").exists();
    #[cfg(not(feature = "native"))]
    let weights = false;
    (onnx && path.exists()) || weights
}

/// Load the model(s); an error is the main model's.
///
/// The light model (see `light_model`) is the adaptive engine's fallback
/// under CPU pressure (issue #14); without it overload goes straight to
/// unfiltered audio. Loading it costs memory and init time in every
/// instance, not CPU: it only runs while the ladder trials or uses it. A
/// chain pinned to the main model does not load it. Both loads happen here,
/// on the caller's thread, and both go through `load_denoiser`, so both
/// tiers run on the selected engine. ONNX Runtime is loaded only when a
/// model needs it: with both on the native engine it may be missing, and so
/// may the ONNX files (#36).
pub fn init_engine(cfg: &EngineConfig) -> Result<LiveEngine, LoadError> {
    if cfg.voice_hold {
        contract_line("voice hold: on");
    }
    let load = |path: &Path| {
        let mut d = load_denoiser(path, cfg)?;
        d.set_voice_hold(cfg.voice_hold);
        Ok::<Denoiser, LoadError>(d)
    };
    let main = load(&cfg.model)?;
    // The comparison is by canonical path so a symlinked or differently
    // spelled duplicate of the main model is not loaded twice as the
    // "light" tier.
    let same_file = |p: &PathBuf| {
        let canon = |q: &Path| q.canonicalize().unwrap_or_else(|_| q.to_path_buf());
        canon(p) == canon(&cfg.model)
    };
    let light_path = match light_model(
        cfg.fallback_model.as_deref(),
        &cfg.model,
        cfg.tier_pin.as_deref(),
    ) {
        LightModel::None => None,
        LightModel::Unused => {
            contract_line("HUSHMIC_DSP_TIER=quality: the light model is not loaded");
            None
        }
        LightModel::Named(p) => Some(p),
        LightModel::Sibling(p) if same_file(&p) => {
            contract_line(&format!(
                "{} is the main model itself; no light model to fall back to",
                p.display()
            ));
            None
        }
        LightModel::Sibling(p) if model_present(&p, cfg) => {
            contract_line(&format!(
                "light model: {} (next to the main model)",
                p.display()
            ));
            Some(p)
        }
        LightModel::Sibling(p) => {
            contract_line(&format!(
                "no light model at {}; under CPU overload the audio passes unfiltered",
                p.display()
            ));
            None
        }
    };
    let light = light_path
        .filter(|p| !same_file(p))
        .and_then(|p| match load(&p) {
            Ok(d) => Some(d),
            Err(e) => {
                contract_line(&format!("light model unavailable: {e}"));
                None
            }
        });
    let (tiers, main_tier) = plan_tiers(&cfg.model, light.is_some());
    let (quality, light) = match main_tier {
        Tier::Light => (None, Some(main)),
        _ => (Some(main), light),
    };
    let mut engine = AdaptiveEngine::new(quality, light, build_policy(&tiers, cfg));
    engine.set_debug(cfg.debug);
    Ok(engine)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers_follow_the_main_model_name_and_light_load() {
        let q = Path::new("/x/dpdfnet8_48khz_hr.onnx");
        let l = Path::new("/x/dpdfnet2_48khz_hr.onnx");
        assert_eq!(
            plan_tiers(q, true),
            (vec![Tier::Quality, Tier::Light, Tier::Raw], Tier::Quality)
        );
        assert_eq!(
            plan_tiers(q, false),
            (vec![Tier::Quality, Tier::Raw], Tier::Quality)
        );
        assert_eq!(
            plan_tiers(l, false),
            (vec![Tier::Light, Tier::Raw], Tier::Light)
        );
        assert_eq!(
            plan_tiers(l, true),
            (vec![Tier::Light, Tier::Raw], Tier::Light)
        );
    }

    #[test]
    fn runtime_note_only_when_the_runtime_is_not_ours() {
        // Every instance after the first (EasyEffects: the right channel).
        assert_eq!(runtime_note(Some("/usr/lib/x.so"), "/usr/lib/x.so"), None);
        let other = runtime_note(Some("/a/x.so"), "/b/x.so").unwrap();
        assert!(
            other.contains("/a/x.so") && other.contains("/b/x.so"),
            "{other}"
        );
        let foreign = runtime_note(None, "/b/x.so").unwrap();
        assert!(foreign.contains("another component"), "{foreign}");
        assert!(!other.contains("bundled") && !foreign.contains("bundled"));
    }

    #[test]
    fn light_model_is_found_next_to_the_main_one_unless_named() {
        let q = Path::new("/usr/share/hushmic/models/dpdfnet8_48khz_hr.onnx");
        let sibling =
            LightModel::Sibling("/usr/share/hushmic/models/dpdfnet2_48khz_hr.onnx".into());
        // Unset and empty both mean "find it" (EasyEffects sets nothing).
        assert_eq!(light_model(None, q, None), sibling);
        assert_eq!(light_model(Some(Path::new("")), q, None), sibling);
        // A named path wins, existing or not.
        assert_eq!(
            light_model(Some(Path::new("/elsewhere/l.onnx")), q, None),
            LightModel::Named("/elsewhere/l.onnx".into())
        );
        // A light main model has no fallback, named or not.
        let l = Path::new("/m/dpdfnet2_48khz_hr.onnx");
        assert_eq!(light_model(None, l, None), LightModel::None);
        assert_eq!(light_model(Some(l), l, None), LightModel::None);
        // The sibling keeps the main model's extension, or has none.
        assert_eq!(
            light_model(None, Path::new("/m/custom.model"), None),
            LightModel::Sibling("/m/dpdfnet2_48khz_hr.model".into())
        );
        assert_eq!(
            light_model(None, Path::new("/m/custom"), None),
            LightModel::Sibling("/m/dpdfnet2_48khz_hr".into())
        );
        // A relative main model gets a relative sibling in the same place.
        assert_eq!(
            light_model(None, Path::new("dpdfnet8_48khz_hr.onnx"), None),
            LightModel::Sibling("dpdfnet2_48khz_hr.onnx".into())
        );
        // Pinned to the main model, the light one is not loaded, named or
        // not; any other pin keeps it (the ladder decides what it is for).
        assert_eq!(light_model(None, q, Some("quality")), LightModel::Unused);
        assert_eq!(
            light_model(Some(Path::new("/elsewhere/l.onnx")), q, Some("quality")),
            LightModel::Unused
        );
        assert_eq!(light_model(None, q, Some("light")), sibling);
        assert_eq!(light_model(None, q, Some("passthrough")), sibling);
        assert_eq!(light_model(None, l, Some("quality")), LightModel::None);
    }

    #[test]
    fn pinned_tier_must_exist_in_the_ladder() {
        let qlr = [Tier::Quality, Tier::Light, Tier::Raw];
        let lr = [Tier::Light, Tier::Raw];
        assert_eq!(pinned_tier(Some("light"), &qlr), Some(Tier::Light));
        assert_eq!(pinned_tier(Some("passthrough"), &lr), Some(Tier::Raw));
        assert_eq!(pinned_tier(Some("quality"), &lr), None);
        assert_eq!(pinned_tier(Some("bogus"), &qlr), None);
        assert_eq!(pinned_tier(None, &qlr), None);
    }

    #[test]
    fn the_pin_and_the_dwell_reach_the_policy() {
        let tiers = [Tier::Quality, Tier::Light, Tier::Raw];
        let policy = |tier_pin: Option<&str>, dwell_hops| {
            let cfg = EngineConfig {
                tier_pin: tier_pin.map(str::to_owned),
                dwell_hops,
                ..EngineConfig::new("m.onnx")
            };
            build_policy(&tiers, &cfg)
        };
        let ladder = || Ladder::new(&tiers);
        assert_eq!(policy(Some("light"), None).live(), Tier::Light);
        assert_eq!(policy(None, None).describe(), ladder().describe());
        assert_eq!(
            policy(None, Some(70)).describe(),
            ladder().with_dwell_base(70).describe()
        );
        assert_ne!(policy(None, Some(70)).describe(), ladder().describe());
    }

    /// Asked of the models: the log says what was wanted, not what they got.
    #[cfg(feature = "native")]
    #[test]
    fn the_voice_hold_reaches_both_models() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models");
        let model = dir.join("dpdfnet8_48khz_hr.onnx");
        let light = dir.join(format!("{LIGHT_MODEL}.onnx"));
        let there = [&model, &light].map(|m| m.with_extension("weights.f32").exists());
        let wanted = std::env::var("HUSHMIC_ASSERT_ASSETS").as_deref() == Ok("1");
        assert!(there == [true; 2] || !wanted, "no models in {dir:?}");
        if there != [true; 2] || !hushmic_denoiser::native_supported() {
            eprintln!("skipping: no models, or a processor without AVX2 and FMA");
            return;
        }
        for voice_hold in [true, false] {
            let cfg = EngineConfig {
                voice_hold,
                ..EngineConfig::new(&model)
            };
            let engine = init_engine(&cfg).unwrap();
            let held = engine.engines().map(|d| d.map(Denoiser::voice_hold));
            assert_eq!(held, [Some(voice_hold); 2]);
        }
    }

    #[cfg(feature = "native")]
    #[test]
    fn a_processor_that_cannot_is_told_from_files_that_are_not_there() {
        // The processor first: on one without AVX2 no file would help.
        let nowhere = Path::new("/nonexistent/dpdfnet8_48khz_hr.onnx");
        let e = load_native(nowhere, || false).err().unwrap();
        assert!(matches!(e, LoadError::Processor(_)), "{e:?}");
        assert!(e.to_string().contains("AVX2"), "{e}");
        let e = load_native(nowhere, || true).err().unwrap();
        assert!(matches!(e, LoadError::File(_)), "{e:?}");
        assert!(e.to_string().contains("native weights not installed"));
    }

    #[test]
    fn a_model_is_there_when_something_can_run_it() {
        let d = std::env::temp_dir().join(format!("hushmic-engine-files-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (graph, weights) = (d.join("a.onnx"), d.join("b.weights.f32"));
        std::fs::write(&graph, b"x").unwrap();
        std::fs::write(&weights, b"x").unwrap();
        let native = cfg!(feature = "native");
        let mut cfg = EngineConfig::new(&graph);
        assert!(!model_present(&d.join("a.onnx"), &cfg), "nothing runs it");
        assert_eq!(model_present(&d.join("b.onnx"), &cfg), native);
        cfg.ort_dylib = Some("/lib/libonnxruntime.so".into());
        assert!(model_present(&d.join("a.onnx"), &cfg));
        assert_eq!(model_present(&d.join("b.onnx"), &cfg), native);
        assert!(!model_present(&d.join("c.onnx"), &cfg));
        #[cfg(feature = "native")]
        {
            cfg.inference = Ok(Inference::Onnx);
            assert!(!model_present(&d.join("b.onnx"), &cfg), "ONNX asked for");
            cfg.ort_dylib = None;
            assert!(model_present(&d.join("b.onnx"), &cfg), "there is no ONNX");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn inference_lines_never_look_like_the_tier_contract() {
        assert_eq!(
            inference_line("dpdfnet8_48khz_hr", "native w7a8 avx-vnni", None),
            "inference: native w7a8 avx-vnni for dpdfnet8_48khz_hr"
        );
        assert_eq!(
            inference_line("dpdfnet2_48khz_hr", "onnx", Some("requested")),
            "inference: onnx (requested) for dpdfnet2_48khz_hr"
        );
        assert!(!inference_line("m", "onnx", None).starts_with("engine: "));
    }
}
