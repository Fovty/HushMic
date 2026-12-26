// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The engine's half of the tap for the tests of Mic check's backend: as the
//! real plugin does it, with a tone for a voice. Each program uses its part
//! of it.
#![allow(dead_code)]

use hushmic_shm::meter::MeterWriter;
use hushmic_shm::tap::{self, TapCursor, TapRing};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const LAG: u32 = 2400;

/// The plugin's half of the tap: maps requests, writes 10 ms hops in real
/// time while `writing` (catching up after a late wake-up, as the worker
/// does), lets go on close or a stale heartbeat.
pub struct FakePlugin {
    stop: Arc<AtomicBool>,
    /// Rings mapped so far, and rings released.
    pub mapped: Arc<AtomicU32>,
    pub released: Arc<AtomicU32>,
    /// The clean side's gain (f32 bits): what a strength does to it.
    pub gain: Arc<AtomicU32>,
    thread: Option<std::thread::JoinHandle<()>>,
    _meter: MeterWriter,
}

impl FakePlugin {
    pub fn start(meter: &Path, writing: bool) -> FakePlugin {
        let w = MeterWriter::create(meter, 1, 5).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let mapped = Arc::new(AtomicU32::new(0));
        let released = Arc::new(AtomicU32::new(0));
        let gain = Arc::new(AtomicU32::new(1f32.to_bits()));
        let (s, m, r, g) = (
            Arc::clone(&stop),
            Arc::clone(&mapped),
            Arc::clone(&released),
            Arc::clone(&gain),
        );
        let request = tap::request_path(meter);
        let thread = std::thread::spawn(move || {
            let mut ring: Option<(TapRing, TapCursor)> = None;
            let mut n = 0u64;
            let t0 = Instant::now();
            let mut last_poll = Instant::now() - Duration::from_secs(1);
            while !s.load(Ordering::Relaxed) {
                if last_poll.elapsed() >= Duration::from_millis(tap::POLL_MS) {
                    last_poll = Instant::now();
                    if let Some((t, _)) = &ring {
                        if t.wants_release(hushmic_shm::monotonic_ms()) {
                            t.mark_released();
                            ring = None;
                            r.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    if let Ok(t) = TapRing::attach(&request) {
                        if let Some((old, _)) = ring.take() {
                            old.mark_replaced();
                            r.fetch_add(1, Ordering::Relaxed);
                        }
                        t.pin();
                        t.mark_mapped(9, LAG);
                        t.unlink_if_at(&request);
                        ring = Some((t, TapCursor::default()));
                        m.fetch_add(1, Ordering::Relaxed);
                    }
                }
                let due = t0.elapsed().as_millis() as u64 / 10;
                match ring.as_mut() {
                    Some((t, cur)) if writing => {
                        while n < due {
                            // A tone, both sides; the clean side is what
                            // the engine made LAG frames before (the
                            // reader's shift pairs them again), at the gain.
                            let tone = |i: i64| 0.1 * ((i as f32) * 0.03).sin();
                            let k = f32::from_bits(g.load(Ordering::Relaxed));
                            let at = (n * 480) as i64;
                            let hop: Vec<f32> = (0..480).map(|j| tone(at + j)).collect();
                            let clean: Vec<f32> = (0..480)
                                .map(|j| k * tone(at + j - i64::from(LAG)))
                                .collect();
                            t.write_hop(cur, &hop, &clean);
                            n += 1;
                        }
                    }
                    // No ring: the sound goes by unrecorded.
                    _ => n = due,
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            if let Some((t, _)) = ring {
                t.mark_released();
            }
        });
        FakePlugin {
            stop,
            mapped,
            released,
            gain,
            thread: Some(thread),
            _meter: w,
        }
    }
}

impl Drop for FakePlugin {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
