// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The microphone as programs see it, on a Windows with the usbip-win2
//! driver and in a session with sound. Not part of the usual run; in the
//! desktop session, one after the other:
//!
//! `plugged_in-….exe --ignored --test-threads=1 --nocapture`
//!
//! `HUSHMIC_TEST_SECONDS` sets how long the long recording is (30),
//! `HUSHMIC_TEST_BUSY` how many threads keep the processor busy meanwhile
//! (0), `HUSHMIC_TEST_ROUNDS` how often it is plugged in and out (20).
#![cfg(windows)]

use hushmic_usbmic::{Identity, Mic, Question, Source};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{IUnknown, Interface, Result as WinResult, BOOL, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

/// What a program got at once.
#[derive(Clone, Copy, Debug)]
struct Packet {
    frames: usize,
    /// Its first sample's number in the stream, as Windows counts.
    position: u64,
    /// When that one was recorded, as Windows says, and when it came here.
    recorded: u64,
    came: u64,
    /// Windows says something is missing before it.
    gap: bool,
}

#[derive(Default)]
struct Recording {
    samples: Vec<f32>,
    packets: Vec<Packet>,
}

/// The performance counter in ticks of 100 ns, as WASAPI's times are.
fn ticks() -> u64 {
    let (mut n, mut f) = (0, 0);
    // SAFETY: each writes the one number.
    unsafe {
        QueryPerformanceCounter(&mut n).unwrap();
        QueryPerformanceFrequency(&mut f).unwrap();
    }
    (n as u128 * 10_000_000 / f as u128) as u64
}

/// The sound device whose id is `id`. COM stays with the thread.
fn device(id: &str) -> WinResult<IMMDevice> {
    let id: Vec<u16> = id.encode_utf16().chain(Some(0)).collect();
    // SAFETY: a text with its end; the objects free themselves.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        all.GetDevice(PCWSTR(id.as_ptr()))
    }
}

/// The ids of the microphones in Windows' list.
fn listed() -> WinResult<Vec<String>> {
    // SAFETY: the objects free themselves; an id is the caller's to free.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let list = all.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
        let id = |k| {
            let id = list.Item(k)?.GetId()?;
            let own = id.to_string();
            CoTaskMemFree(Some(id.0.cast()));
            Ok(own.expect("letters"))
        };
        (0..list.GetCount()?).map(id).collect()
    }
}

/// What a program that records says about itself.
#[derive(Clone, Copy)]
struct Manner(AUDIO_STREAM_CATEGORY, AUDCLNT_STREAMOPTIONS);

const PLAIN: Manner = Manner(AudioCategory_Other, AUDCLNT_STREAMOPTIONS_NONE);
const CALL: Manner = Manner(AudioCategory_Communications, AUDCLNT_STREAMOPTIONS_NONE);
const RAW: Manner = Manner(AudioCategory_Other, AUDCLNT_STREAMOPTIONS_RAW);

/// Records as most programs do: shared, 48 kHz, mono, float. Ends after
/// `limit`, or when the device goes.
fn record(id: &str, manner: Manner, limit: Duration) -> WinResult<Recording> {
    let mut all = Recording::default();
    let format = WAVEFORMATEX {
        wFormatTag: 3,
        nChannels: 1,
        nSamplesPerSec: 48_000,
        nAvgBytesPerSec: 192_000,
        nBlockAlign: 4,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    let device = device(id)?;
    // SAFETY: every pointer lives through its call; a buffer is read only
    // until it is given back.
    unsafe {
        let client: IAudioClient2 = device.Activate(CLSCTX_ALL, None)?;
        client.SetClientProperties(&AudioClientProperties {
            cbSize: size_of::<AudioClientProperties>() as u32,
            bIsOffload: false.into(),
            eCategory: manner.0,
            Options: manner.1,
        })?;
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            10_000_000,
            0,
            &format,
            None,
        )?;
        let event = CreateEventW(None, false, false, None)?;
        client.SetEventHandle(event)?;
        let capture: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        let start = Instant::now();
        let mut one = || -> WinResult<bool> {
            if capture.GetNextPacketSize()? == 0 {
                return Ok(false);
            }
            let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
            let (mut position, mut recorded) = (0, 0);
            capture.GetBuffer(
                &mut data,
                &mut frames,
                &mut flags,
                Some(&mut position),
                Some(&mut recorded),
            )?;
            let got = std::slice::from_raw_parts(data.cast::<f32>(), frames as usize);
            all.samples.extend_from_slice(got);
            all.packets.push(Packet {
                frames: frames as usize,
                position,
                recorded,
                came: ticks(),
                gap: flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0,
            });
            capture.ReleaseBuffer(frames)?;
            Ok(true)
        };
        let mut end = Ok(false);
        while start.elapsed() < limit && end.is_ok() {
            if WaitForSingleObject(event, 200) == WAIT_OBJECT_0 {
                end = std::iter::repeat_with(&mut one)
                    .find(|r| !matches!(r, Ok(true)))
                    .unwrap_or(Ok(false));
            }
        }
        let _ = client.Stop();
        let _ = CloseHandle(event);
        match end {
            Err(e) if e.code() == AUDCLNT_E_DEVICE_INVALIDATED => {}
            end => _ = end?,
        }
    }
    Ok(all)
}

