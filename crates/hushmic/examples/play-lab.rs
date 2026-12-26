// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! A rig for what the window plays on a real Windows: Live's replay,
//! the Files page and their playheads. It listens to the output itself
//! (loopback) and compares what arrives there with what was rendered, frame
//! by frame. Each case prints one line per result, with its numbers. Nothing
//! else may play meanwhile, with the volume at 100 %.
//!
//! ```text
//! play-lab CASE...
//!
//! take             a take to its end
//! laps             two and a half laps, then let go
//! switch           raw and cleaned, and another strength, while it plays
//! seek             jumps, and how far playhead and sound are apart
//! pause            let go, and on from where the playhead stood
//! file             a stereo file: a hold, a strength, a jump, its end
//! slow             a source that stands still for a while, as on a slow
//!                  disk: the gaps begin and end without a click
//! output           the default output changes while it plays, and is
//!                  switched off (needs two, VB-CABLE's not counted)
//! cable            the default output is VB-CABLE's end that HushMic plays
//!                  into, by choice and because the real one is gone
//! none             no output at all, from the start and while it plays
//! load SECONDS     with every processor busy beside it
//! all              the ones above, 30 s of load
//!
//! With a microphone:
//! level SECONDS    what the first run's level says of the default one, and
//!                  of the next one when that changes
//!
//! With the test microphone (hushmic-usbmic's example wav-mic), while that
//! plays VOICE, a WAV file with speech (48 kHz, mono, 16 bits):
//! page VOICE       what Live listens to and replays, with the sound process
//! bare VOICE       the same without a way out: VB-CABLE is switched off
//! check VOICE      `hushmic miccheck`
//! ```

#[cfg(not(windows))]
fn main() {
    eprintln!("play-lab: only on Windows");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    std::process::exit(windows_only::main());
}

#[cfg(windows)]
mod windows_only {
    use hushmic::appstate::{FileJob, JobState};
    use hushmic::control::{encode_err, encode_ok, spawn_listener};
    use hushmic::files::cache::Cache;
    use hushmic::files::decode::Decoder;
    use hushmic::files::player::{FilePlayer, FileSource};
    use hushmic::files::resample::Converter;
    use hushmic::miccheck::mixer::Mixer;
    use hushmic::miccheck::player::{Player, PlayerState};
    use hushmic::miccheck::probe::{LevelProbe, ProbeState};
    use hushmic::miccheck::take::FrozenTake;
    use hushmic::miccheck::types::{Listen, PlaybackKind};
    use hushmic::miccheck::win::feeder::{Feeder, Next, Source};
    use hushmic::miccheck::win::speakers::speakers;
    use hushmic::miccheck::{self, Command as Do, MicCheck, Phase, Setup, View};
    use hushmic::{lock, mictest};
    use hushmic_live::defaults::{Defaults, ROLES};
    use hushmic_live::ends::{kind, End, Kind, State};
    use hushmic_live::proto::{self, Device, Event, Mode, Order, Output, Settings};
    use hushmic_live::win::com::{At, Com};
    use hushmic_live::win::wasapi::now;
    use hushmic_live::win::worker::{Sign, Worker};
    use hushmic_live::win::{devices, policy, process, Error};
    use hushmic_shm::meter::MeterReader;
    use std::io::{BufRead, BufReader, Write};
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::{Arc, Mutex};
    use std::thread::{sleep, JoinHandle};
    use std::time::{Duration, Instant};
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::CLSCTX_ALL;

    const RATE: usize = 48_000;
    /// What the feeder renders at a time.
    const BLOCK: usize = 480;
    /// Two samples are the same: 24 bits hold them.
    const SAME: f32 = 1.0 / 8_388_608.0;

    static FAILED: AtomicUsize = AtomicUsize::new(0);

    fn say(well: bool, case: &str, text: String) {
        if !well {
            FAILED.fetch_add(1, Relaxed);
        }
        println!("{} {case}: {text}", if well { "ok  " } else { "FAIL" });
    }

    /// From the clock of [`now`].
    fn ms(from: i64, to: i64) -> f64 {
        (to - from) as f64 / 1e4
    }

    fn frames_ms(frames: usize) -> f64 {
        frames as f64 * 1e3 / RATE as f64
    }

    fn secs(s: f64) {
        sleep(Duration::from_secs_f64(s));
    }

    // --- the output, heard back --------------------------------------------------------

    type Frame = [f32; 2];

    /// What an output plays, from its loopback, 48 kHz stereo.
    struct Ear {
        worker: Worker,
        packets: Arc<Mutex<Vec<Packet>>>,
    }

    struct Packet {
        /// When Windows mixed its first frame.
        at: i64,
        sound: Vec<Frame>,
    }

    impl Ear {
        fn on(id: &str) -> Ear {
            let packets: Arc<Mutex<Vec<Packet>>> = Arc::default();
            let (theirs, id, (ready, wait)) = (Arc::clone(&packets), id.to_string(), channel());
            let mut ready = Some(ready);
            let worker = Worker::start("loopback", move |sign| loop {
                let ended = listen(sign, &id, &theirs, &mut ready);
                // An output that goes off ends its streams. It may come back.
                if ready.is_some() || sign.rest(Duration::from_millis(5)) {
                    return ended.unwrap_or_else(|e| println!("(the loopback: {e})"));
                }
            });
            wait.recv().expect("a loopback");
            Ear {
                worker: worker.expect("a thread"),
                packets,
            }
        }

        fn heard(&self) -> Heard {
            let mut h = Heard::default();
            for p in self.packets.lock().unwrap().iter() {
                h.times.push((h.sound.len(), p.at));
                h.sound.extend_from_slice(&p.sound);
            }
            h
        }
    }

    impl Drop for Ear {
        fn drop(&mut self) {
            self.worker.stop();
            self.worker.over_within(Duration::from_secs(5));
        }
    }

    fn listen(
        sign: &Sign,
        id: &str,
        heard: &Mutex<Vec<Packet>>,
        ready: &mut Option<Sender<()>>,
    ) -> Result<(), Error> {
        let _com = Com::enter()?;
        let format = WAVEFORMATEX {
            wFormatTag: 3, // WAVE_FORMAT_IEEE_FLOAT
            nChannels: 2,
            nSamplesPerSec: RATE as u32,
            nAvgBytesPerSec: 8 * RATE as u32,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        let device = devices::output(id)?;
        // SAFETY: plain calls on live objects, a format that is valid, and
        // room for a second.
        let (client, packets) = unsafe {
            let client: IAudioClient = device
                .Activate(CLSCTX_ALL, None)
                .at("IMMDevice::Activate")?;
            client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    flags,
                    10_000_000,
                    0,
                    &format,
                    None,
                )
                .at("IAudioClient::Initialize(loopback)")?;
            let packets: IAudioCaptureClient =
                client.GetService().at("IAudioClient::GetService")?;
            client.Start().at("IAudioClient::Start")?;
            (client, packets)
        };
        // (what comes now does not go on from what was before)
        heard.lock().unwrap().push(Packet {
            at: now(),
            sound: vec![[0.0; 2]; 480],
        });
        if let Some(ready) = ready.take() {
            let _ = ready.send(());
        }
        while !sign.rest(Duration::from_millis(5)) {
            loop {
                let (mut data, mut frames, mut says, mut at) = (std::ptr::null_mut(), 0, 0, 0);
                // SAFETY: a place for each answer; so many frames of two
                // samples each until they are given back.
                unsafe {
                    if packets.GetNextPacketSize().at("GetNextPacketSize")? == 0 {
                        break;
                    }
                    packets
                        .GetBuffer(&mut data, &mut frames, &mut says, None, Some(&mut at))
                        .at("IAudioCaptureClient::GetBuffer")?;
                    let silent = says & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                    let sound = if silent {
                        vec![[0.0; 2]; frames as usize]
                    } else {
                        std::slice::from_raw_parts(data.cast::<Frame>(), frames as usize).to_vec()
                    };
                    heard.lock().unwrap().push(Packet {
                        at: at as i64,
                        sound,
                    });
                    packets.ReleaseBuffer(frames).at("ReleaseBuffer")?;
                }
            }
        }
        // SAFETY: a plain call.
        let _ = unsafe { client.Stop() };
        Ok(())
    }

