// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! A hop allocates nothing, also while the meter and a mapped Mic check tap
//! take it along: the pump runs on a sound thread. Only a hop that writes a
//! log line does. An allocator that counts per thread looks at the pumping
//! thread only; the tap's helper may allocate as it likes.

use hushmic_denoiser::{Mode, HOP};
use hushmic_engine::{log, EngineView, HopEngine, HopPump};
use hushmic_shm::tap::TapRing;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

thread_local! {
    /// What this thread asked the allocator for, frees included.
    static CALLS: Cell<usize> = const { Cell::new(0) };
    /// The log lines it wrote.
    static LINES: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

fn count() {
    CALLS.set(CALLS.get() + 1);
}

// SAFETY: forwards every call to the system allocator unchanged. The counter
// has no destructor and needs no allocation of its own.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        count();
        System.alloc(l)
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        count();
        System.alloc_zeroed(l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        count();
        System.realloc(p, l, n)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        count();
        System.dealloc(p, l)
    }
}

#[global_allocator]
static A: Counting = Counting;

/// 10 s of sound: past everything an engine does only once.
const HOPS: usize = 1000;

/// Run `engine` from its first hop on in a pump whose meter and tap are both
/// on. It writes `lines` log lines, and no other hop calls the allocator.
fn check(tag: &str, engine: impl HopEngine, lines: usize) {
    log::set_sink(|_| LINES.set(LINES.get() + 1));
    let name = format!("hushmic-pump-alloc-{tag}-{}", std::process::id());
    let dir = hushmic_shm::test_dir_base().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let meter = dir.join("meter-1");
    let view = EngineView::create(&meter).unwrap();
    let over = Arc::new(AtomicBool::new(false));
    let helper = view.spawn_tap_helper(Arc::clone(&over)).unwrap();
    let slot = Arc::clone(view.tap_slot());
    let mut pump = HopPump::new(engine, Some(view));
    let ring = TapRing::request(&meter).unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    // The ring says that it is mapped a moment before the pump gets it.
    while !slot.attached() {
        assert!(Instant::now() < deadline, "the pump never got the tap");
        ring.heartbeat();
        std::thread::sleep(Duration::from_millis(5));
    }
    pump.set_gate_db(Some(-60.0));
    pump.set_attn_db(40.0);
    pump.set_mode(Mode::Process);
    let tone: [f32; HOP] = std::array::from_fn(|i| (i as f32 * 0.05).sin() * 0.3);
    let mut out = [0.0; HOP];
    LINES.set(0);
    for k in 0..HOPS {
        ring.heartbeat();
        let before = (CALLS.get(), LINES.get());
        // The queue in front of the pump goes up and down as a host's does.
        pump.pump(&tone, &mut out, k % 4 + 1, k / 100 + 1).unwrap();
        let calls = CALLS.get() - before.0;
        assert!(calls == 0 || LINES.get() > before.1, "hop {k}: {calls}");
    }
    assert_eq!(LINES.get(), lines);
    let taken = ring.head().write_frames;
    assert_eq!(taken, (HOPS * HOP) as u64, "every hop went into the tap");
    // Nor do the things an owner does between two hops.
    let before = CALLS.get();
    pump.set_gate_db(None);
    pump.set_attn_db(20.0);
    pump.set_mode(Mode::Bypass);
    pump.reset();
    assert_eq!(CALLS.get(), before);
    ring.close();
    over.store(true, Ordering::Release);
    helper.thread().unpark();
    helper.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_hop_allocates_nothing() {
    /// An engine that allocates nothing itself.
    struct Half;
    impl HopEngine for Half {
        fn process_hop(&mut self, i: &[f32; HOP], o: &mut [f32; HOP]) -> Result<(), String> {
            *o = i.map(|s| s * 0.5);
            Ok(())
        }
        fn reset(&mut self) {}
        fn set_mode(&mut self, _: Mode) {}
        fn set_attenuation_limit_db(&mut self, _: f32) {}
    }
    check("fake", Half, 0);
}

/// The same with the real thing. Its one line says what it costs, after its
/// first 500 hops. The ladder would write more, but a pinned engine has none.
#[cfg(feature = "native")]
#[test]
fn a_hop_through_the_native_engine_allocates_nothing() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models");
    let model = dir.join("dpdfnet2_48khz_hr.onnx");
    let there = model.with_extension("weights.f32").exists();
    let wanted = std::env::var("HUSHMIC_ASSERT_ASSETS").as_deref() == Ok("1");
    assert!(there || !wanted, "no models in {}", dir.display());
    if !there || !hushmic_denoiser::native_supported() {
        eprintln!("skipping: no models, or a processor without AVX2 and FMA");
        return;
    }
    let engine = hushmic_engine::init_engine(&hushmic_engine::EngineConfig {
        tier_pin: Some("light".into()),
        voice_hold: true,
        ..hushmic_engine::EngineConfig::new(model)
    });
    check("native", engine.unwrap(), 1);
}
