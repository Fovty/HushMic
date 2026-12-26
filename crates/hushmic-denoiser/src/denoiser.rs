// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

use crate::attn::AttnLimiter;
use crate::error::Error;
use crate::hold::{frame_db, VoiceHold};
use crate::mode::{GainRamp, Mode};
use crate::model::Model;
use crate::stft::{Analysis, Synthesis, HOP, SPEC_LEN};
use std::path::Path;

/// A streaming DPDFNet noise suppressor: 48 kHz mono, one 480-sample hop at a
/// time. `Send`, so the usual pattern is construct-at-init, move into the
/// audio thread. For arbitrary chunk sizes, wrap it in
/// [`StreamDenoiser`](crate::StreamDenoiser).
pub struct Denoiser {
    analysis: Analysis,
    synthesis: Synthesis,
    model: Model,
    state: Vec<f32>,
    spec: [f32; SPEC_LEN],
    spec_e: [f32; SPEC_LEN],
    state_out: Vec<f32>,
    attn: AttnLimiter,
    hold: VoiceHold,
    gain: GainRamp,
    mode: Mode,
    attn_limit_db: f32,
    /// Why a native engine was asked for but ONNX runs.
    #[cfg(feature = "native")]
    fallback_reason: Option<String>,
}

impl Denoiser {
    /// Load a DPDFNet model from a `.onnx` file.
    ///
    /// With the default `load-dynamic` feature, if no ONNX Runtime
    /// environment is committed yet one is resolved now: `ORT_DYLIB_PATH` if
    /// set and non-empty, else the platform soname (an executable-adjacent
    /// copy wins over the dlopen default search, mirroring ort). Apps that
    /// bundle their own runtime should call `init_runtime` first. Never
    /// panics on a missing/incompatible runtime — that is [`Error::Runtime`].
    /// (Static-linking builds skip all of this; ort brings its own runtime.)
    pub fn from_file(model_path: impl AsRef<Path>) -> Result<Denoiser, Error> {
        crate::runtime::ensure_runtime()?;
        let model = Model::load(model_path.as_ref()).map_err(Error::Model)?;
        Ok(Denoiser::with_model(model))
    }

    /// Load a DPDFNet model from in-memory bytes (e.g. `include_bytes!` or a
    /// download your app manages). Runtime handling as in [`Denoiser::from_file`].
    pub fn from_memory(model_bytes: &[u8]) -> Result<Denoiser, Error> {
        crate::runtime::ensure_runtime()?;
        let model = Model::from_memory(model_bytes).map_err(Error::Model)?;
        Ok(Denoiser::with_model(model))
    }

    /// Load a model file and run it on the engine `inference` selects
    /// (feature `native`). The native engine reads the packed weights
    /// `<model>.weights.f32` from the model's directory and checks them
    /// before use. Every native failure — a model file without a native
    /// build, missing or damaged weights, a CPU without AVX2/FMA —
    /// falls back to ONNX; [`Denoiser::fallback_reason`] then says why.
    /// When ONNX cannot run either, the error is that of
    /// [`Denoiser::from_file`] with the native engine's reason before it.
    ///
    /// The native engine needs neither ONNX Runtime nor the `.onnx` file:
    /// without the file the model is recognized by its name
    /// (`dpdfnet8_48khz_hr.onnx`, `dpdfnet2_48khz_hr.onnx`). ONNX Runtime is
    /// looked for only when ONNX has to run, as in `from_file`.
    ///
    /// The native engine keeps kernel scratch on the stack: the thread that
    /// calls [`Denoiser::process_hop`] needs at least 1 MiB of it (Rust's
    /// spawned threads get 2 MiB unless `RUST_MIN_STACK` says otherwise).
    #[cfg(feature = "native")]
    pub fn from_file_with(
        model_path: impl AsRef<Path>,
        inference: crate::Inference,
    ) -> Result<Denoiser, Error> {
        let model_path = model_path.as_ref();
        if inference == crate::Inference::Onnx {
            return Denoiser::from_file(model_path);
        }
        match crate::native::NativeModel::load(model_path, inference) {
            Ok((m, init_state)) => Ok(Denoiser::with_model(Model::native(m, init_state))),
            Err(why) => {
                let why = why.to_string();
                let mut d = Denoiser::from_file(model_path).map_err(|e| {
                    let both = |e: String| format!("native engine: {why}; ONNX: {e}");
                    match e {
                        Error::Runtime(m) => Error::Runtime(both(m)),
                        Error::Model(m) => Error::Model(both(m)),
                        Error::Inference(m) => Error::Inference(both(m)),
                    }
                })?;
                d.fallback_reason = Some(why);
                Ok(d)
            }
        }
    }

    /// [`Denoiser::from_file_with`] without the ONNX fallback: the native
    /// engine, or [`Error::Model`] with the reason it cannot run
    /// ([`Error::Runtime`] when neither the processor nor a file is to blame,
    /// but the engine could not be created). It never touches ONNX Runtime,
    /// for a caller that has to set the runtime up itself before falling
    /// back, or that has none (feature `native`).
    #[cfg(feature = "native")]
    pub fn native_from_file(
        model_path: impl AsRef<Path>,
        inference: crate::Inference,
    ) -> Result<Denoiser, Error> {
        crate::native::NativeModel::load(model_path.as_ref(), inference)
            .map(|(m, init_state)| Denoiser::with_model(Model::native(m, init_state)))
    }

    /// The engine this instance runs on (feature `native`).
    #[cfg(feature = "native")]
    pub fn engine(&self) -> crate::Engine {
        self.model.engine()
    }