    #[derive(Default)]
    struct Heard {
        sound: Vec<Frame>,
        /// When a frame was mixed: the first one of each packet.
        times: Vec<(usize, i64)>,
    }

    impl Heard {
        /// The first and the last frame that is not silent.
        fn ends(&self) -> Option<(usize, usize)> {
            let loud = |f: &Frame| *f != [0.0; 2];
            let first = self.sound.iter().position(loud)?;
            Some((first, self.sound.iter().rposition(loud)?))
        }

        fn time(&self, frame: usize) -> i64 {
            let i = self.times.partition_point(|&(f, _)| f <= frame) - 1;
            let (first, at) = self.times[i];
            at + ((frame - first) as f64 * 1e7 / RATE as f64) as i64
        }

        /// The frame mixed at that time, while something was.
        fn at(&self, time: i64) -> Option<usize> {
            let i = self
                .times
                .partition_point(|&(_, t)| t <= time)
                .checked_sub(1)?;
            let (first, at) = self.times[i];
            let frame = first + ((time - at) as f64 * RATE as f64 / 1e7) as usize;
            let next = self.times.get(i + 1).map_or(self.sound.len(), |n| n.0);
            (frame < next + BLOCK).then_some(frame)
        }

        /// Silences between the first sound and the last.
        fn gaps(&self) -> Vec<usize> {
            let Some((first, last)) = self.ends() else {
                return Vec::new();
            };
            let (mut all, mut run) = (Vec::new(), 0);
            for f in &self.sound[first..=last] {
                if *f == [0.0; 2] {
                    run += 1;
                } else if run > 0 {
                    all.push(run);
                    run = 0;
                }
            }
            all
        }
    }

    // --- what should be heard -----------------------------------------------------------

    /// A source rendered as the feeder does it.
    struct Score {
        sound: Vec<Frame>,
        /// Its blocks: the first frame of each, and where in the source that
        /// one is from.
        blocks: Vec<(usize, u64)>,
    }

    type Change<S> = Box<dyn Fn(&mut S)>;

    impl Score {
        /// `when`: the block before which each of the changes comes.
        fn of<S: Source>(mut s: S, changes: &[Change<S>], when: &[usize], frames: usize) -> Score {
            let mut score = Score {
                sound: Vec::new(),
                blocks: Vec::new(),
            };
            while score.sound.len() < frames {
                for (c, _) in changes
                    .iter()
                    .zip(when)
                    .filter(|(_, &w)| w == score.blocks.len())
                {
                    c(&mut s);
                }
                let samples = match s.next(BLOCK).expect("it renders") {
                    Next::Sound(x) => x,
                    Next::Wait => vec![0.0; BLOCK * s.channels()],
                    Next::End => break,
                };
                let n = samples.len() / s.channels();
                let first = score.sound.len();
                score.blocks.push((first, s.position() - n as u64));
                let both = |f: &[f32]| [f[0], f[f.len() - 1]];
                score
                    .sound
                    .extend(samples.chunks_exact(s.channels()).map(both));
            }
            score
        }

        fn block(&self, frame: usize) -> usize {
            self.blocks.partition_point(|&(f, _)| f <= frame) - 1
        }

        /// Where in the source a frame is from.
        fn from(&self, frame: usize) -> u64 {
            let (first, from) = self.blocks[self.block(frame)];
            from + (frame - first) as u64
        }
    }

    fn apart(a: &Frame, b: &Frame) -> f32 {
        (a[0] - b[0]).abs().max((a[1] - b[1]).abs())
    }

    /// What was heard, laid over what should have been.
    struct Match {
        score: Score,
        /// The frame that was heard first.
        first: usize,
        /// The blocks with which the changes began.
        when: Vec<usize>,
        /// The largest difference, and the first frame of the score that is
        /// too far off.
        worst: f32,
        wrong: Option<usize>,
    }

    impl Match {
        /// Finds by itself with which block each of the changes began.
        fn of<S: Source>(
            heard: &Heard,
            source: impl Fn() -> S,
            changes: &[Change<S>],
        ) -> Option<Match> {
            let (first, last) = heard.ends()?;
            let sound = &heard.sound[first..=last];
            let mut when = Vec::new();
            loop {
                let score = Score::of(source(), changes, &when, sound.len());
                let mut worst = 0f32;
                let mut wrong = None;
                for (i, f) in sound.iter().enumerate() {
                    let off = score.sound.get(i).map_or(1.0, |s| apart(f, s));
                    if off > SAME {
                        wrong = Some(i);
                        break;
                    }
                    worst = worst.max(off);
                }
                match wrong {
                    Some(i) if when.len() < changes.len() && i < score.sound.len() => {
                        when.push(score.block(i));
                    }
                    _ => {
                        return Some(Match {
                            score,
                            first,
                            when,
                            worst,
                            wrong,
                        })
                    }
                }
            }
        }

        fn frames(&self) -> usize {
            self.wrong.unwrap_or(self.score.sound.len())
        }

        fn says(&self) -> String {
            let frames = self.score.sound.len();
            match self.wrong {
                None => format!(
                    "{frames} frames as rendered (largest difference {:.1e})",
                    self.worst
                ),
                Some(i) => format!("WRONG from frame {i} of {frames} on"),
            }
        }

        /// When change `i` was heard.
        fn change(&self, heard: &Heard, i: usize) -> Option<i64> {
            let block = *self.when.get(i)?;
            Some(heard.time(self.first + self.score.blocks[block].0))
        }
    }

    // --- playheads -------------------------------------------------------------------------

    /// Reads a playhead every few milliseconds, as a page does.
    struct Looks {
        stop: Arc<AtomicBool>,
        all: JoinHandle<Vec<(i64, u64)>>,
    }

    impl Looks {
        fn at(playhead: impl Fn() -> u64 + Send + 'static) -> Looks {
            let stop: Arc<AtomicBool> = Arc::default();
            let theirs = Arc::clone(&stop);
            let all = std::thread::spawn(move || {
                let mut all = Vec::new();
                while !theirs.load(Acquire) {
                    all.push((now(), playhead()));
                    sleep(Duration::from_millis(3));
                }
                all
            });
            Looks { stop, all }
        }

        fn end(self) -> Vec<(i64, u64)> {
            self.stop.store(true, Release);
            self.all.join().expect("its looks")
        }
    }

