// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What playing a file on the Files page sounds like, sample by sample,
//! whichever player carries it to the speakers: the cleaned sound from the
//! cache, mixed with the original (decoded again as it plays) at the
//! strength on screen, and the original alone while held.
//!
//! Unlike Mic check's take, the file is still being cleaned: playback that
//! reaches the end of the cleaned part fades out there and waits until
//! max(2 s, 30 s × (1 − speed)) beyond it is cleaned (the speed is the
//! pass's, in real time), or the pass is done. Held, it plays the original
//! past the cleaned part.

use super::cache::Cache;
use super::decode::{DecodeError, Decoder};
use super::mix::Blend;
use super::resample::Converter;
use crate::appstate::{FileJob, JobState};
use crate::miccheck::mixer::SEEK_FADE;
#[cfg(any(windows, test))]
use crate::miccheck::win::feeder::{Next, Source};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const RATE: u64 = 48_000;
/// The original's converter starts this far before a seek target and
/// settles there.
const WARM: u64 = 4_800;
/// The pass's speed is judged over this much of its recent progress.
const SPEED_WINDOW: Duration = Duration::from_secs(4);

/// How far past the playhead the cleaned part must reach before playback
/// that caught up with the pass goes on: max(2 s, 30 s × (1 − speed)),
/// so a pass slower than real time is not caught up with again at once.
pub fn resume_ahead(speed: f64) -> u64 {
    let s = 30.0 * (1.0 - speed.clamp(0.0, 1.0));
    (s.max(2.0) * RATE as f64) as u64
}

/// The channels played: mono as mono, everything else as stereo.
pub fn out_channels(channels: usize) -> usize {
    if channels <= 1 {
        1
    } else {
        2
    }
}

