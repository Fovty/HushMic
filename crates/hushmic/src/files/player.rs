// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Playing a file on the Files page ([`FileSource`]) on PipeWire.
//!
//! Like Mic check's player it feeds one `pw-cat` stream itself, 10 ms at a
//! time with about 40 ms queued, so the hold and the strength take effect
//! within a block and the playhead is the feeder's position minus what is
//! still queued.
//!
//! Where `pw-cat` cannot play from a pipe (it ends at once), the restart
//! player takes over from the playhead, as Mic check's does: it writes a
//! WAV of the next stretch (up to the end of the cleaned part, 2 s after a
//! start, 20 s after that) and plays it with `pw-play`, rendering the
//! stretch after it into a second file meanwhile. It starts over from the
//! playhead on a seek, or on a hold or strength change that changes what
//! is heard. Each start-over, and each move to the next stretch, is a
//! short gap (pw-play starting). Once a restart player has played, every
//! later file in this process starts there.

pub use super::source::FileSource;
use crate::appstate::{FileJob, JobState};
use crate::miccheck::clock::PlayClock;
use crate::miccheck::mixer::{PlayerState, SEEK_FADE};
use crate::miccheck::proc::{self, Purpose};
use std::io::Write;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const RATE: u64 = 48_000;
/// Frames per block fed: 10 ms.
const BLOCK: usize = 480;
/// Frames kept queued in the pipe ahead of pw-cat.
const LEAD: usize = 1920;
/// The lead plus a block of stereo f32 always fits.
const PIPE_BYTES: libc::c_int = 32_768;
/// No progress for this long while playing (and not waiting): no output.
const STALL: Duration = Duration::from_secs(3);
/// Stop: the queued audio and a 5 ms fade play out within this.
const STOP_GRACE: Duration = Duration::from_millis(150);
/// The restart player's longest stretch: 20 s.
const CHUNK: usize = 960_000;
/// Its first stretch after a start or a start-over: 2 s, so it sounds
/// soon (rendering 20 s takes about 0.15 s in a release build).
const FIRST_CHUNK: usize = 96_000;
/// While one stretch plays, the next is rendered this much at a time
/// (1 s), so the thread keeps answering a stop or a seek.
const STEP: usize = 48_000;
/// The restart player starts over at most this often while the strength
/// is dragged.
const MIN_RESTART: Duration = Duration::from_millis(200);
/// A pw-cat (or pw-play) that ends within this of its start never played.
const EARLY: Duration = Duration::from_millis(500);
/// The restart players' WAVs in the runtime dir start with this; see
/// [`remove_files`].
const PLAY_FILE_PREFIX: &str = "files-play-";
/// A pw-cat could not play from a pipe and the restart player could: every
/// file plays through the restart player from then on. Set only once a
/// restart player has played, so a pw-cat that failed for another reason
/// (no PipeWire for a moment) does not make it stick.
static RESTART_ONLY: AtomicBool = AtomicBool::new(false);

/// Whether files play through the restart player in this process.
pub fn restart_only() -> bool {
    RESTART_ONLY.load(Ordering::Relaxed)
}

/// Tests: start with or without the restart player.
#[doc(hidden)]
pub fn set_restart_only(on: bool) {
    RESTART_ONLY.store(on, Ordering::Relaxed);
}