    /// How far a playhead is behind what Windows mixed at the same time, in
    /// milliseconds: smallest, middle, largest. The mix is the output's own
    /// few milliseconds before it is heard. `leave` says which times do not
    /// count.
    fn behind(
        looks: &[(i64, u64)],
        heard: &Heard,
        m: &Match,
        leave: impl Fn(i64) -> bool,
    ) -> Option<[f64; 3]> {
        let mut all: Vec<f64> = looks
            .iter()
            .filter(|(t, _)| !leave(*t))
            .filter_map(|&(t, at)| {
                let i = heard.at(t)?.checked_sub(m.first)?;
                (i < m.frames()).then(|| m.score.from(i) as f64 - at as f64)
            })
            .map(|f| f * 1e3 / RATE as f64)
            .collect();
        all.sort_by(f64::total_cmp);
        let last = all.len().checked_sub(1)?;
        Some([all[0], all[last / 2], all[last]])
    }

    fn close(b: &Option<[f64; 3]>) -> bool {
        b.is_some_and(|[low, _, high]| low > -20.0 && high < 40.0)
    }

    fn spread(b: Option<[f64; 3]>) -> String {
        match b {
            Some([a, b, c]) => {
                format!("the playhead is {a:.1} / {b:.1} / {c:.1} ms behind the mix")
            }
            None => "nothing to compare the playhead with".into(),
        }
    }

    // --- sounds ---------------------------------------------------------------------------------