    /// The kernel set the native engine picked when it was created:
    /// `"avx-vnni"` on CPUs with AVX-VNNI (when the build has those
    /// kernels), else `"avx2"`. `None` on ONNX (feature `native`).
    #[cfg(feature = "native")]
    pub fn native_kernels(&self) -> Option<&'static str> {
        self.model.native_kernels()
    }

    /// Why this instance runs ONNX although [`Denoiser::from_file_with`]
    /// asked for a native engine (feature `native`); `None` when it got the
    /// engine it asked for.
    #[cfg(feature = "native")]
    pub fn fallback_reason(&self) -> Option<&str> {
        self.fallback_reason.as_deref()
    }

    fn with_model(model: Model) -> Denoiser {
        let state = model.init_state.clone();
        let state_out = vec![0f32; model.state_size];
        let hold = VoiceHold::new(model.state_size);
        Denoiser {
            analysis: Analysis::new(),
            synthesis: Synthesis::new(),
            model,
            state,
            spec: [0f32; SPEC_LEN],
            spec_e: [0f32; SPEC_LEN],
            state_out,
            attn: AttnLimiter::new(),
            hold,
            gain: GainRamp::new(),
            mode: Mode::Process,
            attn_limit_db: f32::INFINITY,
            #[cfg(feature = "native")]
            fallback_reason: None,
        }
    }

    /// Clear all stream state (STFT rings, recurrent model state, ramps) for
    /// a fresh session. Configuration survives: the current [`Mode`] and
    /// attenuation limit stay in force — in particular, a `Denoiser` reset
    /// while muted stays silent from the very first sample.
    pub fn reset(&mut self) {
        self.analysis.reset();
        self.synthesis.reset();
        self.state.clear();
        self.state.extend_from_slice(&self.model.init_state);
        self.attn.reset();
        self.hold.after_reset(&mut self.state);
        self.gain.reset_to(self.mode == Mode::Mute);
    }

    /// Keep to the talker the model last passed (off by default). The
    /// model tells the talker from other voices by its memory of the last
    /// seconds; after a pause of about ten seconds, or under a far voice
    /// that does not stop, that memory fades and a voice from across the
    /// room comes through. On, the memory of the last passed speech is put
    /// back every two seconds while the model lets nothing through, so far
    /// voices stay out. The price: a voice quieter than the talker's (a
    /// guest beside them) starts cut and stays a few dB lower, more so on
    /// the light model. For a live microphone with one talker; leave it
    /// off for recordings of several people. Survives [`Denoiser::reset`];
    /// turning it off forgets the talker.
    pub fn set_voice_hold(&mut self, on: bool) {
        self.hold.set_on(on);
    }

    /// Whether [`Denoiser::set_voice_hold`] is on.
    pub fn voice_hold(&self) -> bool {
        self.hold.is_on()
    }

    /// Cap how deep suppression may go by blending the latency-aligned noisy
    /// signal back in: `0.0` disables suppression entirely (you get the
    /// aligned input back), values up to ~100 allow progressively deeper
    /// suppression, and `>= 200` or non-finite means unlimited (pure model
    /// output). A fresh `Denoiser` defaults to unlimited.
    pub fn set_attenuation_limit_db(&mut self, db: f32) {
        self.attn_limit_db = db;
        self.attn.set_db(db);
    }

    /// The last value passed to [`Denoiser::set_attenuation_limit_db`]
    /// (`f32::INFINITY` — unlimited — on a fresh instance).
    pub fn attenuation_limit_db(&self) -> f32 {
        self.attn_limit_db
    }

    /// The engine keeps running in every mode (state stays warm, transitions
    /// are instant); bypass and mute only change what leaves it.
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.attn.set_bypass(mode == Mode::Bypass);
        self.gain.set_muted(mode == Mode::Mute);
    }

    /// The current [`Mode`].
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Algorithmic latency of the process path in samples: input at sample
    /// `n` shapes output at sample `n + latency_samples()`. Equals
    /// [`LATENCY_SAMPLES`](crate::LATENCY_SAMPLES) for the shipped DPDFNet
    /// models; an instance method so future models with different group
    /// delays stay API-compatible.
    pub fn latency_samples(&self) -> usize {
        crate::LATENCY_SAMPLES
    }

    /// Process exactly one hop. `output` is ALWAYS filled, even on `Err`: a
    /// transient model failure feeds a zero frame through the attenuation
    /// delay line and the OLA synthesis instead of skipping them, so every
    /// ring stays in lockstep with the analysis ring and the next good frame
    /// reconstructs correctly (skipping would desynchronize the overlap-add
    /// by one hop for good).
    pub fn process_hop(
        &mut self,
        input: &[f32; HOP],
        output: &mut [f32; HOP],
    ) -> Result<(), Error> {
        self.analysis.push_hop(input, &mut self.spec);
        let result = self.model.run(
            &self.spec,
            &self.state,
            &mut self.spec_e,
            &mut self.state_out,
        );
        match &result {
            Ok(()) => {
                std::mem::swap(&mut self.state, &mut self.state_out);
                if self.hold.is_on() {
                    self.hold.after_hop(&mut self.state, frame_db(&self.spec_e));
                }
            }
            Err(_) => {
                // Keep the recurrent state as-is (last good frame) and emit a
                // zero spectrum; attn.apply below still blends in the delayed
                // noisy floor, so a capped limiter degrades to quiet passthrough
                // rather than a hard dropout.
                self.spec_e = [0f32; SPEC_LEN];
            }
        }
        self.attn.apply(&self.spec, &mut self.spec_e); // blend noisy floor / bypass mix
        self.synthesis.add_frame(&self.spec_e, output);
        self.gain.process(output); // mute ramp, after synthesis
        result.map_err(Error::Inference)
    }
}
