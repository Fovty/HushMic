// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What runs on the two sound threads allocates nothing once it is made.
//! Counted for this thread alone: the test harness has its own.
#![cfg(feature = "engine")]

use hushmic_denoiser::{Mode, HOP};
use hushmic_engine::{HopEngine, HopPump};
use hushmic_live::drift::{queue, SECOND};
use hushmic_live::{proto, voice::Voice};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

struct Counting;

thread_local! {
    static COUNT: Cell<Option<usize>> = const { Cell::new(None) };
}

fn count() {
    let _ = COUNT.try_with(|c| c.set(c.get().map(|n| n + 1)));
}

// SAFETY: hands everything on to the system's allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        count();
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        count();
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        count();
        System.realloc(p, l, n)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn counted(run: impl FnOnce()) -> usize {
    COUNT.set(Some(0));
    run();
    COUNT.replace(None).unwrap()
}

#[test]
fn the_queue() {
    let (mut feed, mut matcher) = queue();
    let mut out = [0f32; 480];
    let hop = [0.1f32; 480];
    let allocated = counted(|| {
        let mut t = 0;
        for k in 0..1500 {
            // The output stands still for a while (a jump ahead), the
            // microphone loses a hop (a jump back), then more than the queue
            // holds (a gap).
            let lost = k == 600 || (900..920).contains(&k);
            if !lost {
                feed.push(&hop, t, t + 30_000);
            }
            if !(300..310).contains(&k) {
                matcher.pull(&mut out, t + 40_000);
            }
            t += SECOND / 100;
        }
        feed.rest();
        matcher.restart();
    });
    assert_eq!(matcher.gaps(), 1);
    assert_eq!(allocated, 0);
}

struct Half;

impl HopEngine for Half {
    fn process_hop(&mut self, input: &[f32; HOP], output: &mut [f32; HOP]) -> Result<(), String> {
        *output = input.map(|s| s / 2.0);
        Ok(())
    }
    fn reset(&mut self) {}
    fn set_mode(&mut self, _: Mode) {}
    fn set_attenuation_limit_db(&mut self, _: f32) {}
}

#[test]
fn the_voice() {
    let mut v = Voice::new();
    v.controls.set(proto::Mode::Suppress, 24.0, Some(-60.0), 0);
    v.desk.pump(HopPump::new(Half, None));
    v.inlet.renew();
    let sound = [0.5f32; 960];
    let mut out = [0f32; 240];
    let allocated = counted(|| {
        v.inlet.begin(0);
        v.outlet.begin();
    });
    assert_eq!(allocated, 0);
    let mut t = 0;
    for k in 0..400 {
        // Engines are changed, and the old ones dropped, by somebody else.
        if k == 200 {
            v.desk.clear();
            v.desk.engine(Half);
        }
        let allocated = counted(|| {
            if k == 300 {
                v.controls.mute();
            }
            let packet = [441, 480, 519, 960][k % 4];
            v.inlet.take(packet, Some(&sound[..packet]), Some(t), t);
            v.inlet.woke();
            while v.inlet.hop(t) {}
            v.outlet.fill(&mut out, t);
            v.outlet.fill(&mut out, t + 50_000);
        });
        assert_eq!(allocated, 0, "in round {k}");
        t += SECOND / 100;
    }
    assert!(v.desk.clear());
}
