// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Where Mic check's audio comes from: the engine tap ([`TapSource`]), raw
//! and clean of the same engine hops, exact after the fixed latency shift.
//! A [`KeepAlive`] keeps the engine running while the page listens.

use super::keepalive::KeepAlive;
use super::take::{ColumnStats, Rolling};
use super::types::Column;
use hushmic_shm::tap::{self, TapRing, TapState};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The plugin maps a request within one poll (250 ms), also while it still
/// holds a crashed window's ring; this is the budget before the fallback
/// takes over (the old heartbeat timeout plus two polls, with a margin).
pub const MAP_TIMEOUT: Duration = Duration::from_millis(2_500);
/// A mapped tap whose write position stands still this long: the chain is
/// not running (the keep-alive could not start or does not wake it).
pub const STALL_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapPoll {
    /// Asked; the plugin has not mapped it yet.
    Waiting,
    Running,
    /// Not mapped in time, or mapped but no audio comes: no tap here.
    Unavailable,
    /// Another check took the tap.
    Taken,
    /// The plugin let go (chain stopped, or our heartbeat stalled).
    Lost,
}

/// A [`KeepAlive`] that ends by itself once nobody looks: for a page that
/// shows a level without a backend of its own. A minimised window draws no
/// frames on Wayland and is told nothing, so its last frame cannot let go;
/// after [`super::LOOK_TIMEOUT`] without a [`Listening::look`] the recorder
/// stops, as Live's does. Dropping it stops the recorder without waiting.
pub struct Listening {
    looked_ms: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    /// Starts, watches and ends the recorder (which dies with its thread).
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Default for Listening {
    fn default() -> Self {
        Listening::start()
    }
}

impl Listening {
    pub fn start() -> Listening {
        Listening::until_unseen(super::LOOK_TIMEOUT)
    }

    fn until_unseen(timeout: Duration) -> Listening {
        let looked_ms = Arc::new(AtomicU64::new(hushmic_shm::monotonic_ms()));
        let stop = Arc::new(AtomicBool::new(false));
        let (l, s) = (Arc::clone(&looked_ms), Arc::clone(&stop));
        let thread = std::thread::Builder::new()
            .name("hushmic-listen".into())
            .spawn(move || {
                let mut k = KeepAlive::start(Instant::now());
                let limit = timeout.as_millis() as u64;
                loop {
                    std::thread::park_timeout(timeout / 4);
                    let unseen =
                        hushmic_shm::monotonic_ms().saturating_sub(l.load(Ordering::Acquire));
                    if s.load(Ordering::Acquire) || unseen > limit {
                        return;
                    }
                    k.poll(Instant::now());
                }
            })
            .ok();
        Listening {
            looked_ms,
            stop,
            thread,
        }
    }

    /// Call it from every frame that shows the level. False once it ended
    /// for want of looks: start a new one.
    pub fn look(&self) -> bool {
        self.looked_ms
            .store(hushmic_shm::monotonic_ms(), Ordering::Release);
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = &self.thread {
            t.thread().unpark();
        }
    }
}

/// See the module docs.
pub struct TapSource {
    ring: TapRing,
    meter: PathBuf,
    request: PathBuf,
    requested_at: Instant,
    last_beat: Instant,
    next: u64,
    /// The write position at the last poll, and when it last moved (or the
    /// ring was mapped).
    head: u64,
    moved_at: Option<Instant>,
    /// Audio has come through this ring.
    flowing: bool,
    raw: Vec<f32>,
    clean: Vec<f32>,
}

impl TapSource {
    /// Ask the chain whose meter file is `meter` for its tap.
    pub fn request(meter: &Path) -> std::io::Result<TapSource> {
        let ring = TapRing::request(meter)?;
        let now = Instant::now();
        Ok(TapSource {
            ring,
            meter: meter.to_path_buf(),
            request: tap::request_path(meter),
            requested_at: now,
            last_beat: now,
            next: 0,
            head: 0,
            moved_at: None,
            flowing: false,
            raw: Vec::with_capacity(48_000),
            clean: Vec::with_capacity(48_000),
        })
    }

    /// Heartbeat, and move the new pairs into `rolling`.
    pub fn poll(
        &mut self,
        now: Instant,
        rolling: &mut Rolling,
        done: &mut Vec<(Column, ColumnStats)>,
    ) -> TapPoll {
        if now.saturating_duration_since(self.last_beat)
            >= Duration::from_millis(tap::HEARTBEAT_EVERY_MS)
        {
            self.ring.heartbeat();
            self.last_beat = now;
        }
        match self.ring.state() {
            TapState::Waiting => {
                if now.saturating_duration_since(self.requested_at) > MAP_TIMEOUT {
                    return TapPoll::Unavailable;
                }
                // Our name is gone but nobody mapped the ring: the request
                // was removed under us (a plugin's unlink racing our
                // rename). The plugin marks a ring mapped before it removes
                // the name, so this is never a ring it took.
                if !self.ring.is_at(&self.request) && self.ring.state() == TapState::Waiting {
                    if let Ok(ring) = TapRing::request(&self.meter) {
                        self.ring = ring;
                    }
                }
                TapPoll::Waiting
            }
            TapState::Released => TapPoll::Lost,
            // A newer window of ours, while this one closes: asking back
            // would take turns, so listen without.
            TapState::Replaced => TapPoll::Taken,
            TapState::Mapped { .. } => {
                // The plugin removes the name; a leftover is ours to remove.
                self.ring.unlink_if_at(&self.request);
                let head = self.ring.head().write_frames;
                if self.moved_at.is_none() || head != self.head {
                    self.flowing |= self.moved_at.is_some();
                    self.head = head;
                    self.moved_at = Some(now);
                }
                if self
                    .moved_at
                    .is_some_and(|t| now.saturating_duration_since(t) > STALL_TIMEOUT)
                {
                    return TapPoll::Unavailable;
                }
                if !self.flowing {
                    return TapPoll::Waiting;
                }
                loop {
                    self.raw.clear();
                    self.clean.clear();
                    let p = self
                        .ring
                        .read_pairs(self.next, 48_000, &mut self.raw, &mut self.clean);
                    if p.len == 0 {
                        break;
                    }
                    rolling.push(p.start, &self.raw, &self.clean, done);
                    self.next = p.start + p.len as u64;
                }
                TapPoll::Running
            }
        }
    }
}

impl Drop for TapSource {
    fn drop(&mut self) {
        // Tell the plugin now (it lets go within its poll), and leave no
        // request behind if it never mapped this one.
        self.ring.close();
        self.ring.unlink_if_at(&self.request);
    }
}
