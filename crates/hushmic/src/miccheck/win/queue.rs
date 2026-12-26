// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Samples on their way from one thread to another without a lock: Windows'
//! sound threads put them in or take them out and never wait for the thread
//! at the other end.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

struct Ring {
    /// The samples' bits. Atomic, so that the two ends need no unsafe code.
    cells: Box<[AtomicU32]>,
    /// Samples put in and taken out since the start; each end moves its own.
    put: AtomicU64,
    taken: AtomicU64,
}

/// The end that puts samples in.
pub struct Put(Arc<Ring>);

/// The end that takes them out.
pub struct Take(Arc<Ring>);

/// A queue with room for `samples`.
pub fn queue(samples: usize) -> (Put, Take) {
    let ring = Arc::new(Ring {
        cells: (0..samples.max(1)).map(|_| AtomicU32::new(0)).collect(),
        put: AtomicU64::new(0),
        taken: AtomicU64::new(0),
    });
    (Put(Arc::clone(&ring)), Take(ring))
}

impl Ring {
    fn cell(&self, i: u64) -> &AtomicU32 {
        &self.cells[(i % self.cells.len() as u64) as usize]
    }

    fn held(&self) -> usize {
        // `taken` first: the other order could find more taken than put
        let taken = self.taken.load(Ordering::Acquire);
        (self.put.load(Ordering::Acquire) - taken) as usize
    }
}

impl Put {
    /// Samples waiting in the queue.
    pub fn held(&self) -> usize {
        self.0.held()
    }

    /// Puts in as many of `samples` as there is room for; returns how many.
    pub fn put(&mut self, samples: &[f32]) -> usize {
        let r = &*self.0;
        let n = samples.len().min(r.cells.len() - r.held());
        let at = r.put.load(Ordering::Relaxed);
        for (i, s) in (at..).zip(&samples[..n]) {
            r.cell(i).store(s.to_bits(), Ordering::Relaxed);
        }
        r.put.store(at + n as u64, Ordering::Release);
        n
    }
}

impl Take {
    /// Samples waiting in the queue.
    pub fn held(&self) -> usize {
        self.0.held()
    }

    /// Takes out as many as there are for `out`; returns how many.
    pub fn take(&mut self, out: &mut [f32]) -> usize {
        let r = &*self.0;
        let n = out.len().min(r.held());
        let at = r.taken.load(Ordering::Relaxed);
        for (i, o) in (at..).zip(&mut out[..n]) {
            *o = f32::from_bits(r.cell(i).load(Ordering::Relaxed));
        }
        r.taken.store(at + n as u64, Ordering::Release);
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_holds_what_fits_and_gives_it_back_in_order() {
        let (mut put, mut take) = queue(5);
        assert_eq!(put.put(&[1.0, 2.0, 3.0]), 3);
        assert_eq!(put.put(&[4.0, 5.0, 6.0]), 2, "there is room for two");
        assert_eq!((put.held(), take.held()), (5, 5));
        let mut out = [0.0; 4];
        assert_eq!(take.take(&mut out), 4);
        assert_eq!(out, [1.0, 2.0, 3.0, 4.0]);
        // over the end of the ring
        assert_eq!(put.put(&[7.0, 8.0, 9.0]), 3);
        assert_eq!(take.take(&mut out), 4);
        assert_eq!(out, [5.0, 7.0, 8.0, 9.0]);
        assert_eq!(take.take(&mut out), 0);
    }

    #[test]
    fn two_threads_lose_and_mix_up_nothing() {
        const N: usize = 200_000;
        let (mut put, mut take) = queue(1_000);
        let t = std::thread::spawn(move || {
            let all: Vec<f32> = (0..N).map(|i| i as f32).collect();
            let mut at = 0;
            while at < N {
                let n = put.put(&all[at..N.min(at + 480)]);
                at += n;
                if n == 0 {
                    std::thread::yield_now();
                }
            }
        });
        let mut got = Vec::with_capacity(N);
        let mut out = [0.0; 441];
        while got.len() < N {
            let n = take.take(&mut out);
            got.extend_from_slice(&out[..n]);
            if n == 0 {
                std::thread::yield_now();
            }
        }
        t.join().unwrap();
        assert!(got.iter().enumerate().all(|(i, &v)| v == i as f32));
    }
}