/// What the source did, for the test to look at.
#[derive(Default)]
struct Seen {
    samples: AtomicU64,
    /// When somebody started or stopped to listen.
    listened: Mutex<Vec<(u64, bool)>>,
    /// When the ramp began anew: the time its first sample was due.
    starts: Mutex<Vec<u64>>,
}

impl Seen {
    fn listened(&self) -> Vec<bool> {
        self.listened.lock().unwrap().iter().map(|l| l.1).collect()
    }
}

/// A ramp from -24000 to 23999, once a second: every sample says which one
/// it is, and a missing one shows.
#[derive(Clone, Default)]
struct Ramp {
    seen: Arc<Seen>,
    at: u64,
}

impl Source for Ramp {
    fn listened(&mut self, on: bool) {
        self.seen.listened.lock().unwrap().push((ticks(), on));
    }

    fn fill(&mut self, out: &mut [i16]) {
        let (now, len) = (ticks(), out.len());
        for (i, s) in out.iter_mut().enumerate() {
            let step = self.at % 48_000;
            if step == 0 {
                // The piece is asked for when its last sample is due.
                let ago = (len - i) as u64 * 10_000_000 / 48_000;
                self.seen.starts.lock().unwrap().push(now - ago);
            }
            *s = (step as i32 - 24_000) as i16;
            self.at += 1;
        }
        self.seen.samples.fetch_add(out.len() as u64, Relaxed);
    }
}

fn whole(s: f32) -> f32 {
    s * 32768.0
}

/// Where a recording does not go on as the ramp does, without the silence at
/// its start: which sample, what should have come, what came.
fn jumps(samples: &[f32]) -> Vec<(usize, f32, f32)> {
    let start = samples.iter().position(|s| *s != 0.0).unwrap_or(0);
    let pairs = samples[start..].windows(2).enumerate();
    pairs
        .filter_map(|(i, w)| {
            let (one, next) = (whole(w[0]), whole(w[1]));
            let wanted = if one == 23_999.0 {
                -24_000.0
            } else {
                one + 1.0
            };
            (next != wanted).then_some((start + i + 1, wanted, next))
        })
        .collect()
}

fn spread(what: &str, mut all: Vec<f64>) -> f64 {
    all.sort_by(f64::total_cmp);
    let at = |part: f64| all[((all.len() - 1) as f64 * part) as usize];
    println!(
        "{what}, ms: min {:.1}, median {:.1}, 99 % {:.1}, max {:.1}",
        at(0.0),
        at(0.5),
        at(0.99),
        at(1.0)
    );
    at(0.5)
}

fn number(name: &str, otherwise: u64) -> u64 {
    let s = std::env::var(name);
    s.ok().and_then(|s| s.parse().ok()).unwrap_or(otherwise)
}

/// A microphone without Windows' effects. After such a change Windows ends
/// the next stream, so one is opened that no test needs.
fn without_effects(new: impl Fn(Ramp) -> Mic, source: &Ramp) -> Mic {
    let mic = new(source.clone());
    if !mic.set_effects(false).unwrap() {
        return mic;
    }
    drop(mic);
    let mic = new(Ramp::default());
    let _ = record(mic.endpoint().0, PLAIN, seconds(1));
    drop(mic);
    new(source.clone())
}

