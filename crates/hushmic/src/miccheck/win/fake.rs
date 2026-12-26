// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The engine of the tests here: its side of the tap.

use hushmic_shm::meter::MeterWriter;
use hushmic_shm::tap::{self, TapCursor, TapRing};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

const LAG: u32 = 1_440;

/// A folder of its own for the test `tag`.
pub fn scratch(tag: &str) -> PathBuf {
    let name = format!("hushmic-takes-{tag}-{}", std::process::id());
    let d = hushmic_shm::test_dir_base().join(name);
    crate::meter::prepare_dir(&d).unwrap();
    d
}

/// Five times as fast as time. Every raw sample says which one it is, the
/// clean one is its negative.
pub struct Engine {
    pub meter: PathBuf,
    /// From this sample on it hears nothing.
    pub until: Arc<AtomicI64>,
    stop: Arc<AtomicBool>,
    mapped: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
    _measures: MeterWriter,
}

impl Engine {
    pub fn start(tag: &str) -> Engine {
        let meter = scratch(tag).join("meter-1");
        let measures = MeterWriter::create(&meter, 1, LAG / 480).unwrap();
        let (stop, mapped, until) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicU32::new(0)),
            Arc::new(AtomicI64::new(i64::MAX)),
        );
        let request = tap::request_path(&meter);
        let (s, m, u) = (Arc::clone(&stop), Arc::clone(&mapped), Arc::clone(&until));
        let thread = std::thread::spawn(move || {
            let mut ring: Option<(TapRing, TapCursor)> = None;
            let sample = |i: i64| i.max(0) as f32 / 16_777_216.0;
            for n in (0..).step_by(480) {
                if s.load(Ordering::Relaxed) {
                    return;
                }
                if n % 9_600 == 0 {
                    if let Ok(new) = TapRing::attach(&request) {
                        if let Some((old, _)) = ring.take() {
                            old.mark_replaced();
                        }
                        new.pin();
                        new.mark_mapped(1, LAG);
                        new.unlink_if_at(&request);
                        ring = Some((new, TapCursor::default()));
                        m.fetch_add(1, Ordering::Relaxed);
                    }
                }
                let hears = n < u.load(Ordering::Relaxed);
                if let Some((ring, at)) = ring.as_mut().filter(|_| hears) {
                    let raw: Vec<f32> = (n..n + 480).map(sample).collect();
                    let clean: Vec<f32> =
                        (n..n + 480).map(|i| -sample(i - i64::from(LAG))).collect();
                    ring.write_hop(at, &raw, &clean);
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        Engine {
            meter,
            until,
            stop,
            mapped,
            thread: Some(thread),
            _measures: measures,
        }
    }

    /// How many times a tap was given.
    pub fn mapped(&self) -> u32 {
        self.mapped.load(Ordering::Relaxed)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.thread.take().map(JoinHandle::join);
        let _ = std::fs::remove_dir_all(self.meter.parent().unwrap());
    }
}
