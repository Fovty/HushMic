// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The engine a file pass runs: the model and inference the Settings
//! choose, at full strength. Gentle, Medium and Strong are mixes of this
//! pass and the original (exact to float rounding, measured), so one pass
//! serves every strength, the hold and Save.

use hushmic_denoiser::{Denoiser, Inference, StreamDenoiser};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct EngineSpec {
    pub model: PathBuf,
    pub inference: Inference,
}

impl EngineSpec {
    /// The model `id` (its file stem, as in the config) in `model_dir`.
    pub fn new(model_dir: &Path, id: &str, inference: Inference) -> EngineSpec {
        EngineSpec {
            model: model_dir.join(format!("{id}.onnx")),
            inference,
        }
    }

    /// A fresh engine at Maximum (a new denoiser has no attenuation limit).
    pub fn build(&self) -> Result<StreamDenoiser, NoEngine> {
        #[cfg(unix)]
        let engine = Denoiser::from_file_with(&self.model, self.inference)
            .map_err(|e| NoEngine::Failed(format!("{}: {e}", self.model.display())));
        #[cfg(windows)]
        let engine = native_only(&self.model, hushmic_denoiser::native_supported);
        engine.map(StreamDenoiser::new)
    }
}

/// Why there is no engine, in plain words. The kinds are what helps: nothing,
/// a new installation, or perhaps another try. The first two are said on
/// Windows only; on Linux ONNX Runtime has its try after the native engine,
/// and whatever went wrong is `Failed`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoEngine {
    /// This computer's processor can't run it.
    Processor(String),
    /// A file of HushMic's own is missing or damaged.
    Files(String),
    Failed(String),
}

impl std::fmt::Display for NoEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NoEngine::Processor(why) | NoEngine::Files(why) | NoEngine::Failed(why) => {
                f.write_str(why)
            }
        }
    }
}

/// The native engine or none: all there is on Windows, whatever `inference`
/// says. HushMic brings no ONNX Runtime there, and the one in System32 is
/// Windows' own and too old for the models, so nothing may look for one.
/// `supported`: the processor can run the engine.
#[cfg(any(windows, test))]
fn native_only(model: &Path, supported: fn() -> bool) -> Result<Denoiser, NoEngine> {
    if !supported() {
        return Err(NoEngine::Processor(
            "this computer's processor has no AVX2 or no FMA, \
             and HushMic cannot clean sound without them"
                .into(),
        ));
    }
    Denoiser::native_from_file(model, Inference::NativeInt8).map_err(|e| match e {
        hushmic_denoiser::Error::Model(why) => NoEngine::Files(format!(
            "a part of HushMic is missing or damaged, install HushMic again ({why})"
        )),
        e => NoEngine::Failed(e.to_string()),
    })
}

/// Commit ONNX Runtime from `dylib`: the native engine's fallback, and the
/// engine on CPUs without AVX2. Fine when another caller already did.
#[cfg(unix)]
pub fn init_runtime(dylib: &Path) -> Result<(), String> {
    hushmic_denoiser::init_runtime(dylib)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Nothing to do: HushMic has no ONNX Runtime on Windows ([`native_only`]).
#[cfg(windows)]
pub fn init_runtime(_dylib: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn models() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models")
    }

    #[test]
    fn without_onnx_a_person_reads_what_is_wrong() {
        let spec = EngineSpec::new(&models(), "dpdfnet2_48khz_hr", Inference::Auto);
        let Err(NoEngine::Processor(e)) = native_only(&spec.model, || false) else {
            panic!("not the processor");
        };
        assert!(e.contains("processor") && e.contains("AVX2"), "{e}");
        assert!(!e.contains("dpdfnet"), "no file is to blame: {e}");

        let nowhere = std::env::temp_dir().join("hushmic-no-models-here");
        let spec = EngineSpec::new(&nowhere, "dpdfnet2_48khz_hr", Inference::Auto);
        let Err(NoEngine::Files(e)) = native_only(&spec.model, || true) else {
            panic!("not the files");
        };
        assert!(e.contains("install HushMic again"), "{e}");
        assert!(e.contains("dpdfnet2_48khz_hr.weights.f32"), "{e}");
        assert!(!e.contains("ONNX"), "{e}");
    }

    /// Whatever the settings ask for, and also when it cannot run.
    #[cfg(windows)]
    #[test]
    fn on_windows_every_setting_runs_the_native_engine() {
        let there = models().join("dpdfnet2_48khz_hr.weights.f32").exists();
        let wanted = std::env::var("HUSHMIC_ASSERT_ASSETS").as_deref() == Ok("1");
        assert!(there || !wanted, "assets missing");
        if !there || !hushmic_denoiser::native_supported() {
            eprintln!("SKIP: no models, or a processor without AVX2 and FMA");
            return;
        }
        init_runtime(Path::new("onnxruntime.dll")).unwrap();
        for inference in [Inference::Auto, Inference::Onnx] {
            let engine = EngineSpec::new(&models(), "dpdfnet2_48khz_hr", inference)
                .build()
                .unwrap();
            let runs = engine.denoiser().engine();
            assert_eq!(runs, hushmic_denoiser::Engine::NativeInt8);
        }
        let nowhere = std::env::temp_dir().join("hushmic-no-models-here");
        let e = EngineSpec::new(&nowhere, "dpdfnet2_48khz_hr", Inference::Onnx)
            .build()
            .err()
            .unwrap();
        assert!(matches!(e, NoEngine::Files(_)), "{e:?}");
        assert!(!e.to_string().contains("ONNX"), "one was looked for: {e}");
    }
}
