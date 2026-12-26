// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! One hop of the live chain, for whoever owns the thread: the PipeWire
//! worker (worker.rs) and the microphone's thread on Windows run this same
//! code.
//!
//! The owner brings the hop's input and how much of it still waits, and
//! passes the controls on; [`HopPump`] keeps the engine and what runs around
//! it on every hop: the lag reading, the noise gate and the engine view.

use crate::noise_gate::NoiseGate;
use crate::view::{hop_mode, mode_code, EngineView};
use hushmic_denoiser::{Denoiser, Mode, HOP};
use hushmic_shm::meter::{MODE_BYPASS, MODE_PASSTHROUGH};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::{Duration, Instant};

/// The seam between a host and the DSP: implemented by the real
/// [`Denoiser`] and by test fakes, so the whole threading/alignment
/// machinery is testable without ONNX Runtime or model files.
///
/// Contract (mirrors `Denoiser::process_hop`): `output` is ALWAYS
/// filled, even on `Err` — the stream must stay aligned through
/// transient failures.
pub trait HopEngine: Send + 'static {
    fn process_hop(&mut self, input: &[f32; HOP], output: &mut [f32; HOP]) -> Result<(), String>;
    fn reset(&mut self);
    fn set_mode(&mut self, mode: Mode);
    fn set_attenuation_limit_db(&mut self, db: f32);
    /// Overdue hops after allowing for a fresh host callback burst,
    /// smoothed over one callback. Default: ignored.
    fn set_lag_hops(&mut self, _hops: u32) {}
    /// The worker slept this long on purpose (the run guard) since the
    /// last hop: time the live path spent not producing, which the engine's
    /// cost model would otherwise not see. Default: ignored.
    fn note_pause(&mut self, _pause: Duration) {}
    /// The last hop passed the raw microphone through instead of filtering
    /// it (the adaptive engine's passthrough tier), so the meter shows it
    /// as unfiltered. Default: never.
    fn unfiltered(&self) -> bool {
        false
    }
}

impl HopEngine for Denoiser {
    fn process_hop(&mut self, input: &[f32; HOP], output: &mut [f32; HOP]) -> Result<(), String> {
        Denoiser::process_hop(self, input, output).map_err(|e| e.to_string())
    }
    fn reset(&mut self) {
        Denoiser::reset(self);
    }
    fn set_mode(&mut self, mode: Mode) {
        Denoiser::set_mode(self, mode);
    }
    fn set_attenuation_limit_db(&mut self, db: f32) {
        Denoiser::set_attenuation_limit_db(self, db);
    }
}

/// The longest host cycle the lag window looks back over, in hops (0.7 s).
/// A longer one counts as this long, so the window never grows.
pub(crate) const MAX_CYCLE_HOPS: usize = 69;

/// Raw lag readings over the last cycle's worth of hops. A cycle longer
/// than a hop hands over several at once, so the plain reading alternates;
/// the minimum is what the engine sees.
pub(crate) struct LagWindow(Vec<u32>);

impl Default for LagWindow {
    fn default() -> LagWindow {
        LagWindow(Vec::with_capacity(MAX_CYCLE_HOPS + 1))
    }
}

impl LagWindow {
    pub(crate) fn observe(&mut self, queued: usize, per_cycle: usize) -> u32 {
        let per_cycle = per_cycle.min(MAX_CYCLE_HOPS);
        let raw = queued.saturating_sub(1) as u32;
        // A complete fresh callback is occupancy, not overdue work.
        let overdue = queued.saturating_sub(per_cycle) as u32;
        if overdue >= crate::ladder::LAG_PANIC {
            self.0.clear();
        }
        self.0.push(raw);
        let excess = self.0.len().saturating_sub(per_cycle);
        self.0.drain(..excess);
        self.0.iter().copied().min().unwrap_or(raw).min(overdue)
    }
}

/// The engine panicked. It does not run again; [`HopPump::swap_engine`]
/// puts another one in its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnginePanicked;

/// See the module docs. Once it is made, nothing in it allocates, takes a lock
/// or waits, so a sound thread may do all of it. The exception is a log line:
/// it allocates, and without a sink ([`log::set_sink`]) it waits for stderr.
/// There is one for
/// - the first hop of a stream that fails,
/// - what the engine costs, once, after its first 500 hops,
/// - what the ladder decides ([`Event`]), and a reset that changes its tier.
///
/// [`log::set_sink`]: crate::log::set_sink
/// [`Event`]: crate::ladder::Event
pub struct HopPump<E: HopEngine> {
    view: Option<EngineView>,
    engine: E,
    gate: NoiseGate,
    lag: LagWindow,
    /// What the engine was told last, for the one that comes after it.
    attn_db: Option<f32>,
    mode: Option<Mode>,
    /// This session's first failed hop is in the log.
    err_logged: bool,
    panicked: bool,
}