/// Delete the restart players' WAVs a crashed window left in `dir` (the
/// runtime dir): what was playing of the user's recording must not
/// outlive the window. The daemon calls this through
/// `miccheck::remove_files` at start, at exit and when the window ends.
pub fn remove_files(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(PLAY_FILE_PREFIX) && name.ends_with(".wav") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

#[derive(Default)]
struct Ctl {
    seek: Option<u64>,
    hold: Option<bool>,
    strength: Option<f32>,
    /// The daemon's latest word on the job.
    job: Option<FileJob>,
    stop: bool,
    heard: u64,
    waiting: bool,
    state: Option<PlayerState>,
    /// The playhead's clock while the pipe player plays (not the restart
    /// player's: its playhead is the wall clock).
    clock: Option<Arc<PlayClock>>,
}

/// A file playing. Dropping it stops the sound.
pub struct FilePlayer {
    ctl: Arc<Mutex<Ctl>>,
    thread: Option<JoinHandle<()>>,
}

impl FilePlayer {
    /// Play `source` (opened at its start position).
    pub fn start(source: FileSource) -> FilePlayer {
        let ctl = Arc::new(Mutex::new(Ctl {
            heard: source.position(),
            ..Ctl::default()
        }));
        let feeder_ctl = Arc::clone(&ctl);
        let thread = std::thread::Builder::new()
            .name("hushmic-file-play".into())
            .spawn(move || {
                let state = if restart_only() {
                    feed_restart(source, &feeder_ctl, true)
                } else {
                    feed(source, &feeder_ctl)
                };
                feeder_ctl.lock().unwrap().state = Some(state);
            })
            .ok();
        if thread.is_none() {
            ctl.lock().unwrap().state = Some(PlayerState::Failed { early: true });
        }
        FilePlayer { ctl, thread }
    }

    pub fn seek(&self, to: u64) {
        self.ctl.lock().unwrap().seek = Some(to);
    }

    pub fn hold(&self, on: bool) {
        self.ctl.lock().unwrap().hold = Some(on);
    }

    pub fn set_strength(&self, a: f32) {
        self.ctl.lock().unwrap().strength = Some(a);
    }

    /// The daemon's latest word on the pass.
    pub fn set_lit(&self, job: &FileJob) {
        self.ctl.lock().unwrap().job = Some(job.clone());
    }

    /// The playhead (48 kHz frames): what is heard now, read off the
    /// audio's clock while the pipe player plays.
    pub fn position(&self) -> u64 {
        let c = self.ctl.lock().unwrap();
        match (&c.clock, c.state) {
            (Some(clock), None) => clock.heard(Instant::now()),
            _ => c.heard,
        }
    }

    /// Waiting for the pass at the end of the cleaned part.
    pub fn waiting(&self) -> bool {
        self.ctl.lock().unwrap().waiting
    }

    pub fn poll(&self) -> PlayerState {
        self.ctl
            .lock()
            .unwrap()
            .state
            .unwrap_or(PlayerState::Playing)
    }

    pub fn stop(&mut self) {
        self.ctl.lock().unwrap().stop = true;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for FilePlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn queued_bytes(fd: i32) -> usize {
    let mut n: libc::c_int = 0;
    // SAFETY: FIONREAD writes one int; on Linux it reports the bytes in
    // the pipe from either end.
    if unsafe { libc::ioctl(fd, libc::FIONREAD, &mut n) } == 0 {
        n.max(0) as usize
    } else {
        0
    }
}

/// The feeder thread (Mic check's, with a source that can wait). Owns and
/// reaps the child.
fn feed(mut src: FileSource, ctl: &Mutex<Ctl>) -> PlayerState {
    let ch = src.channels();
    let mut child = match proc::spawn_feed_as(Purpose::File, ch) {
        Ok(c) => c,
        Err(_) => return PlayerState::Failed { early: true },
    };
    let Some(mut stdin) = child.stdin.take() else {
        proc::stop_child(&mut child);
        return PlayerState::Failed { early: true };
    };
    let fd = stdin.as_raw_fd();
    // SAFETY: plain fcntl on our pipe end; failure keeps the default size.
    unsafe { libc::fcntl(fd, libc::F_SETPIPE_SZ, PIPE_BYTES) };
    let started = Instant::now();
    let clock = Arc::new(PlayClock::new(ch, src.position()));
    ctl.lock().unwrap().clock = Some(Arc::clone(&clock));
    let _latency = crate::miccheck::outlat::Watch::start(child.id(), Arc::clone(&clock));
    // The restart player's place if this pw-cat ends at once: the playhead,
    // never before the last seek's target (blocks from before the seek can
    // still be queued; nor is what pw-cat has read counted from before it).
    let mut floor = src.position();
    let mut heard = src.position();
    let mut bytes = Vec::with_capacity(BLOCK * ch * 4);
    let mut written_any = false;
    // frames written into the pipe, so far
    let mut written = 0;
    let mut last_heard = (src.position(), Instant::now());
    let mut stopping: Option<Instant> = None;
    let fail = |child: &mut std::process::Child, early: bool| {
        proc::stop_child(child);
        PlayerState::Failed { early }
    };
    loop {
        {
            let mut c = ctl.lock().unwrap();
            if c.stop && stopping.is_none() {
                src.finish();
                stopping = Some(Instant::now());
            }
            if stopping.is_none() {
                if let Some(to) = c.seek.take() {
                    src.seek(to);
                    floor = to.min(src.frames());
                    heard = floor;
                    // the playhead starts over there (the reading lags
                    // the jump while the pipe drains)
                    clock.reset(floor);
                }
                if let Some(on) = c.hold.take() {
                    src.hold(on);
                }
                if let Some(a) = c.strength.take() {
                    src.set_strength(a);
                }
            }
            if let Some(j) = c.job.take() {
                src.set_stored(j.stored);
                src.set_lit(&j.lit, j.state == JobState::Done, j.frames, Instant::now());
            }
        }
        if stopping.is_some_and(|t| t.elapsed() > STOP_GRACE) {
            proc::stop_child(&mut child);
            return PlayerState::Ended;
        }
        // pw-cat gone: it exited, or a write found the pipe closed (EPIPE),
        // whichever is seen first.
        let mut gone = matches!(child.try_wait(), Ok(Some(_)));
        let mut queued = 0;
        if !gone {
            queued = queued_bytes(fd) / (4 * ch);
            while queued < LEAD {
                let block = match src.render(BLOCK) {
                    Ok(b) if !b.is_empty() => b,
                    Ok(_) => break,
                    Err(e) => {
                        eprintln!("[hushmic] file playback: {e}");
                        return fail(&mut child, !written_any);
                    }
                };
                bytes.clear();
                for s in &block {
                    bytes.extend_from_slice(&s.to_le_bytes());
                }
                if stdin.write_all(&bytes).is_err() {
                    gone = true;
                    break;
                }
                written_any = true;
                written += block.len() / ch;
                queued += block.len() / ch;
            }
        }
        if gone {
            // Early: nothing went out (it never read the pipe; on a loaded
            // machine it can take a while to end), or it ended at once.
            let read_none = queued_bytes(fd) / (4 * ch) >= written;
            proc::stop_child(&mut child);
            let early = !written_any || read_none || started.elapsed() < EARLY;
            if early && stopping.is_none() {
                // This pw-cat cannot play from a pipe: the restart player,
                // from the same place.
                src.jump(heard.max(floor));
                ctl.lock().unwrap().clock = None;
                return feed_restart(src, ctl, false);
            }
            if src.ended() {
                return PlayerState::Ended;
            }
            return PlayerState::Failed { early };
        }
        let now = Instant::now();
        clock.observe(src.position().saturating_sub(queued as u64).max(floor), now);
        heard = clock.heard(now);
        {
            let mut c = ctl.lock().unwrap();
            c.heard = heard;
            c.waiting = src.waiting();
        }
        if heard != last_heard.0 || src.waiting() || stopping.is_some() {
            last_heard = (heard, Instant::now());
        } else if last_heard.1.elapsed() > STALL {
            return fail(&mut child, false);
        }
        if src.ended() && queued == 0 {
            // Everything is with pw-cat: close the pipe and let it drain.
            drop(stdin);
            let deadline = Instant::now() + Duration::from_secs(1);
            while Instant::now() < deadline {
                if let Ok(Some(_)) = child.try_wait() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            proc::stop_child(&mut child);
            ctl.lock().unwrap().heard = src.position();
            return PlayerState::Ended;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The next stretch for the restart player, rendered a piece at a time
/// (so the thread keeps answering): up to the end of the cleaned part or
/// the file, at most `want` frames. A stretch cut at `want` fades out over
/// its last 5 ms, and the next one fades in.
struct Next {
    /// Interleaved.
    samples: Vec<f32>,
    from: u64,
    want: usize,
    /// Rendered all it will be.
    complete: bool,
    /// Written, into which of the two files: the one not playing when it
    /// was written, which is the one to play (the stretch that played
    /// there may have ended since).
    written: Option<usize>,
}

impl Next {
    fn new(from: u64, want: usize) -> Next {
        Next {
            samples: Vec::new(),
            from,
            want,
            complete: false,
            written: None,
        }
    }

    fn frames(&self, ch: usize) -> usize {
        self.samples.len() / ch
    }

    /// Render up to `step` frames more. Once complete, an empty stretch
    /// means nothing plays now (caught up, or the end).
    fn render(&mut self, src: &mut FileSource, step: usize) -> Result<(), String> {
        let ch = src.channels();
        let stop = self.frames(ch).saturating_add(step).min(self.want);
        while self.frames(ch) < stop {
            let b = src.render((stop - self.frames(ch)).min(BLOCK * 10))?;
            if b.is_empty() {
                self.complete = true;
                return Ok(());
            }
            self.samples.extend(b);
        }
        if self.frames(ch) >= self.want {
            self.complete = true;
            if src.position() < src.frames() {
                let n = self.frames(ch);
                for k in 0..SEEK_FADE.min(n) {
                    let g = k as f32 / SEEK_FADE as f32;
                    for v in &mut self.samples[(n - 1 - k) * ch..(n - k) * ch] {
                        *v *= g;
                    }
                }
                src.jump(src.position());
            }
        }
        Ok(())
    }
}

/// The restart player's thread: one `pw-play` of a WAV at a time, the
/// playhead counted from when it started, the next stretch rendered into
/// the other of two files while one plays. Owns and reaps the child.
/// `confirmed`: restart players have played in this process before.
fn feed_restart(mut src: FileSource, ctl: &Mutex<Ctl>, confirmed: bool) -> PlayerState {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let Some(dir) = proc::work_dir() else {
        return PlayerState::Failed { early: true };
    };
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let files = [0, 1].map(|k| dir.join(format!("{PLAY_FILE_PREFIX}{pid}-{n}-{k}.wav")));
    let state = restart_loop(&mut src, ctl, &files, confirmed);
    for f in &files {
        let _ = std::fs::remove_file(f);
    }
    state
}

/// One WAV playing: its `pw-play`, from which frame, since when, how long,
/// and which of the two files.
struct Stretch {
    child: Child,
    from: u64,
    at: Instant,
    len: u64,
    file: usize,
}

impl Stretch {
    fn heard(&self) -> u64 {
        let played = (self.at.elapsed().as_secs_f64() * RATE as f64) as u64;
        self.from + played.min(self.len)
    }

    fn stop(mut self) {
        proc::stop_child(&mut self.child);
    }
}

fn restart_loop(
    src: &mut FileSource,
    ctl: &Mutex<Ctl>,
    files: &[PathBuf; 2],
    mut confirmed: bool,
) -> PlayerState {
    let ch = src.channels();
    let mut playing: Option<Stretch> = None;
    // A start (or a start-over) plays a short stretch first, so it sounds
    // soon; the ones after it are long.
    let mut next = Next::new(src.position(), FIRST_CHUNK);
    let mut seek: Option<u64> = None;
    let mut changed = false;
    // A restart player has played: files start here from now on.
    fn confirm(confirmed: &mut bool) {
        if !*confirmed {
            *confirmed = true;
            RESTART_ONLY.store(true, Ordering::Relaxed);
        }
    }
    // A stretch this player ends: it played if it ran past EARLY (one that
    // fails on its own says so by its exit status instead, however long it
    // took to fail on a loaded machine).
    fn stop_played(p: Stretch, confirmed: &mut bool) {
        if p.at.elapsed() >= EARLY {
            confirm(confirmed);
        }
        p.stop();
    }
    loop {
        {
            let mut c = ctl.lock().unwrap();
            if c.stop {
                drop(c);
                if let Some(p) = playing.take() {
                    stop_played(p, &mut confirmed);
                }
                return PlayerState::Ended;
            }
            if let Some(to) = c.seek.take() {
                seek = Some(to.min(src.frames()));
            }
            // Only what changes what is heard starts over: the same hold
            // or strength again (as the page sends when a player arrives),
            // or a strength under a hold, does not.
            let was = src.heard_alpha();
            if let Some(on) = c.hold.take() {
                src.hold(on);
            }
            if let Some(a) = c.strength.take() {
                src.set_strength(a);
            }
            changed |= src.heard_alpha() != was;
            if let Some(j) = c.job.take() {
                src.set_stored(j.stored);
                src.set_lit(&j.lit, j.state == JobState::Done, j.frames, Instant::now());
            }
        }
        // A seek, a hold or a new strength: start over from the playhead
        // (or the seek's target), at most every MIN_RESTART.
        let since = playing.as_ref().map(|p| p.at.elapsed());
        if (seek.is_some() || changed) && since.is_none_or(|t| t >= MIN_RESTART) {
            let at = seek
                .take()
                .unwrap_or_else(|| playing.as_ref().map_or(next.from, Stretch::heard));
            if let Some(p) = playing.take() {
                stop_played(p, &mut confirmed);
            }
            src.jump(at);
            next = Next::new(at, FIRST_CHUNK);
            changed = false;
        }
        if let Some(p) = playing.as_mut() {
            match p.child.try_wait() {
                Ok(None) => {}
                Ok(Some(status)) if status.success() => {
                    let end = p.from + p.len;
                    playing = None;
                    ctl.lock().unwrap().heard = end;
                    confirm(&mut confirmed);
                }
                _ => {
                    let ran = p.at.elapsed() >= EARLY;
                    if let Some(p) = playing.take() {
                        p.stop();
                    }
                    return PlayerState::Failed {
                        early: !confirmed && !ran,
                    };
                }
            }
        }
        // The next stretch: a piece at a time while one plays, all of it
        // at once while nothing does.
        let step = if playing.is_some() { STEP } else { usize::MAX };
        if !next.complete {
            if let Err(e) = next.render(src, step) {
                eprintln!("[hushmic] file playback: {e}");
                return PlayerState::Failed { early: false };
            }
        }
        if next.complete && next.written.is_none() && !next.samples.is_empty() {
            let other = playing.as_ref().map_or(0, |p| 1 - p.file);
            if let Err(e) = proc::write_wav_as(&files[other], &next.samples, ch) {
                eprintln!("[hushmic] file playback: {e}");
                return PlayerState::Failed { early: !confirmed };
            }
            next.written = Some(other);
        }
        if playing.is_none() && next.complete {
            if let Some(file) = next.written {
                match proc::spawn_play_as(&files[file], Purpose::File) {
                    Ok(child) => {
                        let len = next.frames(ch) as u64;
                        playing = Some(Stretch {
                            child,
                            from: next.from,
                            at: Instant::now(),
                            len,
                            file,
                        });
                        next = Next::new(next.from + len, CHUNK);
                    }
                    Err(e) => {
                        eprintln!("[hushmic] file playback: {e}");
                        return PlayerState::Failed { early: !confirmed };
                    }
                }
            } else if src.ended() {
                ctl.lock().unwrap().heard = src.position();
                return PlayerState::Ended;
            } else {
                // Caught up with the pass: look again in a moment, and
                // sound soon once it is there, as at a start.
                next = Next::new(src.position(), FIRST_CHUNK);
            }
        }
        {
            let mut c = ctl.lock().unwrap();
            // A seek held back by MIN_RESTART shows where it goes.
            c.heard = match (seek, &playing) {
                (Some(to), _) => to,
                (None, Some(p)) => p.heard(),
                (None, None) => next.from,
            };
            c.waiting = playing.is_none() && src.waiting();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// ffmpeg for the originals symphonia cannot read.
pub fn ffmpeg() -> Option<PathBuf> {
    super::decode::which("ffmpeg")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::cache::Cache;

    #[test]
    fn the_restart_players_stretches_meet_with_a_fade() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/files/master_48k_mono.wav");
        let dir = std::env::temp_dir().join(format!("hushmic-chunk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cache = Cache::create(&dir, 1).unwrap();
        cache.write(0, &[vec![0.25f32; 48_000]]).unwrap();
        let job = FileJob {
            id: 1,
            path: fixture.display().to_string(),
            state: JobState::Done,
            cache: dir.display().to_string(),
            stored: 1,
            channels: 1,
            frames: Some(48_000),
            exact: true,
            lit: vec![(0, 48_000)],
            ..FileJob::default()
        };
        // The cleaned sound alone: 0.25 wherever no fade applies.
        let stretch = |s: &mut FileSource, want: usize, step: usize| {
            let mut n = Next::new(s.position(), want);
            while !n.complete {
                n.render(s, step).unwrap();
            }
            n.samples
        };
        let mut s = FileSource::open(&job, None, 0, 0.0).unwrap();
        let a = stretch(&mut s, 20_000, 7_000);
        assert_eq!(a.len(), 20_000, "in pieces, to the length it wants");
        assert!(a[0] < 0.01, "the first fades in");
        assert_eq!(a[10_000], 0.25);
        assert!(a[19_999] < 0.01 && a[19_759] > 0.24, "cut: 5 ms fade out");
        let b = stretch(&mut s, 20_000, usize::MAX);
        assert_eq!(b.len(), 20_000);
        assert!(b[0] < 0.01 && b[240] == 0.25, "the next fades in");
        let c = stretch(&mut s, 20_000, usize::MAX);
        assert_eq!(c.len(), 8_000, "up to the end");
        assert!(
            c[7_999] < 0.01 && c[7_000] == 0.25,
            "the file's own end fade"
        );
        assert!(s.ended());
        assert!(stretch(&mut s, 20_000, usize::MAX).is_empty());
        // A stretch ends at the end of the cleaned part, and waits there.
        let mut s = FileSource::open(&job, None, 0, 0.0).unwrap();
        s.set_lit(&[(0, 12_000)], false, None, Instant::now());
        assert_eq!(stretch(&mut s, 20_000, usize::MAX).len(), 12_000);
        assert!(s.waiting());
        assert!(stretch(&mut s, 20_000, usize::MAX).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_crashed_windows_restart_files_are_removed() {
        let dir = std::env::temp_dir().join(format!("hushmic-playfiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in [
            "files-play-12-0.wav",
            "files-play-12-3.wav",
            "miccheck-play.wav",
            "keep.wav",
        ] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        remove_files(&dir);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["keep.wav", "miccheck-play.wav"]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
