//! The engine a file pass runs: the model and inference the Settings
//! choose, at full strength. Gentle, Medium and Strong are mixes of this
//! pass and the original (exact to float rounding, measured), so one pass
//! serves every strength, the hold and Save.

use crate::controller::{takes_onnx, Paths};
use hushmic_denoiser::{Denoiser, Inference, StreamDenoiser};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct EngineSpec {
    pub model: PathBuf,
    pub inference: Inference,
    /// ONNX Runtime is installed. Else there is the native engine or none,
    /// whatever `inference` says.
    pub onnx: bool,
}

impl EngineSpec {
    /// The model `id` (its file stem, as in the config) on what is
    /// installed.
    pub fn new(paths: &Paths, id: &str, inference: Inference) -> EngineSpec {
        EngineSpec {
            model: paths.model_path(id),
            inference: match paths.onnx_runs(id) {
                true => inference,
                false => Inference::Auto,
            },
            onnx: paths.has_onnx(),
        }
    }

    /// A fresh engine at Maximum (a new denoiser has no attenuation limit).
    pub fn build(&self) -> Result<StreamDenoiser, NoEngine> {
        let engine = if self.onnx {
            Denoiser::from_file_with(&self.model, self.inference)
                .map_err(|e| NoEngine::Failed(format!("{}: {e}", self.model.display())))
        } else {
            native_only(
                &self.model,
                hushmic_denoiser::native_supported,
                takes_onnx(),
            )
        };
        engine.map(StreamDenoiser::new)
    }
}

/// Why there is no engine, in plain words. The kinds are what helps: another
/// package, a new installation, or perhaps another try. Where ONNX Runtime is
/// installed it has its try after the native engine, and whatever went wrong
/// is `Failed`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoEngine {
    /// The Flatpak: not on this computer's processor.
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

/// The native engine or none: there is no ONNX Runtime to fall back to.
/// `supported`: the processor can run the engine. `takes_onnx`: else ONNX
/// Runtime helps, which could be installed.
fn native_only(
    model: &Path,
    supported: fn() -> bool,
    takes_onnx: bool,
) -> Result<Denoiser, NoEngine> {
    if !supported() {
        return Err(match takes_onnx {
            true => NoEngine::Failed(
                "this computer's processor has no AVX2 or no FMA: \
                 HushMic needs ONNX Runtime there, which is not installed"
                    .into(),
            ),
            false => NoEngine::Processor(
                "this computer's processor has no AVX2 or no FMA, \
                 which the Flatpak needs: use another package of HushMic"
                    .into(),
            ),
        });
    }
    Denoiser::native_from_file(model, Inference::NativeInt8).map_err(|e| match e {
        hushmic_denoiser::Error::Model(why) => NoEngine::Files(format!(
            "a part of HushMic is missing or damaged, install HushMic again ({why})"
        )),
        e => NoEngine::Failed(e.to_string()),
    })
}

/// Commit ONNX Runtime, if it is installed: the native engine's fallback,
/// and the engine on CPUs without AVX2. Fine when another caller already
/// did.
pub fn init_runtime(paths: &Paths) -> Result<(), String> {
    if !paths.has_onnx() {
        return Ok(());
    }
    hushmic_denoiser::init_runtime(&paths.dylib)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An install without ONNX Runtime, the models in `model_dir`.
    fn install(model_dir: PathBuf) -> Paths {
        Paths {
            plugin_so: PathBuf::new(),
            model_dir,
            dylib: PathBuf::new(),
        }
    }

    fn models() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models")
    }

    #[test]
    fn without_onnx_a_person_reads_what_is_wrong() {
        let spec = EngineSpec::new(&install(models()), "dpdfnet2_48khz_hr", Inference::Auto);
        let Err(NoEngine::Processor(e)) = native_only(&spec.model, || false, false) else {
            panic!("not the processor");
        };
        assert!(e.contains("processor") && e.contains("AVX2"), "{e}");
        assert!(e.contains("another package"), "{e}");
        assert!(!e.contains("dpdfnet"), "no file is to blame: {e}");
        assert!(!e.contains("ONNX"), "{e}");
        // where it can be installed, ONNX Runtime is what is missing
        let Err(NoEngine::Failed(e)) = native_only(&spec.model, || false, true) else {
            panic!("not ONNX Runtime");
        };
        assert!(e.contains("AVX2") && e.contains("ONNX Runtime"), "{e}");

        let nowhere = install(std::env::temp_dir().join("hushmic-no-models-here"));
        let spec = EngineSpec::new(&nowhere, "dpdfnet2_48khz_hr", Inference::Auto);
        let Err(NoEngine::Files(e)) = native_only(&spec.model, || true, true) else {
            panic!("not the files");
        };
        assert!(e.contains("install HushMic again"), "{e}");
        assert!(e.contains("dpdfnet2_48khz_hr.weights.f32"), "{e}");
        assert!(!e.contains("ONNX"), "{e}");
    }

    /// Whatever the settings ask for, and also when it cannot run.
    #[test]
    fn without_onnx_every_setting_runs_the_native_engine() {
        let there = models().join("dpdfnet2_48khz_hr.weights.f32").exists();
        let wanted = std::env::var("HUSHMIC_ASSERT_ASSETS").as_deref() == Ok("1");
        assert!(there || !wanted, "assets missing");
        if !there || !hushmic_denoiser::native_supported() {
            eprintln!("SKIP: no models, or a processor without AVX2 and FMA");
            return;
        }
        let paths = install(models());
        init_runtime(&paths).unwrap();
        for inference in [Inference::Auto, Inference::Onnx] {
            let engine = EngineSpec::new(&paths, "dpdfnet2_48khz_hr", inference)
                .build()
                .unwrap();
            let runs = engine.denoiser().engine();
            assert_eq!(runs, hushmic_denoiser::Engine::NativeInt8);
        }
        let nowhere = install(std::env::temp_dir().join("hushmic-no-models-here"));
        let e = EngineSpec::new(&nowhere, "dpdfnet2_48khz_hr", Inference::Onnx)
            .build()
            .err()
            .unwrap();
        assert!(matches!(e, NoEngine::Files(_)), "{e:?}");
        assert!(!e.to_string().contains("ONNX"), "one was looked for: {e}");
    }
}
