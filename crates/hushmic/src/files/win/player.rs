// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Playing a file on the Files page ([`FileSource`]) on the output the user
//! hears, through the [`feeder`](crate::miccheck::win::feeder): a hold and a
//! new strength are heard at once, and nothing of the file is ever written
//! to another one.

pub use super::source::FileSource;
use crate::appstate::{FileJob, JobState};
use crate::miccheck::mixer::PlayerState;
use crate::miccheck::win::feeder::{Feeder, Open};
use std::time::Instant;

/// A file playing. Dropping it fades the sound out.
pub struct FilePlayer(Feeder<FileSource>);

impl FilePlayer {
    /// Play `source` (opened at its start position).
    #[cfg(windows)]
    pub fn start(source: FileSource) -> FilePlayer {
        FilePlayer::on(crate::miccheck::win::speakers::speakers, source)
    }

    /// The same on what `open` opens.
    fn on(open: impl Open, source: FileSource) -> FilePlayer {
        FilePlayer(Feeder::start(source, open))
    }

    pub fn seek(&self, to: u64) {
        self.0.seek(to);
    }

    pub fn hold(&self, on: bool) {
        self.0.change(move |s| s.hold(on));
    }

    pub fn set_strength(&self, a: f32) {
        self.0.change(move |s| s.set_strength(a));
    }

    /// The daemon's latest word on the pass.
    pub fn set_lit(&self, job: &FileJob) {
        let j = job.clone();
        self.0.change(move |s| {
            s.set_stored(j.stored);
            s.set_lit(&j.lit, j.state == JobState::Done, j.frames, Instant::now());
        });
    }

    /// The playhead (48 kHz frames): what is heard now, by the output's
    /// own clock.
    pub fn position(&self) -> u64 {
        self.0.playhead().heard(Instant::now())
    }

    /// Waiting for the pass at the end of the cleaned part.
    pub fn waiting(&self) -> bool {
        self.0.waiting()
    }

    pub fn poll(&self) -> PlayerState {
        self.0.state()
    }

    pub fn stop(&mut self) {
        self.0.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::super::cache::Cache;
    use super::super::decode::Decoder;
    use super::super::mix::{HOLD_RAMP, STRENGTH_RAMP};
    use super::*;
    use crate::miccheck::mixer::SEEK_FADE;
    use crate::miccheck::win::feeder::desk::{self, settled, until, Desk};
    use crate::miccheck::win::feeder::{Next, Source};
    use std::path::PathBuf;

    const FRAMES: u64 = 48_000;

    /// How loud the cleaned frame `i` is: it says which one it is.
    fn clean(i: usize) -> f32 {
        (i + 1) as f32 / 65_536.0
    }

    fn recording() -> PathBuf {
        let files = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/files");
        PathBuf::from(files).join("master_48k_mono.wav")
    }

    fn original() -> Vec<f32> {
        let mut decoder = Decoder::open(&recording(), None).unwrap();
        let mut x = Vec::new();
        while let Some(block) = decoder.next_block().unwrap() {
            x.extend_from_slice(&block[0]);
        }
        x
    }

    /// The recording, cleaned as far as `lit`; its cache goes with it.
    struct Job(FileJob);

    impl Job {
        fn new(name: &str, lit: u64) -> Job {
            let dir = format!("hushmic-{name}-{}", std::process::id());
            let dir = std::env::temp_dir().join(dir);
            std::fs::create_dir_all(&dir).unwrap();
            let all = (0..FRAMES as usize).map(clean).collect();
            Cache::create(&dir, 1).unwrap().write(0, &[all]).unwrap();
            let mut job = Job(FileJob {
                path: recording().display().to_string(),
                cache: dir.display().to_string(),
                stored: 1,
                channels: 1,
                frames: Some(FRAMES),
                ..FileJob::default()
            });
            job.cleaned(lit);
            job
        }

        fn cleaned(&mut self, lit: u64) {
            self.0.lit = vec![(0, lit)];
            self.0.state = match lit {
                FRAMES => JobState::Done,
                _ => JobState::Cleaning,
            };
        }

        fn play(&self, at: u64) -> (FilePlayer, Desk) {
            let source = FileSource::open(&self.0, None, at, 0.0).unwrap();
            desk::play(|open| FilePlayer::on(open, source))
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0.cache);
        }
    }

    #[test]
    fn a_hold_and_a_strength_are_heard_where_it_plays() {
        let job = Job::new("holds", FRAMES);
        let (p, mut desk) = job.play(4_800);
        let original = original();
        let mut hears = |share: f32, ramp: usize, change: fn(&FilePlayer)| {
            desk.is_full();
            change(&p);
            settled(&p.0);
            let x = desk.take(desk.ready() + ramp + 1);
            let at = 4_800 + desk.given - 1;
            let want = (1.0 - share) * clean(at) + share * original[at];
            let off = (x.last().unwrap() - want).abs();
            assert!(off < 1e-6, "{off} off");
        };
        hears(0.0, SEEK_FADE, |_| ());
        hears(0.25, STRENGTH_RAMP, |p| p.set_strength(0.25));
        hears(1.0, HOLD_RAMP, |p| p.hold(true));
        hears(1.0, STRENGTH_RAMP, |p| p.set_strength(0.5));
        hears(0.5, HOLD_RAMP, |p| p.hold(false));
    }

