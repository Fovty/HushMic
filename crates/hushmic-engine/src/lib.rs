// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! HushMic's live engine around the denoiser, for any host: loading
//! ([`load`]), the adaptive engine and its overload ladder (issue #14), the
//! noise gate and the mute gate, the engine view (meter and Mic check tap),
//! and what runs per hop ([`pump`]).
//!
//! PipeWire asks for its output in the cycle that brings the input, on a
//! thread with a deadline: the inference worker and the alignment ledger
//! decouple the DSP from that (issue #10). They run in the LADSPA plugin
//! (`dpdfnet-ladspa`). On Windows nobody waits on the microphone's thread,
//! which calls the pump itself.
pub mod adaptive;
pub mod align;
pub mod gate;
pub mod ladder;
pub mod load;
pub mod log;
pub mod noise_gate;
pub mod os;
pub mod pump;
pub mod view;
#[cfg(unix)]
pub mod worker;

pub use adaptive::{AdaptiveEngine, RawDelay};
pub use align::{
    required_lead, Aligner, PopPlan, DESIGN_QUANTUM, OUTPUT_LEAD, PLUGIN_LATENCY_SAMPLES,
    STALL_HEADROOM,
};
pub use ladder::{Event, Ladder, Pinned, Policy, ShadowKind, Step, Tier};
pub use load::{init_engine, EngineConfig, LiveEngine, LoadError};
#[cfg(unix)]
pub use os::linux::{RtOutcome, RtRequest, RT_PRIORITY};
#[cfg(windows)]
pub use os::windows::ProAudio;
pub use pump::{EnginePanicked, HopEngine, HopPump};
pub use view::{EngineView, TapSlot};
#[cfg(unix)]
pub use worker::{WorkerHandle, RING_CAPACITY, RUN_GUARD_AFTER, RUN_GUARD_MIN_PARK};

use hushmic_denoiser::Mode;

/// LADSPA control value -> mode: round to nearest, clamp to 0..=2.
/// Non-finite values fall back to Process (the safe default).
pub fn mode_from_control(v: f32) -> Mode {
    if !v.is_finite() {
        return Mode::Process;
    }
    match v.round().clamp(0.0, 2.0) as u8 {
        1 => Mode::Bypass,
        2 => Mode::Mute,
        _ => Mode::Process,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_control_rounds_and_clamps() {
        assert_eq!(mode_from_control(0.0), Mode::Process);
        assert_eq!(mode_from_control(0.4), Mode::Process);
        assert_eq!(mode_from_control(0.6), Mode::Bypass);
        assert_eq!(mode_from_control(1.0), Mode::Bypass);
        assert_eq!(mode_from_control(2.0), Mode::Mute);
        assert_eq!(mode_from_control(2.7), Mode::Mute);
        assert_eq!(mode_from_control(-3.0), Mode::Process);
        assert_eq!(mode_from_control(7.0), Mode::Mute);
        assert_eq!(mode_from_control(f32::NAN), Mode::Process);
    }
}