    /// Noise: a few samples of it say where they are from.
    fn noise(seed: u32, frames: usize) -> Vec<f32> {
        let mut x = seed;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x as i32 >> 8) as f32 / 8_388_608.0 * 0.25
        };
        (0..frames).map(|_| next()).collect()
    }

    fn take(seconds: f64) -> Arc<FrozenTake> {
        let n = (seconds * RATE as f64) as usize;
        Arc::new(FrozenTake::from_audio(
            noise(0x1234_5677, n),
            noise(0x89ab_cdef, n),
        ))
    }

    /// It comes after everything the player still has.
    fn finish(p: &mut Player, within: f64) -> (PlayerState, i64) {
        let end = Instant::now() + Duration::from_secs_f64(within);
        while p.poll() == PlayerState::Playing && Instant::now() < end {
            sleep(Duration::from_millis(1));
        }
        let state = (p.poll(), now());
        secs(0.1);
        state
    }

    fn start(take: &Arc<FrozenTake>, at: f32, once: bool) -> Player {
        let side = Listen::HushMic;
        Player::start(Arc::clone(take), side, at, PlaybackKind::Seamless, once).expect("a player")
    }

    // --- the cases ------------------------------------------------------------------------------

    fn to_its_end(out: &str) {
        let t = take(10.0);
        let ear = Ear::on(out);
        let begun = now();
        let mut p = start(&t, 0.0, true);
        let clock = p.clock().expect("a clock");
        let looks = Looks::at(move || clock.heard(Instant::now()));
        let (state, ended) = finish(&mut p, 20.0);
        let (heard, looks) = (ear.heard(), looks.end());
        let mixer = || Mixer::new(Arc::clone(&t), Listen::HushMic, 0).once(true);
        let Some(m) = Match::of(&heard, mixer, &[]) else {
            return say(false, "take", format!("nothing was heard ({state:?})"));
        };
        let (_, last) = heard.ends().expect("some sound");
        let b = behind(&looks, &heard, &m, |_| false);
        say(
            m.wrong.is_none() && m.score.sound.len() == t.frames() && state == PlayerState::Ended,
            "take",
            format!(
                "{}, first after {:.0} ms, {state:?} {:.0} ms after the last",
                m.says(),
                ms(begun, heard.time(m.first)),
                ms(heard.time(last), ended),
            ),
        );
        say(close(&b), "take", spread(b));
        let at_end = p.clock().expect("a clock").heard(Instant::now());
        say(
            at_end == t.frames() as u64,
            "take",
            format!("the playhead stands at frame {at_end} of {}", t.frames()),
        );
    }

    fn laps(out: &str) {
        let t = take(2.0);
        let ear = Ear::on(out);
        let p = start(&t, 0.25, false);
        let clock = p.clock().expect("a clock");
        let looks = Looks::at(move || clock.heard(Instant::now()));
        secs(5.0);
        let looks = looks.end();
        let dropped = now();
        drop(p);
        secs(0.3);
        let heard = ear.heard();
        let mixer = || Mixer::new(Arc::clone(&t), Listen::HushMic, t.frames() / 4);
        let Some(m) = Match::of(&heard, mixer, &[]) else {
            return say(false, "laps", "nothing was heard".into());
        };
        // The fade out is the player's own: all before it is as rendered.
        let (first, last) = heard.ends().expect("some sound");
        let faded = m.wrong.map_or(0, |i| last + 1 - first - i);
        say(
            faded <= 240 && m.frames() > 4 * RATE,
            "laps",
            format!(
                "{} frames as rendered, {:.1} laps; let go: a fade of {:.1} ms, silent after {:.0} ms",
                m.frames(),
                m.score.from(m.frames() - 1) as f64 / t.frames() as f64,
                frames_ms(faded),
                ms(dropped, heard.time(last)),
            ),
        );
        let b = behind(&looks, &heard, &m, |_| false);
        say(close(&b), "laps", spread(b));
    }

    fn switch(out: &str) {
        let t = take(10.0);
        let other = Arc::new(FrozenTake::from_audio(
            t.raw.clone(),
            noise(0x0bad_cafe, t.frames()),
        ));
        let ear = Ear::on(out);
        let mut p = start(&t, 0.0, true);
        let mut changes: Vec<Change<Mixer>> = Vec::new();
        let mut called = Vec::new();
        // (another strength changes the cleaned side alone)
        use Listen::{HushMic, Original};
        for (i, side) in [Original, HushMic, Original, HushMic]
            .into_iter()
            .enumerate()
        {
            // At all points of a block and of the output's buffer.
            sleep(Duration::from_micros(613_700 + 1_730 * i as u64));
            called.push(now());
            p.set_side(side);
            changes.push(Box::new(move |m| m.set_side(side)));
            if side == HushMic {
                let to = Arc::clone([&other, &t][i / 2]);
                sleep(Duration::from_micros(613_700 + 1_730 * i as u64));
                called.push(now());
                p.set_take(Arc::clone(&to));
                changes.push(Box::new(move |m| m.set_take(Arc::clone(&to))));
            }
        }
        let (state, _) = finish(&mut p, 20.0);
        let heard = ear.heard();
        let mixer = || Mixer::new(Arc::clone(&t), Listen::HushMic, 0).once(true);
        let Some(m) = Match::of(&heard, mixer, &changes) else {
            return say(false, "switch", format!("nothing was heard ({state:?})"));
        };
        report_changes("switch", &heard, &m, &called);
    }

    fn report_changes(case: &str, heard: &Heard, m: &Match, called: &[i64]) -> Vec<i64> {
        let when: Vec<i64> = (0..called.len())
            .filter_map(|i| m.change(heard, i))
            .collect();
        let after = |(c, w): (&i64, &i64)| ms(*c, *w);
        let after: Vec<f64> = called.iter().zip(&when).map(after).collect();
        let longest = after.iter().copied().fold(0.0, f64::max);
        let least = after.iter().copied().fold(f64::MAX, f64::min);
        say(
            m.wrong.is_none() && when.len() == called.len() && longest < 100.0,
            case,
            format!(
                "{}, {} of {} changes, mixed {least:.0} to {longest:.0} ms after the call",
                m.says(),
                when.len(),
                called.len(),
            ),
        );
        when
    }

    fn seek(out: &str) {
        let t = take(10.0);
        let ear = Ear::on(out);
        let mut p = start(&t, 0.0, false);
        let clock = p.clock().expect("a clock");
        let looks = Looks::at(move || clock.heard(Instant::now()));
        let mut changes: Vec<Change<Mixer>> = Vec::new();
        let mut called = Vec::new();
        secs(0.7);
        for (i, to) in [0.5f32, 0.1, 0.9, 0.3, 0.31, 0.0].into_iter().enumerate() {
            called.push(now());
            p.seek(to);
            let to = (to * t.frames() as f32) as u64;
            changes.push(Box::new(move |m| {
                Source::seek(m, to);
            }));
            sleep(Duration::from_micros(700_000 + 2_310 * i as u64));
        }
        let looks = looks.end();
        drop(p);
        secs(0.3);
        let mut heard = ear.heard();
        // Without the last 100 ms, where the player fades out.
        let (_, last) = heard.ends().expect("some sound");
        heard.sound.truncate(last - 4_800);
        let mixer = || Mixer::new(Arc::clone(&t), Listen::HushMic, 0);
        let Some(m) = Match::of(&heard, mixer, &changes) else {
            return say(false, "seek", "nothing was heard".into());
        };
        let when = report_changes("seek", &heard, &m, &called);
        // From the call until the jump is heard it shows the target.
        let landed = |w: &i64| w + 10_000 * 5;
        let on_its_way = |t: i64| {
            let ways = called.iter().zip(&when);
            ways.into_iter()
                .any(|(c, w)| (*c..landed(w) + 10_000 * 40).contains(&t))
        };
        let b = behind(&looks, &heard, &m, on_its_way);
        say(close(&b), "seek", spread(b));
        // How long after the jump was mixed it leaves the target.
        let mut left = Vec::new();
        let mut shown = Vec::new();
        for (c, w) in called.iter().zip(&when) {
            let target = m
                .score
                .from((heard.at(landed(w)).unwrap_or(m.first) - m.first + 48).min(m.frames() - 1));
            let mut after = looks.iter().filter(|(t, _)| t > c);
            let first = after.next().map_or(0, |l| l.1);
            shown.push(target.abs_diff(first) < 480);
            if let Some((t, _)) = after.find(|(_, at)| *at != first) {
                left.push(ms(landed(w), *t));
            }
        }
        left.sort_by(f64::total_cmp);
        say(
            shown.iter().all(|s| *s) && left.first() > Some(&-20.0) && left.last() < Some(&40.0),
            "seek",
            format!(
                "it shows the target at once and moves on {:.0} to {:.0} ms after the jump is mixed",
                left.first().unwrap_or(&f64::NAN),
                left.last().unwrap_or(&f64::NAN)
            ),
        );
    }

    fn pause(out: &str) {
        let t = take(20.0);
        let mut at = 0.05;
        let (mut off, mut tail, mut kept) = (Vec::new(), Vec::new(), true);
        for i in 0..8u64 {
            let ear = Ear::on(out);
            let p = start(&t, at, false);
            sleep(Duration::from_micros(500_000 + 3_170 * i));
            let from = (at * t.frames() as f32) as usize;
            let (when, stood) = (now(), p.position());
            drop(p);
            secs(0.25);
            let heard = ear.heard();
            let mixer = || Mixer::new(Arc::clone(&t), Listen::HushMic, from);
            let Some(m) = Match::of(&heard, mixer, &[]) else {
                return say(false, "pause", "nothing was heard".into());
            };
            // It went on from where the playhead stood the last time, and
            // only the fade out at the end is not as rendered.
            let (first, last) = heard.ends().expect("some sound");
            kept &= last + 1 - first - m.frames() <= 240;
            let mixed = heard.at(when).map_or(0, |f| from + f - first);
            off.push(frames_ms(mixed) - f64::from(stood) * t.frames() as f64 / RATE as f64 * 1e3);
            tail.push(ms(when, heard.time(last)));
            at = stood;
        }
        off.sort_by(f64::total_cmp);
        tail.sort_by(f64::total_cmp);
        say(
            kept && off[0] > -20.0 && off[7] < 20.0 && tail[7] < 100.0,
            "pause",
            format!(
                "8 times: the playhead stands {:.1} to {:.1} ms behind the mix, silent {:.0} to {:.0} ms after it, goes on from the same frame",
                off[0], off[7], tail[0], tail[7]
            ),
        );
    }

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/files")
            .join(name)
    }

    fn file(out: &str) {
        let path = fixture("master_44k_stereo.wav");
        let dir = hushmic::dirs::run().join("cache");
        std::fs::create_dir_all(&dir).expect("a folder");
        let mut d = Decoder::open(&path, None).expect("the file");
        let mut c = Converter::new(d.info().rate, RATE as u32, d.info().channels).expect("a rate");
        let mut frames = 0;
        while let Some(b) = d.next_block().expect("a block") {
            frames += c.push(&b)[0].len();
        }
        frames += c.finish()[0].len();
        // "Cleaned": noise, so that what is mixed into it shows.
        let clean = [noise(0x7777_7777, frames), noise(0x3333_3333, frames)];
        Cache::create(&dir, 2)
            .and_then(|c| c.write(0, &clean))
            .expect("the cache");
        let job = FileJob {
            id: 1,
            path: path.display().to_string(),
            state: JobState::Done,
            cache: dir.display().to_string(),
            stored: 2,
            channels: 2,
            frames: Some(frames as u64),
            exact: true,
            lit: vec![(0, frames as u64)],
            ..FileJob::default()
        };
        let open = || FileSource::open(&job, None, 0, 0.0).expect("a source");
        let ear = Ear::on(out);
        let p = Arc::new(FilePlayer::start(open()));
        let theirs = Arc::clone(&p);
        let looks = Looks::at(move || theirs.position());
        let to = (frames / 10) as u64;
        let mut called = Vec::new();
        let step = Duration::from_micros(121_300);
        let mut then = |f: &dyn Fn(&FilePlayer)| {
            sleep(step);
            called.push(now());
            f(&p);
        };
        then(&|p| p.hold(true));
        then(&|p| p.hold(false));
        then(&|p| p.set_strength(0.4));
        then(&|p| p.seek(to));
        then(&|p| p.hold(true));
        let changes: Vec<Change<FileSource>> = vec![
            Box::new(|s| s.hold(true)),
            Box::new(|s| s.hold(false)),
            Box::new(|s| s.set_strength(0.4)),
            Box::new(move |s| {
                Source::seek(s, to);
            }),
            Box::new(|s| s.hold(true)),
        ];
        let end = Instant::now() + Duration::from_secs(20);
        while p.poll() == PlayerState::Playing && Instant::now() < end {
            sleep(Duration::from_millis(1));
        }
        let (state, looks) = (p.poll(), looks.end());
        secs(0.1);
        let heard = ear.heard();
        match Match::of(&heard, open, &changes) {
            None => say(false, "file", format!("nothing was heard ({state:?})")),
            Some(m) => {
                let when = report_changes("file", &heard, &m, &called);
                let jump =
                    called[3]..when.get(3).copied().unwrap_or(i64::MAX - 1_000_000) + 500_000;
                let b = behind(&looks, &heard, &m, |t| jump.contains(&t));
                say(close(&b), "file", spread(b));
                let at = p.position();
                say(
                    state == PlayerState::Ended && at == frames as u64,
                    "file",
                    format!("{state:?}, the playhead at frame {at} of {frames}"),
                );
            }
        }
        drop(p);
        secs(0.1);
    }

    // --- outputs that come and go ---------------------------------------------------------------

    /// A tone from a disk that stands still now and then.
    struct Tone {
        at: u64,
        /// At which second, and for how long.
        stands: Vec<(u64, Duration)>,
    }

    impl Tone {
        const LOUD: f32 = 0.5;
        const HZ: f32 = 440.0;
        /// The largest step between two of its frames.
        const STEP: f32 = Tone::LOUD * std::f32::consts::TAU * Tone::HZ / RATE as f32;
    }

    impl Source for Tone {
        const NAME: &'static str = "a tone";

        fn channels(&self) -> usize {
            1
        }

        fn position(&self) -> u64 {
            self.at
        }

        fn seek(&mut self, to: u64) -> u64 {
            to
        }

        fn seeking(&self) -> bool {
            false
        }

        fn next(&mut self, max: usize) -> Result<Next, String> {
            if let Some((_, long)) = self.stands.iter().find(|(s, _)| s * RATE as u64 == self.at) {
                sleep(*long);
            }
            // At its loudest on each full second: a cut there is a click.
            let turns = |i: u64| i as f64 * f64::from(Tone::HZ) / RATE as f64;
            let sound = (self.at..self.at + max as u64)
                .map(|i| Tone::LOUD * (turns(i) * std::f64::consts::TAU).cos() as f32)
                .collect();
            self.at += max as u64;
            Ok(Next::Sound(sound))
        }
    }

    fn slow(out: &str) {
        let stands = [150, 200, 300].map(Duration::from_millis);
        let tone = Tone {
            at: 0,
            stands: (1..).zip(stands).collect(),
        };
        let ear = Ear::on(out);
        let f = Feeder::start(tone, speakers);
        secs(5.0);
        drop(f);
        secs(0.3);
        let heard = ear.heard();
        let Some((first, last)) = heard.ends() else {
            return say(false, "slow", "nothing was heard".into());
        };
        // (a frame of the tone may be zero as well)
        let long = heard.gaps().into_iter().filter(|g| *g > 48);
        let gaps: Vec<_> = long.map(|g| format!("{:.0}", frames_ms(g))).collect();
        let steps = heard.sound[first..=last].windows(2);
        let largest = steps.map(|w| apart(&w[0], &w[1])).fold(0.0, f32::max);
        say(
            // (a fade of 5 ms adds a little to the tone's own)
            gaps.len() == stands.len() && largest < 1.1 * (Tone::STEP + Tone::LOUD / 240.0),
            "slow",
            format!(
                "silent for {} ms while it stands still; the largest step anywhere is {largest:.3}, the tone's own {:.3}",
                gaps.join(", "),
                Tone::STEP,
            ),
        );
    }

    /// The outputs that are there, and Windows' choice. Puts both back.
    struct Outputs {
        all: Vec<String>,
        chosen: Defaults,
    }

    impl Outputs {
        fn now() -> Outputs {
            Outputs {
                all: there(),
                chosen: policy::defaults().expect("the default devices"),
            }
        }

        fn default(&self) -> String {
            self.chosen.play[0].clone().expect("a default output")
        }

        fn choose(&self, id: &str) {
            let want = Defaults {
                play: [0; ROLES].map(|_| Some(id.to_string())),
                record: self.chosen.record.clone(),
            };
            policy::give_back(&want, |_| true).expect("another default output");
        }
    }

    impl Drop for Outputs {
        fn drop(&mut self) {
            let end = Instant::now() + Duration::from_secs(10);
            loop {
                let off: Vec<_> = {
                    let there = there();
                    self.all.iter().filter(|id| !there.contains(id)).collect()
                };
                for id in &off {
                    let _ = policy::switch(id, true);
                }
                let _ = policy::give_back(&self.chosen, |_| true);
                if off.is_empty() && policy::defaults().as_ref() == Ok(&self.chosen) {
                    return;
                }
                if Instant::now() > end {
                    println!("NOT PUT BACK: {off:?} are off, {:?}", policy::defaults());
                    return;
                }
                secs(0.2);
            }
        }
    }

    fn there() -> Vec<String> {
        let on = |e: &End| !e.records && e.state == State::Active;
        let all = devices::facts().ends.into_iter().filter(on);
        all.map(|e| e.id).collect()
    }

    /// VB-CABLE's end that HushMic plays into.
    fn cable() -> Option<String> {
        let own = |e: &End| !e.records && kind(e) == Kind::Own(Output::VbCable);
        devices::facts().ends.into_iter().find(own).map(|e| e.id)
    }

    /// Another output with ears behind it.
    fn another(out: &str) -> Option<String> {
        let real = |e: &End| {
            let own = matches!(kind(e), Kind::Own(_) | Kind::Virtual);
            !e.records && !own && e.state == State::Active && e.id != out
        };
        devices::facts().ends.into_iter().find(real).map(|e| e.id)
    }

    /// Where in `score` a piece of sound is from.
    fn place(score: &[Frame], sound: &[Frame]) -> Option<usize> {
        let near = |a: &Frame, b: &Frame| apart(a, b) < 1e-4;
        score
            .windows(sound.len())
            .position(|w| w.iter().zip(sound).all(|(a, b)| near(a, b)))
    }

    /// Something that happens while a take plays, and which of two outputs
    /// it is heard on from then on.
    struct Move<'a> {
        what: &'a str,
        to: usize,
        go: Box<dyn Fn() + 'a>,
    }

    /// What one output played of a take in one piece.
    struct Piece {
        on: usize,
        /// Frames of the take.
        from: usize,
        to: usize,
        /// When its first frame was mixed, and its last.
        begun: i64,
        over: i64,
    }

    /// Plays a take, begun on the first of `outs`. What is played into
    /// VB-CABLE meanwhile is what a call would hear.
    fn travel(case: &str, outs: [&str; 2], moves: &[Move]) {
        let t = take(12.0);
        let mixer = Mixer::new(Arc::clone(&t), Listen::HushMic, 0).once(true);
        let score = Score::of(mixer, &[], &[], t.frames());
        let ears = outs.map(Ear::on);
        let call = cable().map(|id| Ear::on(&id));
        let mut p = start(&t, 0.0, true);
        let clock = p.clock().expect("a clock");
        let looks = Looks::at(move || clock.heard(Instant::now()));
        let mut moved = Vec::new();
        for m in moves {
            secs(2.0);
            moved.push(now());
            (m.go)();
        }
        let (state, _) = finish(&mut p, 20.0);
        let looks = looks.end();
        let mut pieces = Vec::new();
        for (on, ear) in ears.iter().enumerate() {
            let h = ear.heard();
            let mut i = 0;
            while let Some(first) = h.sound[i..].iter().position(|f| *f != [0.0; 2]) {
                let first = i + first;
                let silent = h.sound[first..]
                    .windows(48)
                    .position(|w| *w == [[0.0; 2]; 48]);
                i = silent.map_or(h.sound.len(), |n| first + n);
                if i - first < 2_000 {
                    continue;
                }
                let at = |f: usize| place(&score.sound, &h.sound[f..f + 64]);
                if let (Some(from), Some(to)) = (at(first + 700), at(i - 700)) {
                    pieces.push(Piece {
                        on,
                        from: from - 700,
                        to: to + 700,
                        begun: h.time(first),
                        over: h.time(i - 1),
                    });
                }
            }
        }
        pieces.sort_by_key(|p| p.begun);
        let (mut on, mut nth) = (0, 0);
        for (m, at) in moves.iter().zip(&moved) {
            if m.to == on {
                let through = |p: &&Piece| p.begun < *at && p.over > at + 10_000 * 1_000;
                let same = pieces.iter().find(through).is_some_and(|p| p.on == on);
                say(same, case, format!("{}: it plays on where it was", m.what));
                continue;
            }
            (on, nth) = (m.to, nth + 1);
            let (Some(a), Some(b)) = (pieces.get(nth - 1), pieces.get(nth)) else {
                say(false, case, format!("{} pieces were heard", pieces.len()));
                break;
            };
            let missing = frames_ms(b.from.saturating_sub(a.to));
            let twice = frames_ms(a.to.saturating_sub(b.from));
            let silent = ms(a.over, b.begun);
            say(
                b.on == on && missing + twice < 60.0 && silent < 1_000.0,
                case,
                format!(
                    "{}: the other plays {:.0} ms later, {silent:.0} ms without sound, {missing:.1} ms of the take missing, {twice:.1} twice",
                    m.what,
                    ms(*at, b.begun),
                ),
            );
        }
        let back = looks.windows(2).filter(|w| w[1].1 < w[0].1).count();
        let leap = looks.windows(2).map(|w| {
            let time = ms(w[0].0, w[1].0);
            frames_ms((w[1].1.saturating_sub(w[0].1)) as usize) - time
        });
        say(
            back == 0 && pieces.len() == nth + 1 && state == PlayerState::Ended,
            case,
            format!(
                "{state:?}; the playhead never goes back, and leaps by {:.0} ms at most",
                leap.fold(0.0, f64::max)
            ),
        );
        nothing_in(case, &call);
    }

    fn nothing_in(case: &str, call: &Option<Ear>) {
        let Some(call) = call else { return };
        let h = call.heard();
        let loud = h.sound.iter().filter(|f| **f != [0.0; 2]).count();
        say(
            loud == 0,
            case,
            format!("{loud} frames of it were played into VB-CABLE"),
        );
    }

    fn output(out: &str, outputs: &Outputs) {
        let Some(second) = another(out) else {
            return say(false, "output", "there is only one output".into());
        };
        let moves = [
            Move {
                what: "the other one is chosen",
                to: 1,
                go: Box::new(|| outputs.choose(&second)),
            },
            Move {
                what: "the first one again",
                to: 0,
                go: Box::new(|| outputs.choose(out)),
            },
            Move {
                what: "it is switched off",
                to: 1,
                go: Box::new(|| policy::switch(out, false).expect("an output switched off")),
            },
        ];
        travel("output", [out, &second], &moves);
    }

    fn into_the_cable(out: &str, outputs: &Outputs) {
        let (Some(second), Some(cable)) = (another(out), cable()) else {
            return say(false, "cable", "it needs two outputs and VB-CABLE".into());
        };
        // Windows goes back to the one chosen before, and so on.
        for id in [&second, out, &cable] {
            outputs.choose(id);
        }
        let falls_to_it = || {
            policy::switch(out, false).expect("an output switched off");
            secs(1.0);
            let default = policy::defaults().map(|d| d.play[0].clone());
            say(
                default == Ok(Some(cable.clone())),
                "cable",
                "Windows' default output is VB-CABLE then".into(),
            );
        };
        let moves = [
            Move {
                what: "a real output is chosen",
                to: 0,
                go: Box::new(|| outputs.choose(out)),
            },
            Move {
                what: "it is switched off",
                to: 1,
                go: Box::new(falls_to_it),
            },
            Move {
                what: "it is back",
                to: 0,
                go: Box::new(|| policy::switch(out, true).expect("an output switched on")),
            },
            Move {
                what: "VB-CABLE is chosen",
                to: 0,
                go: Box::new(|| outputs.choose(&cable)),
            },
        ];
        travel("cable", [out, &second], &moves);
        none("cable", out, outputs, Some(&cable));
    }

    /// Without any output, or with the one to `keep` as the only one.
    fn none(case: &str, out: &str, outputs: &Outputs, keep: Option<&str>) {
        let t = take(10.0);
        let call = keep.map(Ear::on);
        let ear = Ear::on(out);
        let mut p = start(&t, 0.0, true);
        secs(1.0);
        let gone = now();
        for id in outputs.all.iter().filter(|id| keep != Some(id)) {
            policy::switch(id, false).expect("an output switched off");
        }
        let (state, ended) = finish(&mut p, 20.0);
        let at = p.clock().expect("a clock").heard(Instant::now());
        drop(ear);
        say(
            matches!(state, PlayerState::Failed { .. }) && ms(gone, ended) < 6_000.0,
            case,
            format!(
                "no output while it plays: {state:?} after {:.0} ms, the playhead at {:.2} s",
                ms(gone, ended),
                at as f64 / RATE as f64
            ),
        );
        let begun = now();
        let mut p = start(&t, 0.0, true);
        let (state, ended) = finish(&mut p, 20.0);
        say(
            matches!(state, PlayerState::Failed { .. }) && ms(begun, ended) < 6_000.0,
            case,
            format!(
                "none from the start: {state:?} after {:.0} ms",
                ms(begun, ended)
            ),
        );
        nothing_in(case, &call);
    }

    fn load(out: &str, seconds: f64) {
        let busy = 2 * std::thread::available_parallelism().map_or(4, |n| n.get());
        let stop: Arc<AtomicBool> = Arc::default();
        let spin = |_| {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let mut x = 1.0f64;
                while !stop.load(Relaxed) {
                    (0..1_000).for_each(|_| x = (x * 1.000_1).sin() + 1.0);
                }
                x
            })
        };
        let threads: Vec<_> = (0..busy).map(spin).collect();
        let t = take(9.0);
        let ear = Ear::on(out);
        let begun = now();
        let p = start(&t, 0.0, false);
        secs(seconds);
        drop(p);
        secs(0.3);
        stop.store(true, Relaxed);
        threads.into_iter().for_each(|t| {
            let _ = t.join();
        });
        let heard = ear.heard();
        let gaps = heard.gaps();
        let (first, last) = heard.ends().unwrap_or_default();
        say(
            // (it takes a while to begin beside that)
            gaps.is_empty() && (last - first) as f64 > (seconds - 3.0) * RATE as f64,
            "load",
            format!(
                "with {busy} busy threads it begins after {:.0} ms and plays for {:.0} s: {} gaps, {:.0} ms in all, the longest {:.0} ms",
                ms(begun, heard.time(first)),
                (last - first) as f64 / RATE as f64,
                gaps.len(),
                frames_ms(gaps.iter().sum()),
                frames_ms(gaps.iter().copied().max().unwrap_or(0)),
            ),
        );
    }

    fn level(seconds: f64) {
        // As the page does it, with Windows' word for the daemon's.
        let default = || policy::defaults().expect("the defaults").record[0].clone();
        let of = |mic: &Option<String>| LevelProbe::start(mic.clone(), Arc::new(|_| {}));
        let mut mic = default();
        let mut p = of(&mic);
        let (begun, mut last) = (Instant::now(), ProbeState::Unsupported);
        while begun.elapsed().as_secs_f64() < seconds {
            let is = default();
            if is != mic {
                mic = is;
                p = of(&mic);
                println!(
                    "     level: {:6.2} s another microphone: {mic:?}",
                    begun.elapsed().as_secs_f64()
                );
            }
            let state = p.state();
            // The level itself only when it moves.
            let same = match (state, last) {
                (ProbeState::Live(a), ProbeState::Live(b)) => (a - b).abs() < 0.05,
                (a, b) => a == b,
            };
            if !same {
                println!(
                    "     level: {:6.2} s {state:?}",
                    begun.elapsed().as_secs_f64()
                );
                last = state;
            }
            sleep(Duration::from_millis(5));
        }
    }

    // --- with the sound process ------------------------------------------------------------------

    const SOUND_PROCESS: &str = "live-engine";

    /// The sound process as the app runs it, and as much of the app as a
    /// page needs: it answers `ui listen` on the control socket.
    struct App {
        child: Child,
        listens: Arc<Mutex<Listens>>,
        events: Receiver<(i64, Event)>,
        meter: PathBuf,
        mic: Device,
    }

    struct Listens {
        input: ChildStdin,
        settings: Settings,
        /// When it was last told that nobody listens any more.
        over: i64,
    }

    impl Listens {
        /// Only what is new: the page says it every second.
        fn set(&mut self, listen: bool) {
            if self.settings.listen != listen {
                self.settings.listen = listen;
                self.over = now();
                self.send(&Order::Set(self.settings.clone()));
            }
        }

        fn send(&mut self, order: &Order) {
            let sent = self.input.write_all(proto::line(order).as_bytes());
            sent.expect("the sound process hears");
        }
    }

    impl App {
        fn start() -> App {
            let ours = |m: &Device| m.name.contains("HushMic Test Microphone");
            let mic = devices::look().microphones.into_iter().find(ours);
            let mic = mic.expect("the test microphone");
            let mut child = Command::new(std::env::current_exe().expect("a path"))
                .arg(SOUND_PROCESS)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                .spawn()
                .expect("the sound process");
            let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models");
            let meter = hushmic::dirs::run().join("meter-1");
            let mut listens = Listens {
                input: child.stdin.take().expect("a pipe"),
                settings: Settings {
                    mic: Some(mic.id.clone()),
                    raw: true,
                    mode: Mode::Suppress,
                    attn_db: 100.0,
                    model: models.join("dpdfnet8_48khz_hr.onnx"),
                    light: Some(models.join("dpdfnet2_48khz_hr.onnx")),
                    meter: Some(meter.clone()),
                    ..Settings::default()
                },
                over: 0,
            };
            listens.send(&Order::Set(listens.settings.clone()));
            let listens = Arc::new(Mutex::new(listens));
            let (tell, events) = channel();
            let out = BufReader::new(child.stdout.take().expect("a pipe"));
            std::thread::spawn(move || {
                let lines = out.lines().map_while(Result::ok);
                for e in lines.filter_map(|l| serde_json::from_str(&l).ok()) {
                    if let Event::Fault { fault: Some(f) } = &e {
                        println!("     (the sound process: {f:?})");
                    }
                    let _ = tell.send((now(), e));
                }
            });
            let socket = lock::bind_control_socket(&lock::default_control_socket_path());
            let (tell, asked) = channel();
            spawn_listener(socket.expect("a control socket"), tell);
            let theirs = Arc::clone(&listens);
            std::thread::spawn(move || {
                for request in asked {
                    let on = match request.line.trim() {
                        "ui listen on" => Some(true),
                        "ui listen off" => Some(false),
                        _ => None,
                    };
                    request.claim();
                    let _ = request.reply.send(match on {
                        Some(on) => {
                            theirs.lock().unwrap().set(on);
                            encode_ok("")
                        }
                        None => encode_err("only ui listen"),
                    });
                }
            });
            // The app shows a page with sound once the engine is there.
            let end = Instant::now() + Duration::from_secs(20);
            while MeterReader::open(&meter).is_err() {
                assert!(Instant::now() < end, "the sound process has no engine");
                sleep(Duration::from_millis(10));
            }
            App {
                child,
                listens,
                events,
                meter,
                mic,
            }
        }

        /// When it opened the microphone, or closed it.
        fn microphone(&self, open: bool, within: f64) -> Option<i64> {
            let end = Instant::now() + Duration::from_secs_f64(within);
            loop {
                let left = end.saturating_duration_since(Instant::now());
                match self.events.recv_timeout(left).ok()? {
                    (at, Event::Mic { open: o }) if o.is_some() == open => return Some(at),
                    _ => {}
                }
            }
        }
    }

    impl Drop for App {
        fn drop(&mut self) {
            self.listens.lock().unwrap().send(&Order::Quit);
            let end = Instant::now() + Duration::from_secs(5);
            while self.child.try_wait().is_ok_and(|s| s.is_none()) {
                if Instant::now() > end {
                    println!("(the sound process does not end)");
                    let _ = self.child.kill();
                }
                sleep(Duration::from_millis(20));
            }
        }
    }

    fn voice(path: &str) -> Vec<Frame> {
        let mut wav = hound::WavReader::open(path).expect("the voice, 48 kHz mono, 16 bits");
        let samples = wav.samples::<i16>().map_while(Result::ok);
        samples.map(|v| [f32::from(v) / 32_768.0; 2]).collect()
    }

    /// The longest stretch of `sound` that is in `voice` as it is: from
    /// where (to 25 ms), and how long.
    fn stretch(sound: &[Frame], voice: &[Frame]) -> (usize, usize) {
        let near = |a: &Frame, b: &Frame| apart(a, b) < 1.0 / 32_768.0;
        let (mut longest, mut i) = ((0, 0), 0);
        while i + 64 <= sound.len() {
            // (a pause in the speech is everywhere)
            let loud = sound[i..i + 64].iter().any(|f| f[0].abs() > 0.01);
            let mut same = 0;
            if let Some(at) = loud.then(|| place(voice, &sound[i..i + 64])).flatten() {
                // The microphone plays the file again and again.
                let there = voice[at..].iter().chain(voice.iter().cycle());
                let pairs = sound[i..].iter().zip(there);
                same = pairs.take_while(|(a, b)| near(a, b)).count();
            }
            if same > longest.1 {
                longest = (i, same);
            }
            i += same.max(1_200);
        }
        longest
    }

    fn page(out: &str, file: &str, app: &App) {
        let voice = voice(file);
        let ear = Ear::on(out);
        let begun = now();
        let info = miccheck::EngineInfo {
            engine: miccheck::Engine::Filtering,
            meter: Some(app.meter.clone()),
            mic_node: Some(app.mic.id.clone()),
            mic_name: app.mic.name.clone(),
            pipewire: true,
            model: "dpdfnet8_48khz_hr".into(),
            strength_db: 100.0,
        };
        let setup = Setup {
            info,
            columns: true,
            once: false,
        };
        let check = MicCheck::start(setup, Arc::new(|_| {}));
        // A page draws all the time.
        let draw = |within: f64, done: &dyn Fn(&View) -> bool| {
            let end = Instant::now() + Duration::from_secs_f64(within);
            loop {
                let view = check.view();
                if done(&view) || Instant::now() > end {
                    return (now(), view);
                }
                sleep(Duration::from_millis(10));
            }
        };
        let (first, v) = draw(20.0, &|v| !v.timeline.columns.is_empty());
        let opened = app.microphone(true, 0.0);
        say(
            v.source == miccheck::Source::Tap && v.phase == Phase::Listening,
            "page",
            format!(
                "{:?}, {:?}; the microphone is open {:.0} ms after the page, its first sound shows after {:.0} ms",
                v.phase,
                v.source,
                opened.map_or(f64::NAN, |t| ms(begun, t)),
                ms(begun, first)
            ),
        );
        draw(11.0, &|_| false);
        check.send(Do::Listen(Listen::Original));
        check.send(Do::Replay);
        let clicked = now();
        draw(3.0, &|_| false);
        check.send(Do::Listen(Listen::HushMic));
        let (_, playing) = draw(2.0, &|_| false);
        check.send(Do::Stop);
        let (_, v) = draw(1.0, &|v| v.phase == Phase::Listening);
        println!("     page: the result: {:?}", v.result);
        let gone = now();
        drop(check);
        let closed = app.microphone(false, 20.0);
        let over = app.listens.lock().unwrap().over;
        say(
            closed.is_some_and(|t| (9_500.0..11_000.0).contains(&ms(over, t))),
            "page",
            format!(
                "nobody listens {:.0} ms after the page, and the microphone closes {:.1} s later",
                ms(gone, over),
                closed.map_or(f64::NAN, |t| ms(over, t) / 1e3)
            ),
        );
        let heard = ear.heard();
        let (first, last) = heard.ends().unwrap_or_default();
        let sound = &heard.sound[first..=last.max(first)];
        let longest = stretch(sound, &voice);
        let late = ms(clicked, heard.time(first));
        say(
            // (without the fades at the start and at the switch)
            longest.1 as f64 / RATE as f64 > 2.9 - late / 1e3
                && late < 500.0
                && playing.phase == Phase::Replaying,
            "page",
            format!(
                "a replay of {:.2} s, heard {late:.0} ms after the click: {:.2} s of it from {:.0} ms on are the microphone's own samples",
                sound.len() as f64 / RATE as f64,
                longest.1 as f64 / RATE as f64,
                frames_ms(longest.0),
            ),
        );
    }

    fn check(out: &str, file: &str, app: &App) {
        let voice = voice(file);
        let ear = Ear::on(out);
        // What the daemon does for a test.
        app.listens.lock().unwrap().set(true);
        let begun = now();
        let meter = app.meter.display().to_string();
        let end = mictest::run(&meter, &AtomicBool::new(false));
        let took = ms(begun, now()) / 1e3;
        let heard = ear.heard();
        let longest = stretch(&heard.sound, &voice);
        let (first, last) = heard.ends().unwrap_or_default();
        say(
            end.is_ok() && longest.1 as f64 > 4.9 * RATE as f64,
            "check",
            format!(
                "{end:?} after {took:.1} s; {:.2} s of sound, of which {:.2} s from {:.0} ms on are the microphone's own samples",
                (last + 1 - first) as f64 / RATE as f64,
                longest.1 as f64 / RATE as f64,
                frames_ms(longest.0 - first)
            ),
        );
        // Then the cleaned one, as long.
        let clean = &heard.sound[longest.0 + longest.1..=last];
        let power = |x: &[Frame]| {
            let sum: f64 = x.iter().map(|f| f64::from(f[0]).powi(2)).sum();
            10.0 * (sum / x.len().max(1) as f64 + 1e-12).log10()
        };
        let raw = &heard.sound[longest.0..longest.0 + longest.1];
        say(
            clean.len() as f64 > 4.9 * RATE as f64,
            "check",
            format!(
                "the cleaned one: {:.2} s, {:.1} dBFS, the original {:.1} dBFS",
                clean.len() as f64 / RATE as f64,
                power(clean),
                power(raw)
            ),
        );
        // Cancelled while it records, and while it plays.
        for after in [2.0, 7.0] {
            let cancel = Arc::new(AtomicBool::new(false));
            let theirs = Arc::clone(&cancel);
            let button = std::thread::spawn(move || {
                secs(after);
                theirs.store(true, Release);
                now()
            });
            let end = mictest::run(&meter, &cancel);
            let took = ms(button.join().expect("a time"), now());
            say(
                end == Err(mictest::CANCELLED_MSG.into()) && took < 500.0,
                "check",
                format!("cancelled after {after} s: {end:?}, {took:.0} ms later"),
            );
        }
    }

    pub fn main() -> i32 {
        let mut args = std::env::args().skip(1).peekable();
        if args.peek().is_some_and(|a| a == SOUND_PROCESS) {
            return process::run();
        }
        let _com = Com::enter();
        let home = std::env::temp_dir().join(format!("play-lab-{}", std::process::id()));
        std::env::set_var("HUSHMIC_HOME", &home);
        let code = cases(args);
        let _ = std::fs::remove_dir_all(&home);
        code
    }

    fn cases(mut args: std::iter::Peekable<impl Iterator<Item = String>>) -> i32 {
        if args.peek().is_none() {
            println!("play-lab CASE... (see the top of its source)");
            return 2;
        }
        let outputs = Outputs::now();
        let out = outputs.default();
        let mut app = None;
        while let Some(case) = args.next() {
            let mut number = |usual: f64| {
                let n = args.peek().and_then(|a| a.parse().ok());
                n.inspect(|_| drop(args.next())).unwrap_or(usual)
            };
            let all = case == "all";
            let mut known = all;
            let mut is = |name: &str| {
                known |= case == name;
                all || case == name
            };
            if is("take") {
                to_its_end(&out);
            }
            if is("laps") {
                laps(&out);
            }
            if is("switch") {
                switch(&out);
            }
            if is("seek") {
                seek(&out);
            }
            if is("pause") {
                pause(&out);
            }
            if is("file") {
                file(&out);
            }
            if is("slow") {
                slow(&out);
            }
            if is("output") {
                let outputs = Outputs::now();
                output(&out, &outputs);
            }
            if is("cable") {
                let outputs = Outputs::now();
                into_the_cable(&out, &outputs);
            }
            if is("none") {
                let outputs = Outputs::now();
                none("none", &out, &outputs, None);
            }
            if is("load") {
                load(&out, number(30.0));
            }
            if case == "level" {
                known = true;
                level(number(20.0));
            }
            if ["page", "bare", "check"].contains(&case.as_str()) {
                let Some(file) = args.next() else {
                    println!("{case} VOICE");
                    return 2;
                };
                known = true;
                let app = app.get_or_insert_with(App::start);
                match case.as_str() {
                    "page" => page(&out, &file, app),
                    "bare" => {
                        let _back = Outputs::now();
                        let cable = cable().expect("VB-CABLE");
                        policy::switch(&cable, false).expect("VB-CABLE goes off");
                        page(&out, &file, app);
                    }
                    _ => check(&out, &file, app),
                }
            }
            if !known {
                println!("no such case: {case}");
                return 2;
            }
        }
        match FAILED.load(Relaxed) {
            0 => 0,
            n => {
                println!("{n} failed");
                1
            }
        }
    }
}