    #[test]
    fn a_seek_goes_to_the_frame_and_no_further_than_the_end() {
        let job = Job::new("seeks", FRAMES);
        let (p, mut desk) = job.play(30_000);
        assert_eq!(p.position(), 30_000, "where it begins");
        desk.take(4_800);
        desk.shows(p.0.playhead(), 2_000, 32_000);
        desk.is_full();
        p.seek(9_000);
        assert_eq!(p.position(), 9_000, "at once");
        settled(&p.0);
        let x = desk.take(desk.ready() + 2 * SEEK_FADE + 1);
        let at = 9_000 + SEEK_FADE;
        assert_eq!(*x.last().unwrap(), clean(at));
        desk.shows(p.0.playhead(), desk.given as u64, at as u64 + 1);
        p.seek(FRAMES * 2);
        settled(&p.0);
        until("it knows its end", || p.position() == FRAMES);
        desk.take(48_000);
        desk.finishes();
        until("it ends", || p.poll() == PlayerState::Ended);
        assert_eq!(p.position(), FRAMES);
    }

    /// The feeder marks where the jump is heard: it comes with the first
    /// frame of a block.
    #[test]
    fn the_feeder_is_told_when_a_jump_comes_and_where_it_goes() {
        let job = Job::new("jumps", FRAMES);
        let mut s = FileSource::open(&job.0, None, 0, 0.0).unwrap();
        let next = |s: &mut FileSource| match s.next(480) {
            Ok(Next::Sound(x)) => x.len(),
            _ => 0,
        };
        assert_eq!(next(&mut s), 480);
        assert_eq!(Source::seek(&mut s, 9_000), 9_000);
        assert!(s.seeking());
        assert_eq!(next(&mut s), SEEK_FADE, "the fade out alone");
        assert!(s.seeking());
        assert_eq!(next(&mut s), 480);
        assert!(!s.seeking());
        assert_eq!(s.position(), 9_480);
        assert_eq!(Source::seek(&mut s, FRAMES * 2), FRAMES);
    }

    /// It waits in silence, and goes on with the same frame.
    #[test]
    fn a_file_waits_for_its_cleaning() {
        let mut job = Job::new("waits", 24_000);
        let (p, mut desk) = job.play(0);
        let x = desk.take(24_000 + 4_800);
        assert_eq!(x[23_000], clean(23_000));
        assert!(x[24_000..].iter().all(|v| *v == 0.0));
        assert!(p.waiting() && p.poll() == PlayerState::Playing);
        desk.shows(p.0.playhead(), 24_000 + 4_000, 24_000);
        assert_eq!(p.position(), 24_000, "it stands");
        job.cleaned(FRAMES);
        p.set_lit(&job.0);
        let rest = desk.take(48_000);
        let silent = rest.iter().take_while(|v| **v == 0.0).count();
        assert_eq!(rest.len() - silent, 24_000, "the rest, and then the end");
        assert_eq!(rest[silent + 1_000], clean(25_000));
        assert!(!p.waiting());
        desk.finishes();
        until("it ends", || p.poll() == PlayerState::Ended);
        assert_eq!(p.position(), FRAMES);
    }

    /// A pass that began again with every channel writes another cache in
    /// its place.
    #[test]
    fn a_cache_is_read_as_it_was_written_last() {
        let mut job = Job::new("again", FRAMES);
        let (p, mut desk) = job.play(0);
        desk.take(4_800);
        desk.is_full();
        let left = (0..FRAMES as usize).map(|i| -clean(i)).collect();
        let both = [left, vec![0.0; FRAMES as usize]];
        let cache = Cache::create(job.0.cache.as_ref(), 2).unwrap();
        cache.write(0, &both).unwrap();
        job.0.stored = 2;
        p.set_lit(&job.0);
        settled(&p.0);
        let x = desk.take(desk.ready() + 1);
        assert_eq!(*x.last().unwrap(), -clean(desk.given - 1));
    }

    #[test]
    fn a_stop_leaves_the_playhead_where_it_is() {
        let job = Job::new("stops", FRAMES);
        let (mut p, mut desk) = job.play(9_000);
        desk.take(2_000);
        desk.shows(p.0.playhead(), 1_000, 10_000);
        p.stop();
        assert_eq!(desk.buffer(480).0, SEEK_FADE);
        desk.finishes();
        until("it ends", || p.poll() == PlayerState::Ended);
        assert!((10_000..12_240).contains(&p.position()));
    }
}