/// The test microphone, without Windows' effects.
fn plug(source: &Ramp) -> Mic {
    let new = |source| {
        let t = Instant::now();
        let mic = Mic::plug_as(&Identity::test(), Box::new(source)).unwrap();
        println!("plugged in after {} ms", t.elapsed().as_millis());
        mic
    };
    let mic = without_effects(new, source);
    assert_eq!(mic.endpoint().1, "Microphone (HushMic Test Microphone)");
    mic
}

/// Waits until `source` was asked for this many samples: a program records.
/// Windows needs from 0.05 s to half a second to start a stream.
fn until_asked(source: &Ramp, samples: u64) {
    let t = Instant::now();
    while source.seen.samples.load(Relaxed) < samples {
        assert!(t.elapsed() < seconds(10), "no program records");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn show(questions: Vec<Question>) {
    for (setup, answered) in questions {
        let hex: Vec<String> = setup.iter().map(|b| format!("{b:02X}")).collect();
        println!("{} {answered}", hex.join(" "));
    }
}

fn seconds(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// Every sample arrives, once and in its order, however busy the computer
/// is, and Windows knows when it was recorded.
#[test]
#[ignore = "needs the driver and a sound session"]
fn a_long_recording_has_no_gap() {
    let long = number("HUSHMIC_TEST_SECONDS", 30);
    let busy = number("HUSHMIC_TEST_BUSY", 0);
    let source = Ramp::default();
    let mic = plug(&source);
    let end = Arc::new(AtomicBool::new(false));
    let threads: Vec<_> = (0..busy)
        .map(|_| {
            let end = end.clone();
            std::thread::spawn(move || {
                while !end.load(Relaxed) {
                    std::hint::spin_loop();
                }
            })
        })
        .collect();
    let r = record(mic.endpoint().0, PLAIN, seconds(long)).unwrap();
    end.store(true, Relaxed);
    threads.into_iter().for_each(|t| t.join().unwrap());
    let jumps = jumps(&r.samples);
    let flagged = r.packets.iter().skip(1).filter(|p| p.gap).count();
    println!(
        "{} samples in {} packets, {} jumps {:?}, {flagged} flagged as a gap, {:?}",
        r.samples.len(),
        r.packets.len(),
        jumps.len(),
        &jumps[..jumps.len().min(10)],
        mic.counts(),
    );
    let age = |p: &Packet| {
        let last = p.recorded + p.frames as u64 * 10_000_000 / 48_000;
        (p.came as f64 - last as f64) / 1e4
    };
    let ages = r.packets.iter().map(age).collect();
    let median = spread("the newest sample's age by Windows' time stamp", ages);
    assert_eq!((jumps.len(), mic.counts().gaps), (0, 0));
    assert_eq!(mic.counts().restarts, 0);
    let wanted = long as f64 * 48_000.0;
    assert!((r.samples.len() as f64 / wanted - 1.0).abs() < 0.02);
    assert!(median > 0.0 && median < 30.0);
    // The stream's own count goes on without a hole as well.
    let hole = |w: &&[Packet]| w[1].position != w[0].position + w[0].frames as u64;
    assert_eq!(r.packets.windows(2).filter(hole).count(), 0);
}

/// From the source to a program that records.
#[test]
#[ignore = "needs the driver and a sound session"]
fn the_way_to_a_program_is_short() {
    let source = Ramp::default();
    let mic = plug(&source);
    let r = record(mic.endpoint().0, PLAIN, seconds(12)).unwrap();
    let mut came = Vec::new();
    let mut at = 0;
    for p in &r.packets {
        let samples = &r.samples[at..at + p.frames];
        if samples.iter().any(|s| whole(*s) == -24_000.0) {
            came.push(p.came);
        }
        at += p.frames;
    }
    let starts = source.seen.starts.lock().unwrap();
    let way = came.iter().filter_map(|c| {
        let start = starts.iter().rfind(|s| *s <= c)?;
        Some((c - start) as f64 / 1e4)
    });
    let way: Vec<f64> = way.collect();
    assert!(way.len() > 8, "{way:?}");
    let median = spread("from the source to the program", way);
    assert!(median < 25.0);
    let first = source.seen.listened.lock().unwrap()[0].0;
    let heard = (r.packets[0].came - first) as f64 / 1e4;
    println!("the first sound {heard:.1} ms after the source was told");
}

/// HushMic's own microphone reaches every program as it is, a call's too.
#[test]
#[ignore = "needs the driver and a sound session"]
fn windows_leaves_our_sound_alone() {
    let source = Ramp::default();
    // On a computer that never had it, the first time makes the choice for
    // no effects.
    drop(Mic::plug(Box::new(source.clone())).unwrap());
    let mic = Mic::plug(Box::new(source.clone())).unwrap();
    assert_eq!(mic.endpoint().1, "Microphone (HushMic)");
    assert!(!mic.set_effects(false).unwrap(), "its effects were on");
    let (id, list) = (mic.endpoint().0, listed().unwrap());
    assert!(list.iter().any(|l| l == id), "{id} in {list:?}");
    for (what, manner) in [("plain", PLAIN), ("a call", CALL), ("raw", RAW)] {
        let r = record(mic.endpoint().0, manner, seconds(3)).unwrap();
        let jumps = jumps(&r.samples);
        println!("{what}: {} samples, {} jumps", r.samples.len(), jumps.len());
        assert_eq!(jumps.len(), 0, "{what}: {:?}", &jumps[..1]);
        assert!(r.samples.len() > 100_000);
    }
    // Asked for what is so already, Windows is not told, which would end the
    // streams.
    let (id, before) = (id.to_owned(), source.seen.samples.load(Relaxed));
    let program = std::thread::spawn(move || record(&id, PLAIN, seconds(2)));
    until_asked(&source, before + 24_000);
    assert!(!mic.set_effects(false).unwrap());
    let samples = program.join().unwrap().unwrap().samples.len();
    assert!(samples > 80_000, "{samples} samples");
    // The user's own choice stays.
    assert!(mic.set_effects(true).unwrap());
    drop(mic);
    let mic = Mic::plug(Box::new(source)).unwrap();
    // With effects, the first program that opens a microphone that was just
    // plugged in loses it at once: Windows loads them only then. True for
    // every microphone.
    let first = record(mic.endpoint().0, CALL, seconds(3));
    let samples = first.map_or(0, |r| r.samples.len());
    println!("the first one with effects got {samples} samples");
    let r = record(mic.endpoint().0, CALL, seconds(3)).unwrap();
    println!("with Windows' effects: {} jumps", jumps(&r.samples).len());
    let raw = record(mic.endpoint().0, RAW, seconds(3)).unwrap();
    mic.set_effects(false).unwrap();
    assert!(jumps(&r.samples).len() > 1000, "Windows had no effects on");
    assert_eq!(jumps(&raw.samples).len(), 0);
}

/// The very first time, HushMic switches Windows' effects off, and Windows
/// likes to end a stream for that: the first one, or one of the next seconds.
/// It took one in nearly every round when the switch was simply changed, and
/// takes one in some 400 rounds now.
#[test]
#[ignore = "needs the driver and a sound session"]
fn the_very_first_recordings_are_whole() {
    let (mut took, mut lost) = (Vec::new(), Vec::new());
    for round in 0..number("HUSHMIC_TEST_ROUNDS", 20) {
        let mic = Mic::plug(Box::new(Ramp::default())).unwrap();
        mic.unplug_as_new().unwrap();
        let t = Instant::now();
        let mic = Mic::plug(Box::new(Ramp::default())).unwrap();
        took.push(t.elapsed().as_secs_f64() * 1e3);
        assert!(!mic.set_effects(false).unwrap(), "its effects are on");
        for take in 0..8 {
            let r = record(mic.endpoint().0, PLAIN, Duration::from_millis(250));
            let samples = r.map(|r| r.samples.len());
            if !samples.as_ref().is_ok_and(|n| *n > 7_000) {
                lost.push(format!("round {round}, take {take}: {samples:?}"));
            }
        }
    }
    spread("until it was there", took);
    assert!(lost.len() < 2, "recordings that Windows ended: {lost:?}");
}

/// The mute and the volume in Windows' settings are the device's own.
#[test]
#[ignore = "needs the driver and a sound session"]
fn mute_and_volume_in_windows_count() {
    let source = Ramp::default();
    let mic = plug(&source);
    let id = mic.endpoint().0.to_owned();
    // SAFETY: plain calls.
    let volume: IAudioEndpointVolume =
        unsafe { device(&id).unwrap().Activate(CLSCTX_ALL, None) }.unwrap();
    let null = std::ptr::null();
    let peak = |r: Recording| {
        let last = &r.samples[r.samples.len() - 48_000..];
        last.iter().fold(0.0, |a: f32, s| a.max(whole(*s).abs()))
    };
    // SAFETY: plain calls; no event context.
    unsafe {
        let (mut low, mut high, mut step) = (0.0, 0.0, 0.0);
        volume
            .GetVolumeRange(&mut low, &mut high, &mut step)
            .unwrap();
        println!("volume from {low} to {high} dB by {step}");
        assert_eq!((low, high), (-48.0, 0.0));
        assert_eq!(volume.GetMasterVolumeLevel().unwrap(), 0.0);
        volume.SetMute(true, null).unwrap();
        assert_eq!(peak(record(&id, PLAIN, seconds(2)).unwrap()), 0.0);
        volume.SetMute(false, null).unwrap();
        assert_eq!(peak(record(&id, PLAIN, seconds(2)).unwrap()), 24_000.0);
        volume.SetMasterVolumeLevel(-6.0, null).unwrap();
        let half = peak(record(&id, PLAIN, seconds(2)).unwrap());
        println!("at -6 dB: {half}");
        assert!((half - 12_029.0).abs() < 60.0);
        volume.SetMasterVolumeLevel(0.0, null).unwrap();
        assert_eq!(peak(record(&id, PLAIN, seconds(2)).unwrap()), 24_000.0);
    }
    show(mic.unplug());
}

/// The source hears who listens, and nothing of a short interruption.
#[test]
#[ignore = "needs the driver and a sound session"]
fn the_source_knows_when_somebody_listens() {
    let source = Ramp::default();
    let mic = plug(&source);
    let seen = &source.seen;
    let id = mic.endpoint().0;
    std::thread::sleep(seconds(1));
    assert_eq!((seen.listened(), seen.samples.load(Relaxed)), (vec![], 0));
    record(id, PLAIN, seconds(1)).unwrap();
    record(id, PLAIN, seconds(1)).unwrap();
    assert_eq!(seen.listened(), [true]);
    assert_eq!(mic.counts().restarts, 1);
    std::thread::sleep(seconds(4));
    assert_eq!(seen.listened(), [true, false]);
    // Nobody listens: nothing is asked for.
    let before = seen.samples.load(Relaxed);
    std::thread::sleep(seconds(1));
    assert_eq!(seen.samples.load(Relaxed), before);
    record(id, PLAIN, seconds(1)).unwrap();
    drop(mic);
    assert_eq!(seen.listened(), [true, false, true, false]);
}

/// Shows the sound device `id` to programs or not, as Windows' sound settings
/// do it. About the interface see `effects.rs` in the sources.
fn show_to_programs(id: &str, on: bool) {
    #[repr(C)]
    struct Table {
        others: [usize; 14],
        show: unsafe extern "system" fn(*mut c_void, PCWSTR, BOOL) -> HRESULT,
    }
    const CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const POLICY: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
    let id: Vec<u16> = id.encode_utf16().chain(Some(0)).collect();
    // SAFETY: an object of this interface starts with the address of its
    // table; it frees itself. The text lives through the call.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let client: IUnknown = CoCreateInstance(&CLIENT, None, CLSCTX_ALL).unwrap();
        let mut raw = std::ptr::null_mut();
        client.query(&POLICY, &mut raw).unwrap();
        let policy = IUnknown::from_raw(raw);
        let table = &**policy.as_raw().cast::<*const Table>();
        (table.show)(policy.as_raw(), PCWSTR(id.as_ptr()), on.into()).unwrap();
    }
}

/// The user switched it off in Windows' sound settings. The next start does
/// not take long, and it stays plugged in: there the user switches it on.
#[test]
#[ignore = "needs the driver and a sound session"]
fn a_microphone_that_is_switched_off_stays_there() {
    /// On again, whatever happens.
    struct Off(String);
    impl Drop for Off {
        fn drop(&mut self) {
            show_to_programs(&self.0, true);
        }
    }
    let mic = plug(&Ramp::default());
    let (id, name) = mic.endpoint();
    let (id, name) = (id.to_owned(), name.to_owned());
    let off = Off(id.clone());
    show_to_programs(&id, false);
    drop(mic);
    let source = Ramp::default();
    let t = Instant::now();
    let mic = Mic::plug_as(&Identity::test(), Box::new(source.clone())).unwrap();
    let took = t.elapsed();
    println!("there, and off, after {} ms", took.as_millis());
    assert!(took < seconds(3), "{took:?}");
    assert_eq!(mic.endpoint(), (&id[..], &name[..]));
    assert!(record(&id, RAW, seconds(1)).is_err(), "who can have it?");
    assert!(mic.alive());
    drop(off);
    let t = Instant::now();
    while record(&id, RAW, seconds(1)).is_err() {
        assert!(t.elapsed() < seconds(5), "on again, and nobody can have it");
        std::thread::sleep(Duration::from_millis(50));
    }
    println!("on again after {} ms", t.elapsed().as_millis());
    assert!(mic.alive());
}

/// In and out again and again: the same microphone for Windows, nothing
/// left behind.
#[test]
#[ignore = "needs the driver and a sound session"]
fn it_comes_and_goes() {
    let rounds = number("HUSHMIC_TEST_ROUNDS", 20);
    let mut id = String::new();
    let (mut there, mut gone) = (Vec::new(), Vec::new());
    for round in 0..rounds {
        let source = Ramp::default();
        let t = Instant::now();
        let mic = Mic::plug_as(&Identity::test(), Box::new(source.clone()))
            .unwrap_or_else(|e| panic!("round {round}: {e}"));
        there.push(t.elapsed().as_secs_f64() * 1e3);
        assert!(mic.alive());
        if round == 0 {
            id = mic.endpoint().0.to_owned();
        }
        assert_eq!(mic.endpoint().0, id, "round {round}");
        // Some while a program records, some without.
        if round % 4 == 0 {
            let id = id.clone();
            let program = std::thread::spawn(move || record(&id, RAW, seconds(20)));
            until_asked(&source, 12_000);
            drop(mic);
            let r = program.join().unwrap().unwrap();
            assert!(!r.samples.is_empty(), "round {round}");
        } else {
            let t = Instant::now();
            drop(mic);
            gone.push(t.elapsed().as_secs_f64() * 1e3);
        }
    }
    spread("until it was there", there);
    spread("until it was gone", gone);
}

/// Two users of one computer can each have theirs: two microphones, the
/// second with a number in front of its name. Alone, each gets the first.
#[test]
#[ignore = "needs the driver and a sound session"]
fn two_of_a_name_are_two_microphones() {
    let (one, two) = (Ramp::default(), Ramp::default());
    let first = plug(&one);
    let new = |source| Mic::plug_as(&Identity::test(), Box::new(source)).unwrap();
    let second = without_effects(new, &two);
    println!("{:?} and {:?}", first.endpoint(), second.endpoint());
    let id = second.endpoint().0.to_owned();
    assert_ne!(first.endpoint().0, id);
    assert!(second.endpoint().1.contains("- HushMic Test Microphone)"));
    assert!(first.alive() && second.alive());
    let program = std::thread::spawn(move || record(&id, PLAIN, seconds(3)));
    let r = record(first.endpoint().0, PLAIN, seconds(3)).unwrap();
    assert_eq!(jumps(&r.samples).len(), 0);
    let r = program.join().unwrap().unwrap();
    assert_eq!(jumps(&r.samples).len(), 0);
    let id = first.endpoint().0.to_owned();
    drop(first);
    assert!(second.alive());
    let again = plug(&one);
    assert_eq!(again.endpoint().0, id);
}

/// Another program on this computer that asks for the device itself, at the
/// very moment it is waiting to be attached, gets nothing: only Windows'
/// kernel does. Otherwise it could listen without the user's leave.
#[test]
#[ignore = "needs the driver and a sound session"]
fn no_program_gets_the_microphone_past_windows() {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};
    // OP_REQ_IMPORT for the bus id of the test microphone.
    let mut request = [0; 40];
    request[..4].copy_from_slice(&[0x01, 0x11, 0x80, 0x03]);
    let bus_id = b"hushmic/HUSHMICTESTMICROPHON";
    request[8..8 + bus_id.len()].copy_from_slice(bus_id);
    let end = Arc::new(AtomicBool::new(false));
    let tries = [AtomicU64::new(0), AtomicU64::new(0)];
    std::thread::scope(|s| {
        // Windows takes its time with a port that nobody has open, so that
        // it needs many to meet the moment.
        for n in 0..64 {
            let (end, tries) = (&end, &tries);
            s.spawn(move || {
                std::thread::sleep(Duration::from_millis(8 * n));
                let at = SocketAddr::from(([127, 0, 0, 1], 48740));
                while !end.load(Relaxed) {
                    let Ok(mut line) = TcpStream::connect(at) else {
                        continue;
                    };
                    tries[0].fetch_add(1, Relaxed);
                    let _ = line.write_all(&request);
                    let mut answer = [0; 8];
                    if line.read_exact(&mut answer).is_ok() {
                        tries[1].fetch_add(1, Relaxed);
                    }
                }
            });
        }
        for _ in 0..10 {
            let mic = Mic::plug_as(&Identity::test(), Box::new(Ramp::default()));
            assert!(mic.unwrap().alive());
        }
        end.store(true, Relaxed);
    });
    let [tried, answered] = tries.map(AtomicU64::into_inner);
    println!("{tried} connections of another program, {answered} answered");
    assert!(tried > 0);
    assert_eq!(answered, 0);
}

/// A HushMic that is killed while a program records leaves nothing behind:
/// the next one is the same microphone again at once, and stays it when the
/// driver would have tried to get the first one back.
#[test]
#[ignore = "needs the driver and a sound session"]
fn a_killed_program_leaves_nothing_behind() {
    use std::io::{BufRead, BufReader};
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    const KILLED: &str = "HUSHMIC_TEST_KILLED";
    const SAYS: &str = "ENDPOINT ";
    if std::env::var_os(KILLED).is_some() {
        let mic = plug(&Ramp::default());
        println!("{SAYS}{}", mic.endpoint().0);
        std::thread::sleep(seconds(60));
        return;
    }
    // This program once more, for this test alone, and its microphone.
    let start = || {
        let name = "a_killed_program_leaves_nothing_behind";
        let mut other = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--nocapture", "--exact", name])
            .env(KILLED, "1")
            .stdout(Stdio::piped())
            .creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0)
            .spawn()
            .unwrap();
        let said = BufReader::new(other.stdout.take().unwrap()).lines();
        let id = said
            .map_while(Result::ok)
            .find_map(|l| Some(l.strip_prefix(SAYS)?.to_owned()));
        (other, id.expect("the other program has its microphone"))
    };
    let end = |mut other: Child| {
        other.kill().unwrap();
        other.wait().unwrap();
    };
    // The driver takes up to 30 ms to unplug it by itself. Whoever comes in
    // that time takes its place and is not a second one.
    for ms in [0, 4, 8, 12, 16, 20, 24, 28, 40] {
        let (other, id) = start();
        end(other);
        std::thread::sleep(Duration::from_millis(ms));
        assert_eq!(plug(&Ramp::default()).endpoint().0, id, "after {ms} ms");
    }
    let (other, id) = start();
    let program = {
        let id = id.clone();
        std::thread::spawn(move || record(&id, PLAIN, seconds(30)))
    };
    std::thread::sleep(seconds(2));
    end(other);
    let t = Instant::now();
    let mic = plug(&Ramp::default());
    let took = t.elapsed();
    assert_eq!(mic.endpoint().0, id);
    assert!(took < seconds(3), "{took:?}");
    let r = program.join().unwrap().unwrap();
    println!("the program got {} samples", r.samples.len());
    assert!(t.elapsed() < seconds(10), "it did not notice");
    // The driver's first attempt comes after 30 s.
    std::thread::sleep(seconds(35));
    assert!(mic.alive());
    let r = record(&id, PLAIN, seconds(2)).unwrap();
    assert_eq!(jumps(&r.samples).len(), 0);
}