/// Down to the channels played: more than two go to left (the even ones)
/// and right (the odd ones), for listening only; Save keeps them all.
fn downmix(x: Vec<Vec<f32>>) -> Vec<Vec<f32>> {
    if x.len() <= 2 {
        return x;
    }
    let n = x[0].len();
    let side = |odd: usize| {
        let chs: Vec<&Vec<f32>> = x.iter().skip(odd).step_by(2).collect();
        let k = chs.len() as f32;
        (0..n)
            .map(|i| chs.iter().map(|c| c[i]).sum::<f32>() / k)
            .collect()
    };
    vec![side(0), side(1)]
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// The original at 48 kHz, read in order and seekable to the frame.
struct Original {
    dec: Decoder,
    rate: u32,
    channels: usize,
    conv: Converter,
    /// Converted frames from `at`.
    ready: Vec<Vec<f32>>,
    at: u64,
    ended: bool,
}

impl Original {
    /// Its `track`th sound track (0: the first), the one cleaned.
    fn open(path: &Path, ffmpeg: Option<&Path>, track: usize) -> Result<Original, DecodeError> {
        let dec = Decoder::open_track(path, ffmpeg, track)?;
        let (rate, channels) = (dec.info().rate, dec.info().channels);
        let conv = Converter::new(rate, RATE as u32, channels)
            .ok_or_else(|| DecodeError::Unsupported(format!("{rate} Hz")))?;
        Ok(Original {
            dec,
            rate,
            channels,
            conv,
            ready: vec![Vec::new(); channels],
            at: 0,
            ended: false,
        })
    }

    /// Start over at `to` (48 kHz): the converter starts a little before,
    /// on a frame where both rates meet, and settles by then.
    fn seek(&mut self, to: u64) -> Result<(), DecodeError> {
        let rate = self.rate as u64;
        let g = gcd(rate, RATE);
        let (step48, step_src) = (RATE / g, rate / g);
        let from48 = to.saturating_sub(WARM) / step48 * step48;
        self.dec.seek(from48 / step48 * step_src)?;
        self.conv = Converter::new(self.rate, RATE as u32, self.channels)
            .ok_or_else(|| DecodeError::Unsupported(format!("{} Hz", self.rate)))?;
        self.ready = vec![Vec::new(); self.channels];
        self.at = from48;
        self.ended = false;
        self.drop_to(to)
    }

    fn drop_to(&mut self, to: u64) -> Result<(), DecodeError> {
        while self.at < to {
            let skip = ((to - self.at) as usize).min(self.ready[0].len());
            if skip == 0 && !self.decode()? {
                self.at = to;
                break;
            }
            for c in &mut self.ready {
                c.drain(..skip);
            }
            self.at += skip as u64;
        }
        Ok(())
    }

    /// One more block into `ready`; false at the end.
    fn decode(&mut self) -> Result<bool, DecodeError> {
        if self.ended {
            return Ok(false);
        }
        let out = match self.dec.next_block()? {
            Some(b) => self.conv.push(&b),
            None => {
                self.ended = true;
                self.conv.finish()
            }
        };
        for (r, o) in self.ready.iter_mut().zip(out) {
            r.extend_from_slice(&o);
        }
        Ok(true)
    }

    /// Frames `[to, to + n)`, silence past the end.
    fn read(&mut self, to: u64, n: usize) -> Result<Vec<Vec<f32>>, DecodeError> {
        if to < self.at || to > self.at + RATE {
            self.seek(to)?;
        } else {
            self.drop_to(to)?;
        }
        while self.ready[0].len() < n && self.decode()? {}
        let mut out = vec![vec![0f32; n]; self.channels];
        for (o, r) in out.iter_mut().zip(&mut self.ready) {
            let k = n.min(r.len());
            o[..k].copy_from_slice(&r[..k]);
            r.drain(..k);
        }
        self.at += n as u64;
        Ok(out)
    }
}

/// What plays: the sample generator, without any process (unit-tested).
pub struct FileSource {
    cache: Cache,
    cache_dir: PathBuf,
    orig: Original,
    blend: Blend,
    channels: usize,
    pos: u64,
    /// The length (48 kHz), as known so far.
    frames: u64,
    lit: Vec<(u64, u64)>,
    done: bool,
    /// Recent progress of the pass: (when, frames cleaned).
    progress: VecDeque<(Instant, u64)>,
    waiting: bool,
    /// Fading out before a jump to `.0` (`None`: a stop); frames done.
    seek: Option<(Option<u64>, usize)>,
    fade_in: usize,
    /// Fading out at the end of the cleaned part; frames done.
    tip_fade: Option<usize>,
    /// The gain of the last frame out: 0 after a fade out (or before the
    /// first), when stopping needs no fade.
    last_gain: f32,
    stopped: bool,
}

impl FileSource {
    /// `job` as the daemon reports it, from frame `at`, at `strength` (the
    /// original's share, see `mix::alpha`).
    pub fn open(
        job: &FileJob,
        ffmpeg: Option<&Path>,
        at: u64,
        strength: f32,
    ) -> Result<FileSource, String> {
        let cache =
            Cache::open(Path::new(&job.cache), job.stored).map_err(|e| format!("cache: {e}"))?;
        let mut orig =
            Original::open(Path::new(&job.path), ffmpeg, job.track).map_err(|e| e.to_string())?;
        let frames = job.frames.unwrap_or(0);
        let at = at.min(frames);
        if at > 0 {
            orig.seek(at).map_err(|e| e.to_string())?;
        }
        let mut s = FileSource {
            cache,
            cache_dir: PathBuf::from(&job.cache),
            channels: out_channels(orig.channels),
            orig,
            blend: Blend::new(strength),
            pos: at,
            frames,
            lit: Vec::new(),
            done: false,
            progress: VecDeque::new(),
            waiting: false,
            seek: None,
            fade_in: SEEK_FADE,
            tip_fade: None,
            last_gain: 0.0,
            stopped: false,
        };
        s.set_lit(
            &job.lit,
            job.state == JobState::Done,
            job.frames,
            Instant::now(),
        );
        Ok(s)
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn position(&self) -> u64 {
        self.pos
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Caught up with the pass: nothing plays until it is ahead again.
    pub fn waiting(&self) -> bool {
        self.waiting
    }

    /// The end of the file, or a finished stop.
    pub fn ended(&self) -> bool {
        (self.stopped && self.seek.is_none()) || (self.done && self.pos >= self.frames)
    }

    /// The pass's progress (the daemon's snapshot). `frames` is the length
    /// as known now.
    pub fn set_lit(&mut self, lit: &[(u64, u64)], done: bool, frames: Option<u64>, now: Instant) {
        let total: u64 = lit.iter().map(|(a, b)| b - a).sum();
        if self.progress.back().is_some_and(|&(_, t)| t > total) {
            self.progress.clear(); // started over
        }
        self.progress.push_back((now, total));
        while self
            .progress
            .front()
            .is_some_and(|&(t, _)| now.duration_since(t) > SPEED_WINDOW)
        {
            self.progress.pop_front();
        }
        self.lit = lit.to_vec();
        self.done = done;
        if let Some(f) = frames {
            self.frames = f;
        }
    }

    /// The channels in the cache, as the daemon reports them: a pass that
    /// started over with every channel writes a new cache.
    pub fn set_stored(&mut self, stored: usize) {
        if stored != self.cache.channels() {
            match Cache::open(&self.cache_dir, stored) {
                Ok(c) => self.cache = c,
                Err(e) => eprintln!("[hushmic] file playback: cache: {e}"),
            }
        }
    }

    /// The pass's speed in real time over its recent progress (0 before it
    /// has any).
    pub fn speed(&self) -> f64 {
        match (self.progress.front(), self.progress.back()) {
            (Some(&(t0, a)), Some(&(t1, b))) if t1 > t0 => {
                (b - a) as f64 / RATE as f64 / (t1 - t0).as_secs_f64()
            }
            _ => 0.0,
        }
    }

    pub fn set_strength(&mut self, a: f32) {
        self.blend.set_strength(a);
    }

    pub fn hold(&mut self, on: bool) {
        self.blend.hold(on);
    }

    /// The original's share once any ramp is through: what is heard.
    pub fn heard_alpha(&self) -> f32 {
        self.blend.target()
    }

    /// Jump to `to` after a 5 ms fade out.
    pub fn seek(&mut self, to: u64) {
        let to = to.min(self.frames);
        let done = self.seek.map_or(0, |(_, d)| d);
        self.seek = Some((Some(to), done));
    }

    /// Go on from `to` at once, fading in, with a hold or a new strength
    /// already in full (the restart player: nothing sounds in between).
    #[cfg(unix)]
    pub(super) fn jump(&mut self, to: u64) {
        self.pos = to.min(self.frames);
        self.seek = None;
        self.tip_fade = None;
        self.fade_in = SEEK_FADE;
        self.last_gain = 0.0;
        self.waiting = false;
        self.blend.settle();
    }

    /// Fade out from here and end (Stop).
    pub fn finish(&mut self) {
        let done = self.seek.map_or(0, |(_, d)| d);
        self.seek = Some((None, done));
        self.stopped = true;
    }

    /// The end of the cleaned part from `at`: the end of its range, or
    /// `at` where nothing is cleaned.
    fn lit_end(&self, at: u64) -> u64 {
        if self.done {
            return self.frames;
        }
        self.lit
            .iter()
            .find(|&&(a, b)| a <= at && at < b)
            .map_or(at, |&(_, b)| b)
    }

    /// How far playback may go from `pos` right now.
    fn playable_end(&self) -> u64 {
        // Held all the way, the original alone plays on.
        if self.blend.held_fully() {
            return self.frames;
        }
        self.lit_end(self.pos)
    }

    /// Waiting at the end of the cleaned part: go on once enough beyond
    /// it is cleaned, the pass is done, or the original is held.
    fn may_resume(&self) -> bool {
        if self.done || self.blend.held_fully() {
            return true;
        }
        let end = self.lit_end(self.pos);
        end >= self.frames || end - self.pos >= resume_ahead(self.speed())
    }

    /// Up to `max` frames, interleaved. Empty while waiting and at the end.
    pub fn render(&mut self, max: usize) -> Result<Vec<f32>, String> {
        // A jump or a stop, once faded out (at once while nothing sounds).
        if let Some((to, done)) = self.seek {
            if done >= SEEK_FADE || self.waiting || self.last_gain == 0.0 {
                self.seek = None;
                self.tip_fade = None;
                self.last_gain = 0.0;
                match to {
                    Some(to) => {
                        self.pos = to;
                        self.fade_in = SEEK_FADE;
                        self.waiting = false;
                    }
                    None => return Ok(Vec::new()),
                }
            }
        }
        if self.stopped && self.seek.is_none() {
            return Ok(Vec::new());
        }
        if self.waiting {
            // Nothing sounds: a hold or a new strength applies at once.
            self.blend.settle();
            if !self.may_resume() {
                return Ok(Vec::new());
            }
            self.waiting = false;
            self.fade_in = SEEK_FADE;
        }
        if self.done && self.pos >= self.frames {
            return Ok(Vec::new());
        }
        let playable = self.playable_end().min(self.frames);
        let room = playable.saturating_sub(self.pos);
        // 5 ms are kept in hand before the end of the cleaned part: if
        // playback has to wait there, it fades out over them.
        let reserve = if playable < self.frames {
            SEEK_FADE as u64
        } else {
            0
        };
        if self.seek.is_none() && self.tip_fade.is_none() && room <= reserve {
            if room == 0 && self.last_gain == 0.0 {
                self.waiting = true;
                return Ok(Vec::new());
            }
            // Past the end of it while sounding (a hold let go): the fade
            // runs on the original.
            self.tip_fade = Some(0);
        }
        let mut n = max.min((self.frames - self.pos) as usize);
        n = match (self.seek, self.tip_fade) {
            (Some((_, d)), _) | (None, Some(d)) => n.min(SEEK_FADE - d),
            (None, None) => n.min((room - reserve) as usize),
        };
        if n == 0 {
            // The stated length reached before the pass knows the real one.
            self.waiting = true;
            return Ok(Vec::new());
        }
        let clean = self.cache.read(self.pos, n).map_err(|e| e.to_string())?;
        let orig = self.orig.read(self.pos, n).map_err(|e| e.to_string())?;
        let mixed = downmix(self.blend.mix(&clean, &orig));
        let mut out = Vec::with_capacity(n * self.channels);
        let mut g = 1.0f32;
        for i in 0..n {
            g = 1.0;
            if let Some((_, done)) = self.seek.as_mut() {
                *done += 1;
                g *= 1.0 - *done as f32 / SEEK_FADE as f32;
            }
            if let Some(done) = self.tip_fade.as_mut() {
                *done += 1;
                g *= 1.0 - *done as f32 / SEEK_FADE as f32;
            }
            if self.fade_in > 0 {
                g *= (SEEK_FADE - self.fade_in + 1) as f32 / SEEK_FADE as f32;
                self.fade_in -= 1;
            }
            // The file's last 5 ms fade out: it ends without a click.
            let left = self.frames - self.pos - i as u64;
            if left < SEEK_FADE as u64 {
                g *= left as f32 / SEEK_FADE as f32;
            }
            for ch in &mixed {
                out.push(ch[i] * g);
            }
        }
        self.last_gain = g;
        self.pos += n as u64;
        if self.tip_fade.is_some_and(|d| d >= SEEK_FADE) {
            // Faded out: wait there, unless more is cleaned by now.
            self.tip_fade = None;
            self.fade_in = SEEK_FADE;
        }
        Ok(out)
    }
}

#[cfg(any(windows, test))]
impl Source for FileSource {
    const NAME: &'static str = "file playback";

    fn channels(&self) -> usize {
        self.channels
    }

    fn position(&self) -> u64 {
        self.pos
    }

    fn seek(&mut self, to: u64) -> u64 {
        FileSource::seek(self, to);
        to.min(self.frames)
    }

    fn seeking(&self) -> bool {
        self.seek.is_some()
    }

    fn next(&mut self, max: usize) -> Result<Next, String> {
        let block = self.render(max)?;
        Ok(match block.is_empty() {
            false => Next::Sound(block),
            true if self.ended() => Next::End,
            true => Next::Wait,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caught_up_playback_waits_for_more_the_slower_the_pass() {
        assert_eq!(resume_ahead(2.0), 96_000, "faster than real time: 2 s");
        assert_eq!(resume_ahead(1.0), 96_000);
        assert_eq!(resume_ahead(0.5), 720_000, "half: 15 s");
        assert_eq!(resume_ahead(0.0), 1_440_000, "stalled: 30 s");
        assert_eq!(resume_ahead(0.95), 96_000, "1.5 s is under the 2 s floor");
    }

    #[test]
    fn more_than_two_channels_are_heard_as_two() {
        assert_eq!(out_channels(1), 1);
        assert_eq!(out_channels(6), 2);
        let x = vec![
            vec![1.0],
            vec![2.0],
            vec![3.0],
            vec![4.0],
            vec![5.0],
            vec![6.0],
        ];
        assert_eq!(downmix(x), vec![vec![3.0], vec![4.0]]);
        assert_eq!(
            downmix(vec![vec![1.0], vec![2.0]]),
            vec![vec![1.0], vec![2.0]]
        );
    }
}