impl<E: HopEngine> HopPump<E> {
    /// `view`: the meter and the Mic check tap to feed, if any. Its helper
    /// thread is the owner's to start ([`EngineView::spawn_tap_helper`]).
    pub fn new(engine: E, view: Option<EngineView>) -> HopPump<E> {
        HopPump {
            view,
            engine,
            gate: NoiseGate::new(),
            lag: LagWindow::default(),
            attn_db: None,
            mode: None,
            err_logged: false,
            panicked: false,
        }
    }

    pub fn engine(&self) -> &E {
        &self.engine
    }

    /// The strength from the next hop on.
    pub fn set_attn_db(&mut self, db: f32) {
        self.engine.set_attenuation_limit_db(db);
        self.attn_db = Some(db);
    }

    /// The mode from the next hop on.
    pub fn set_mode(&mut self, mode: Mode) {
        self.engine.set_mode(mode);
        self.mode = Some(mode);
    }

    /// The noise gate's threshold (dBFS, RMS) from the next hop on; none
    /// turns it off. Before a [`HopPump::reset`], not after it: the reset
    /// starts the gate closed or open by it.
    pub fn set_gate_db(&mut self, db: Option<f32>) {
        self.gate.set_threshold_db(db);
    }

    /// The stream starts over: nothing that was heard so far is left in
    /// what comes next. The controls stay.
    pub fn reset(&mut self) {
        self.lag.0.clear();
        self.engine.reset();
        self.gate.reset();
        if let Some(v) = self.view.as_mut() {
            v.discontinuity();
        }
        self.err_logged = false; // a fresh session logs its own first failure
    }

    /// See [`HopEngine::note_pause`].
    pub fn note_pause(&mut self, pause: Duration) {
        self.engine.note_pause(pause);
    }

