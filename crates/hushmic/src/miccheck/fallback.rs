// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Mic check's fallback where the engine has no tap to give, on PipeWire:
//! two recording streams (the raw microphone and HushMic's output), paired
//! at a working lag for the live view and aligned by cross-correlation when
//! a take is frozen.

use super::probe::{Ended, Why};
use super::proc::{Purpose, HUSHMIC_NODE};
use super::recorder::{record, Recorder};
use super::take::{ColumnStats, FrozenTake, Rolling};
use super::types::{Column, EngineInfo, TAKE_FRAMES};
use super::xcorr::{self, Alignment};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// One recording stream feeding a shared history.
struct Capture {
    buf: Arc<Mutex<History>>,
    _rec: Option<Recorder>,
}

#[derive(Default)]
struct History {
    samples: VecDeque<f32>,
    /// Samples received since the start (absolute index of the next one).
    total: u64,
    /// The stream ended or never started.
    died: bool,
    /// The recorder exited before writing anything to the pipe: this
    /// pw-cat cannot record to a pipe.
    unsupported: bool,
}

/// History kept per stream: the take plus room for the alignment search.
const HISTORY: usize = TAKE_FRAMES + 48_000;

impl Capture {
    fn start(node: String) -> Capture {
        let buf = Arc::new(Mutex::new(History::default()));
        let b = Arc::clone(&buf);
        let rec = Recorder::spawn("miccheck-rec", move |stop| {
            let end = record(&node, Purpose::MicCheck, stop, |chunk| {
                let mut h = b.lock().unwrap();
                h.total += chunk.len() as u64;
                h.samples.extend(chunk.iter().copied());
                let excess = h.samples.len().saturating_sub(HISTORY);
                h.samples.drain(..excess);
                true
            });
            if let Ended::Died(why) = end {
                let mut h = b.lock().unwrap();
                h.died = true;
                h.unsupported |= why == Why::Unsupported;
            }
        });
        if rec.is_none() {
            buf.lock().unwrap().died = true;
        }
        Capture { buf, _rec: rec }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FallbackPoll {
    Waiting,
    Running,
    /// A stream ended; `unsupported`: this pw-cat cannot record to a pipe.
    Died {
        unsupported: bool,
    },
    /// The tap should be asked for again (where there is nothing else).
    AskAgain,
}

/// See the module docs. Indices are each stream's own sample count; the
/// lag says which clean sample pairs with which raw one
/// (`clean[i]` with `raw[i - lag]`).
pub struct Fallback {
    raw: Capture,
    clean: Capture,
    lag: Option<i64>,
    /// The working lag was measured on a take (not nominal).
    measured: bool,
    /// Next clean index to pair.
    next: u64,
    raw_tmp: Vec<f32>,
    clean_tmp: Vec<f32>,
    started: Instant,
}

/// Until a take has been aligned: the engine latency plus graph delays.
pub const NOMINAL_LATENCY: i64 = 4_800;
/// The alignment search range, around the streams' start difference.
const MAX_LAG: usize = 24_000;
/// Both streams must deliver within this.
const START_TIMEOUT: Duration = Duration::from_secs(3);

impl Fallback {
    /// None: no microphone is known.
    pub fn start(info: &EngineInfo, now: Instant, _taken: bool) -> Option<Fallback> {
        let mic_node = info.mic_node.as_deref()?;
        Some(Fallback {
            raw: Capture::start(mic_node.to_string()),
            clean: Capture::start(HUSHMIC_NODE.to_string()),
            lag: None,
            measured: false,
            next: 0,
            raw_tmp: Vec::new(),
            clean_tmp: Vec::new(),
            started: now,
        })
    }

    /// Pair what both streams delivered at the working lag into `rolling`.
    pub fn poll(
        &mut self,
        now: Instant,
        rolling: &mut Rolling,
        done: &mut Vec<(Column, ColumnStats)>,
    ) -> FallbackPoll {
        let r = self.raw.buf.lock().unwrap();
        let c = self.clean.buf.lock().unwrap();
        if r.died || c.died {
            return FallbackPoll::Died {
                unsupported: r.unsupported || c.unsupported,
            };
        }
        if r.total == 0 || c.total == 0 {
            return if now.saturating_duration_since(self.started) > START_TIMEOUT {
                FallbackPoll::Died { unsupported: false }
            } else {
                FallbackPoll::Waiting
            };
        }
        // Each count runs from its own start: the difference of the counts
        // is the difference of the starts.
        let lag = *self
            .lag
            .get_or_insert(c.total as i64 - r.total as i64 + NOMINAL_LATENCY);
        let r_first = (r.total - r.samples.len() as u64) as i64;
        let c_first = (c.total - c.samples.len() as u64) as i64;
        let lo = (self.next as i64).max(c_first).max(r_first + lag).max(0);
        let hi = (c.total as i64).min(r.total as i64 + lag);
        if hi > lo {
            self.raw_tmp.clear();
            self.clean_tmp.clear();
            for i in lo..hi {
                self.clean_tmp.push(c.samples[(i - c_first) as usize]);
                self.raw_tmp.push(r.samples[(i - lag - r_first) as usize]);
            }
            drop((r, c));
            rolling.push(lo as u64, &self.raw_tmp, &self.clean_tmp, done);
            self.next = hi as u64;
        }
        FallbackPoll::Running
    }

    /// Freeze the newest `frames` of both streams into an aligned take,
    /// re-estimating the lag. Without a voice in common the working lag
    /// stands (it was measured on an earlier take, or is nominal: then the
    /// take counts as unaligned); a take whose halves disagree is
    /// unaligned. Returns whether the working lag changed, so the live
    /// pairing must start over.
    pub fn freeze(&mut self, frames: usize) -> Option<(FrozenTake, bool, bool)> {
        let (raw, clean, r_first, c_first) = {
            let r = self.raw.buf.lock().unwrap();
            let c = self.clean.buf.lock().unwrap();
            (
                r.samples.iter().copied().collect::<Vec<f32>>(),
                c.samples.iter().copied().collect::<Vec<f32>>(),
                (r.total - r.samples.len() as u64) as i64,
                (c.total - c.samples.len() as u64) as i64,
            )
        };
        if raw.len() < 96_000 || clean.len() < 96_000 {
            return None;
        }
        // In the local vectors: clean[n] pairs with raw[n - local].
        let to_local = |abs: i64| abs - (c_first - r_first);
        let old = self.lag;
        // Clean index where the take may start at the earliest.
        let mut from = 0i64;
        let (local, aligned) = match xcorr::align(&raw, &clean, MAX_LAG) {
            Alignment::Aligned(e) => (Some(e.lag), true),
            Alignment::AlignedTail { estimate, from: f } => {
                // A stream lost data earlier: replay the newer part only.
                from = f as i64 + estimate.lag.max(0);
                (Some(estimate.lag), true)
            }
            Alignment::NoPeak => (old.map(to_local), self.measured),
            Alignment::Inconsistent => (None, false),
        };
        let take = match local {
            Some(l) => {
                let end = (clean.len() as i64).min(raw.len() as i64 + l);
                let start = (end - frames as i64).max(l).max(0).max(from);
                let pairs = (end - start).max(0) as usize;
                let c = clean[start as usize..start as usize + pairs].to_vec();
                let r = (0..pairs)
                    .map(|k| raw[(start + k as i64 - l) as usize])
                    .collect();
                FrozenTake::from_audio(r, c)
            }
            None => {
                let n = frames.min(raw.len()).min(clean.len());
                FrozenTake::from_audio(
                    raw[raw.len() - n..].to_vec(),
                    clean[clean.len() - n..].to_vec(),
                )
            }
        };
        let mut changed = false;
        if let (Some(l), true) = (local, aligned) {
            let abs = l + (c_first - r_first);
            changed = old != Some(abs);
            self.lag = Some(abs);
            self.measured = true;
        }
        Some((take, aligned && local.is_some(), changed))
    }
}