    /// Run one hop. `queued`: the hops that wait, this one counted.
    /// `per_cycle`: how many the host hands over at once (at least 1). More
    /// waiting than that explains is lag, which the ladder acts on.
    ///
    /// Returns the time the engine took, without the gate and the view.
    /// After a panic `output` is silence.
    pub fn pump(
        &mut self,
        input: &[f32; HOP],
        output: &mut [f32; HOP],
        queued: usize,
        per_cycle: usize,
    ) -> Result<Duration, EnginePanicked> {
        if self.panicked {
            output.fill(0.0);
            return Err(EnginePanicked);
        }
        self.engine
            .set_lag_hops(self.lag.observe(queued, per_cycle));
        let started = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| self.engine.process_hop(input, output)));
        let took = started.elapsed();
        match result {
            Ok(Ok(())) => {}
            Ok(Err(msg)) => {
                // The engine contract fills `output` even on Err (aligned
                // near-silence); emit it so the stream never desyncs.
                if !self.err_logged {
                    crate::log::contract_line(&format!(
                        "inference failed (recovering per-hop): {msg}"
                    ));
                    self.err_logged = true;
                }
            }
            Err(_) => {
                self.panicked = true;
                output.fill(0.0);
                return Err(EnginePanicked);
            }
        }
        // Process until the first control arrives, as the engine itself.
        let mode = mode_code(self.mode.unwrap_or(Mode::Process));
        let code = hop_mode(mode, self.engine.unfiltered());
        let filtered = !matches!(code, MODE_BYPASS | MODE_PASSTHROUGH);
        let level = self.gate.process(output, filtered);
        // The meter and the tap see exactly this call's input and what
        // apps get for it (wait-free; see view.rs).
        if let Some(v) = self.view.as_mut() {
            v.gate_level(level);
            v.publish(input, output, code);
        }
        Ok(took)
    }

    /// Run `engine`, a fresh one (another model), from the next hop on, and
    /// hand back the one that ran so far: dropping it frees megabytes, which
    /// is not for a sound thread. The new one gets the strength and the mode
    /// before its first hop, so a muted stream stays muted.
    ///
    /// The old engine's sound ends with the hop it made last, which the
    /// owner fades out to avoid a click. The new one starts from silence; the
    /// view marks that as it marks a reset.
    pub fn swap_engine(&mut self, mut engine: E) -> E {
        if let Some(db) = self.attn_db {
            engine.set_attenuation_limit_db(db);
        }
        if let Some(mode) = self.mode {
            engine.set_mode(mode);
        }
        if let Some(v) = self.view.as_mut() {
            v.discontinuity();
        }
        self.err_logged = false;
        self.panicked = false;
        std::mem::replace(&mut self.engine, engine)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adaptive::AdaptiveEngine;
    use crate::ladder::{Pinned, Tier};
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Call {
        Attn(f32),
        Mode(Mode),
        Lag(u32),
        Pause(Duration),
        Hop,
        Reset,
    }

    /// Output = input * gain. Writes down what it is told; a hop that starts
    /// with a NaN makes it panic, one that starts with infinity fails.
    struct Fake {
        gain: f32,
        calls: Arc<Mutex<Vec<Call>>>,
    }

    fn fake(gain: f32) -> (Fake, Arc<Mutex<Vec<Call>>>) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let engine = Fake {
            gain,
            calls: Arc::clone(&calls),
        };
        (engine, calls)
    }

    fn taken(calls: &Mutex<Vec<Call>>) -> Vec<Call> {
        std::mem::take(&mut calls.lock().unwrap())
    }

    impl Fake {
        fn note(&self, call: Call) {
            self.calls.lock().unwrap().push(call);
        }
    }

    impl HopEngine for Fake {
        fn process_hop(&mut self, i: &[f32; HOP], o: &mut [f32; HOP]) -> Result<(), String> {
            self.note(Call::Hop);
            assert!(!i[0].is_nan(), "a hop this engine cannot take");
            *o = i.map(|s| s * self.gain);
            if i[0].is_infinite() {
                *o = [0.0; HOP];
                return Err("no such hop".into());
            }
            Ok(())
        }
        fn reset(&mut self) {
            self.note(Call::Reset);
        }
        fn set_mode(&mut self, mode: Mode) {
            self.note(Call::Mode(mode));
        }
        fn set_attenuation_limit_db(&mut self, db: f32) {
            self.note(Call::Attn(db));
        }
        fn set_lag_hops(&mut self, hops: u32) {
            self.note(Call::Lag(hops));
        }
        fn note_pause(&mut self, pause: Duration) {
            self.note(Call::Pause(pause));
        }
    }

    const ONES: [f32; HOP] = [1.0; HOP];

    /// One hop with nothing waiting behind it.
    fn hop<E: HopEngine>(pump: &mut HopPump<E>, input: f32) -> [f32; HOP] {
        let mut out = [f32::NAN; HOP];
        pump.pump(&[input; HOP], &mut out, 1, 1).unwrap();
        out
    }

    #[test]
    fn the_engine_hears_controls_and_lag_before_the_hop() {
        let (engine, calls) = fake(0.5);
        let mut pump = HopPump::new(engine, None);
        let mut out = [0.0; HOP];
        pump.set_attn_db(40.0);
        pump.set_mode(Mode::Bypass);
        pump.note_pause(Duration::from_millis(7));
        pump.pump(&ONES, &mut out, 3, 1).unwrap();
        assert_eq!(out, [0.5; HOP]);
        assert_eq!(
            taken(&calls),
            [
                Call::Attn(40.0),
                Call::Mode(Mode::Bypass),
                Call::Pause(Duration::from_millis(7)),
                Call::Lag(2),
                Call::Hop
            ]
        );
    }

    /// The lowest reading of a cycle counts, here of two hops. One from
    /// before the reset would hide what waits in the new stream.
    #[test]
    fn a_reset_forgets_the_lag_of_the_stream_before_it() {
        let (engine, calls) = fake(1.0);
        let mut pump = HopPump::new(engine, None);
        let mut out = [0.0; HOP];
        pump.pump(&ONES, &mut out, 1, 2).unwrap();
        assert_eq!(taken(&calls), [Call::Lag(0), Call::Hop]);
        pump.reset();
        pump.pump(&ONES, &mut out, 3, 2).unwrap();
        assert_eq!(taken(&calls), [Call::Reset, Call::Lag(1), Call::Hop]);
    }

    #[test]
    fn a_hop_that_failed_goes_on_and_the_stream_with_it() {
        let (engine, calls) = fake(1.0);
        let mut pump = HopPump::new(engine, None);
        assert_eq!(hop(&mut pump, f32::INFINITY), [0.0; HOP]);
        assert_eq!(hop(&mut pump, 1.0), ONES);
        assert_eq!(taken(&calls).len(), 4);
    }

    /// An engine that fails on every hop would otherwise write a hundred
    /// lines a second.
    #[test]
    fn a_stream_logs_its_first_failed_hop_only() {
        let mut pump = HopPump::new(fake(1.0).0, None);
        let line = ["[dpdfnet-ladspa] inference failed (recovering per-hop): no such hop"];
        let three_fail = |pump: &mut HopPump<Fake>| {
            crate::log::lines_of(|| {
                for _ in 0..3 {
                    hop(pump, f32::INFINITY);
                }
            })
        };
        assert_eq!(three_fail(&mut pump), line);
        assert_eq!(three_fail(&mut pump), [""; 0], "still the same stream");
        pump.reset();
        assert_eq!(three_fail(&mut pump), line);
        pump.swap_engine(fake(1.0).0);
        assert_eq!(three_fail(&mut pump), line, "another engine");
    }

    #[test]
    fn a_panicked_engine_does_not_run_again() {
        let (engine, calls) = fake(1.0);
        let mut pump = HopPump::new(engine, None);
        for input in [f32::NAN, 1.0] {
            let mut out = ONES;
            let result = pump.pump(&[input; HOP], &mut out, 1, 1);
            assert_eq!(result, Err(EnginePanicked));
            assert_eq!(out, [0.0; HOP], "silence, not what the engine left");
        }
        assert_eq!(taken(&calls), [Call::Lag(0), Call::Hop]);
        pump.swap_engine(fake(2.0).0);
        assert_eq!(hop(&mut pump, 1.0), [2.0; HOP]);
    }

    #[test]
    fn a_swap_hands_over_the_controls_and_the_old_engine() {
        let (first, _) = fake(1.0);
        let (second, calls) = fake(2.0);
        let mut pump = HopPump::new(first, None);
        let old = pump.swap_engine(second);
        assert_eq!(old.gain, 1.0);
        assert_eq!(taken(&calls), [], "nothing was set yet");
        pump.set_attn_db(12.0);
        pump.set_mode(Mode::Mute);
        let (third, calls) = fake(3.0);
        assert_eq!(pump.swap_engine(third).gain, 2.0);
        assert_eq!(hop(&mut pump, 1.0), [3.0; HOP]);
        assert_eq!(
            taken(&calls),
            [
                Call::Attn(12.0),
                Call::Mode(Mode::Mute),
                Call::Lag(0),
                Call::Hop
            ]
        );
    }

    /// The real engine around the passthrough tier.
    fn raw() -> AdaptiveEngine<Denoiser, Pinned> {
        AdaptiveEngine::new(None, None, Pinned(Tier::Raw))
    }

    /// The engine's mute fades, except for the first mode it is told, so only
    /// a swap that hands the mode over before the first hop is silent
    /// throughout.
    #[test]
    fn a_muted_stream_stays_silent_over_a_swap() {
        let mut pump = HopPump::new(raw(), None);
        pump.set_mode(Mode::Mute);
        for _ in 0..3 {
            for _ in 0..8 {
                assert_eq!(hop(&mut pump, 1.0), [0.0; HOP]);
            }
            pump.swap_engine(raw());
        }
        pump.set_mode(Mode::Process);
        let heard = (0..8).any(|_| hop(&mut pump, 1.0) == ONES);
        assert!(heard, "the engines do pass the microphone on");
    }

    #[test]
    fn the_noise_gate_works_on_what_the_engine_made() {
        let (engine, _) = fake(0.01);
        let mut pump = HopPump::new(engine, None);
        pump.set_gate_db(Some(-50.0));
        pump.reset();
        assert_eq!(hop(&mut pump, 0.1), [0.0; HOP], "-60 dBFS, a closed gate");
        assert_eq!(hop(&mut pump, 1.0)[HOP - 1], 0.01, "-40 dBFS opens it");
        // The new engine's quiet hop is still held open: the gate's state
        // belongs to the stream.
        pump.swap_engine(fake(0.01).0);
        assert_eq!(hop(&mut pump, 0.1), [0.1 * 0.01; HOP]);
        // In bypass it leaves the hop alone.
        pump.reset();
        pump.set_mode(Mode::Bypass);
        assert_eq!(hop(&mut pump, 0.1)[HOP - 1], 0.1 * 0.01);
        // So it does in the passthrough tier.
        let mut pump = HopPump::new(raw(), None);
        pump.set_gate_db(Some(-50.0));
        pump.reset();
        let heard = (0..8).any(|_| hop(&mut pump, 0.001) == [0.001; HOP]);
        assert!(heard, "-60 dBFS, a closed gate");
    }

    #[test]
    fn a_cycle_beyond_the_window_reads_as_the_longest() {
        let mut window = LagWindow::default();
        let room = window.0.capacity();
        for _ in 0..200 {
            assert_eq!(window.observe(68, 1000), 0);
        }
        assert_eq!(window.0.len(), MAX_CYCLE_HOPS);
        assert_eq!(window.0.capacity(), room, "it never grows");
        assert_eq!(window.observe(3, 1), 2);
    }

    #[test]
    fn quantum_shrink_trims_the_entire_lag_window() {
        let mut window = LagWindow::default();
        for queued in (1..=18).rev() {
            assert_eq!(window.observe(queued, 18), 0);
        }
        assert_eq!(window.0.len(), 18);
        assert_eq!(window.observe(3, 1), 2);
        assert_eq!(window.0, vec![2]);
    }

    #[test]
    fn overdue_work_still_triggers_panic_after_a_large_burst() {
        let mut window = LagWindow::default();
        assert_eq!(window.observe(18, 18), 0);
        assert_eq!(window.observe(22, 18), 4);
    }
}
