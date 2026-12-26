// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Streams to and from sound devices (WASAPI), 48 kHz everywhere: Windows
//! converts for a device that runs with something else.
//!
//! A stream belongs to the thread that opened it, which also runs it and
//! lets it go. Each call may wait for a driver, so such a thread is a
//! [`Worker`](super::worker::Worker). Any error is the end of a stream;
//! [`mic_fault`] and [`cable_fault`] say what it means.

use super::com::{At, Event, Props};
use super::worker::LATE;
use super::Error;
use crate::proto::Fault;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows::core::{Interface, HRESULT};
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_NOT_FOUND, E_ACCESSDENIED, RPC_E_DISCONNECTED, RPC_E_SERVER_DIED,
    RPC_E_SERVER_DIED_DNE,
};
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::{
    KSDATAFORMAT_SUBTYPE_PCM, SPEAKER_FRONT_CENTER, SPEAKER_FRONT_LEFT, SPEAKER_FRONT_RIGHT,
    WAVE_FORMAT_EXTENSIBLE,
};
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::Storage::EnhancedStorage::PKEY_Devices_AudioDevice_RawProcessingSupported;
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

const RATE: u32 = 48_000;

/// Time on the clock the packets of a microphone are stamped with, in units
/// of 100 ns.
pub fn now() -> i64 {
    static PER_SECOND: OnceLock<i64> = OnceLock::new();
    let mut count = 0;
    // SAFETY: a place for a number each. They cannot fail on any Windows of
    // this century.
    let per_second = PER_SECOND.get_or_init(|| unsafe {
        let mut n = 0;
        let _ = QueryPerformanceFrequency(&mut n);
        n.max(1)
    });
    // SAFETY: as above.
    let _ = unsafe { QueryPerformanceCounter(&mut count) };
    (i128::from(count) * 10_000_000 / i128::from(*per_second)) as i64
}

fn units(time: Duration) -> i64 {
    (time.as_nanos() / 100) as i64
}

fn frames(time: Duration) -> usize {
    (time.as_micros() * u128::from(RATE) / 1_000_000) as usize
}

/// "5 ms", "5.3 ms".
fn ms(frames: usize) -> String {
    let tenths = (frames * 10_000 + RATE as usize / 2) / RATE as usize;
    match tenths % 10 {
        0 => format!("{} ms", tenths / 10),
        t => format!("{}.{t} ms", tenths / 10),
    }
}

// --- what an error means ------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Meaning {
    /// Windows' sound service does not answer.
    Service,
    /// The device went, or its settings changed under the stream: also when
    /// it can be opened again at once.
    Gone,
    Busy,
    Denied,
    Other,
}

fn meaning(e: &Error) -> Meaning {
    // The service's process has ended, or its door is not open yet:
    // RPC_S_SERVER_UNAVAILABLE, RPC_S_CALL_FAILED(_DNE), RPC_S_UNKNOWN_IF,
    // EPT_S_NOT_REGISTERED.
    const NOBODY_THERE: [u32; 5] = [1722, 1726, 1727, 1717, 1753];
    match HRESULT(e.code) {
        AUDCLNT_E_SERVICE_NOT_RUNNING
        | RPC_E_DISCONNECTED
        | RPC_E_SERVER_DIED
        | RPC_E_SERVER_DIED_DNE => Meaning::Service,
        c if NOBODY_THERE.map(HRESULT::from_win32).contains(&c) => Meaning::Service,
        AUDCLNT_E_DEVICE_INVALIDATED | AUDCLNT_E_RESOURCES_INVALIDATED => Meaning::Gone,
        c if c == ERROR_NOT_FOUND.to_hresult() || c == ERROR_FILE_NOT_FOUND.to_hresult() => {
            Meaning::Gone
        }
        AUDCLNT_E_DEVICE_IN_USE => Meaning::Busy,
        E_ACCESSDENIED => Meaning::Denied,
        _ => Meaning::Other,
    }
}

fn detail(e: &Error) -> String {
    match e.code {
        LATE => format!("{}: no answer", e.call),
        _ => e.to_string(),
    }
}

/// For a stream from a microphone.
pub fn mic_fault(e: &Error) -> Fault {
    match meaning(e) {
        Meaning::Service => Fault::AudioService,
        Meaning::Gone => Fault::MicGone,
        Meaning::Busy => Fault::MicBusy { by: None },
        Meaning::Denied => Fault::MicDenied,
        Meaning::Other => Fault::MicFailed { detail: detail(e) },
    }
}

/// Another program has the device for itself alone.
pub fn is_busy(e: &Error) -> bool {
    meaning(e) == Meaning::Busy
}

/// For a stream into VB-CABLE.
pub fn cable_fault(e: &Error) -> Fault {
    match meaning(e) {
        Meaning::Service => Fault::AudioService,
        Meaning::Gone => Fault::CableMissing,
        Meaning::Busy => Fault::CableBusy { by: None },
        Meaning::Denied | Meaning::Other => Fault::OutputFailed { detail: detail(e) },
    }
}

// --- samples ------------------------------------------------------------------------

/// How a device takes one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sample {
    Float,
    Bits16,
    /// In three bytes.
    Bits24,
    /// In the upper three of four bytes.
    Bits24In32,
    Bits32,
}

impl Sample {
    fn bytes(self) -> usize {
        match self {
            Sample::Bits16 => 2,
            Sample::Bits24 => 3,
            Sample::Float | Sample::Bits24In32 | Sample::Bits32 => 4,
        }
    }

    fn format(self, channels: u16) -> WAVEFORMATEXTENSIBLE {
        let bits = 8 * self.bytes() as u16;
        let align = channels * self.bytes() as u16;
        WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
                nChannels: channels,
                nSamplesPerSec: RATE,
                nAvgBytesPerSec: RATE * u32::from(align),
                nBlockAlign: align,
                wBitsPerSample: bits,
                cbSize: (size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()) as u16,
            },
            Samples: WAVEFORMATEXTENSIBLE_0 {
                wValidBitsPerSample: if self == Sample::Bits24In32 { 24 } else { bits },
            },
            dwChannelMask: match channels {
                1 => SPEAKER_FRONT_CENTER,
                2 => SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT,
                // Windows knows by the number.
                _ => 0,
            },
            SubFormat: match self {
                Sample::Float => KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
                _ => KSDATAFORMAT_SUBTYPE_PCM,
            },
        }
    }

    /// Writes each sample of `sound` `copies` times. Silence stays exact
    /// zeros, and what is no number becomes silence: Windows' mixer would
    /// hand it on to everything else that plays.
    fn write(self, sound: &[f32], copies: usize, out: &mut [u8]) {
        let bytes = self.bytes();
        for (v, out) in sound.iter().zip(out.chunks_exact_mut(bytes * copies)) {
            let v = if v.is_finite() { *v } else { 0.0 };
            let scaled = |top: f32| (v.clamp(-1.0, 1.0) * top).round() as i32;
            let sample = match self {
                Sample::Float => v.to_le_bytes(),
                Sample::Bits16 => scaled(32_767.0).to_le_bytes(),
                Sample::Bits24 => scaled(8_388_607.0).to_le_bytes(),
                Sample::Bits24In32 => (scaled(8_388_607.0) << 8).to_le_bytes(),
                Sample::Bits32 => scaled(2_147_483_647.0).to_le_bytes(),
            };
            for out in out.chunks_exact_mut(bytes) {
                out.copy_from_slice(&sample[..bytes]);
            }
        }
    }
}

// --- what both directions share ------------------------------------------------------

/// Shared with other programs: Windows wakes the thread, and converts.
const SHARED: u32 = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
    | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
    | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;

fn activate(device: &IMMDevice) -> Result<IAudioClient, Error> {
    // SAFETY: a plain call on a live object.
    unsafe { device.Activate(CLSCTX_ALL, None) }.at("IMMDevice::Activate(IAudioClient)")
}

/// `flags`, `length` and `period` as `IAudioClient::Initialize` has them.
fn initialize(
    client: &IAudioClient,
    mode: AUDCLNT_SHAREMODE,
    flags: u32,
    [length, period]: [i64; 2],
    format: &WAVEFORMATEXTENSIBLE,
) -> Result<(), Error> {
    // SAFETY: a live object, and a format that says its own size.
    unsafe { client.Initialize(mode, flags, length, period, &format.Format, None) }
        .at("IAudioClient::Initialize")
}

fn serve<T: Interface>(client: &IAudioClient, call: &'static str) -> Result<T, Error> {
    // SAFETY: a plain call on a live object.
    unsafe { client.GetService() }.at(call)
}

fn listen(client: &IAudioClient) -> Result<Event, Error> {
    let event = Event::new()?;
    // SAFETY: both streams below close it after their client.
    unsafe { client.SetEventHandle(event.handle()) }.at("IAudioClient::SetEventHandle")?;
    Ok(event)
}

fn start(client: &IAudioClient) -> Result<(), Error> {
    // SAFETY: a plain call on a live object.
    unsafe { client.Start() }.at("IAudioClient::Start")
}

/// What Windows runs a device with: "48000 Hz, 1 ch, 24 bit, 10 ms". Empty
/// when it does not say.
fn runs_with(device: &IMMDevice, client: &IAudioClient) -> String {
    let format = Props::of(device).and_then(|p| p.format(&PKEY_AudioEngine_DeviceFormat));
    let mut says = format
        .ok()
        .flatten()
        .map_or(String::new(), |f| f.to_string());
    let mut period = 0;
    // SAFETY: a place for a number.
    if unsafe { client.GetDevicePeriod(Some(&mut period), None) }.is_ok() && period > 0 {
        if !says.is_empty() {
            says += ", ";
        }
        says += &ms(frames(Duration::from_nanos(period as u64 * 100)));
    }
    says
}

// --- from a microphone ----------------------------------------------------------------

/// What may wait in Windows' buffer until the thread comes for it. That
/// costs no time; it is lost only after a longer standstill.
const ROOM: Duration = Duration::from_millis(100);

/// A microphone, shared with everybody else who records it.
pub struct Capture {
    client: IAudioClient,
    packets: IAudioCaptureClient,
    came: Event,
    /// The first packet of every stream says that something is missing.
    first: bool,
    says: String,
}

pub struct Packet<'a> {
    pub frames: usize,
    /// None: the driver says it is silent.
    pub sound: Option<&'a [f32]>,
    /// When the first frame was heard.
    pub heard: Option<i64>,
    /// Something is missing before it.
    pub gap: bool,
}

impl Capture {
    /// 48 kHz mono. `raw`: without the effects its maker and Windows put in,
    /// where the device can do that.
    pub fn open(mic: &IMMDevice, raw: bool) -> Result<Capture, Error> {
        let can = || {
            let key = &PKEY_Devices_AudioDevice_RawProcessingSupported;
            Props::of(mic).and_then(|p| p.flag(key)) == Ok(Some(true))
        };
        if raw && can() {
            let refused = [
                "IAudioClient2::SetClientProperties",
                "IAudioClient::Initialize",
            ];
            match Capture::open_as(mic, AUDCLNT_STREAMOPTIONS_RAW) {
                // Whatever is in its way, it is the same without, or better.
                Err(e) if refused.contains(&e.call) && meaning(&e) == Meaning::Other => {}
                done => return done,
            }
        }
        Capture::open_as(mic, AUDCLNT_STREAMOPTIONS_NONE)
    }

    fn open_as(mic: &IMMDevice, options: AUDCLNT_STREAMOPTIONS) -> Result<Capture, Error> {
        let client = activate(mic)?;
        let raw = options == AUDCLNT_STREAMOPTIONS_RAW;
        // "Communications" would turn other programs down while HushMic runs,
        // and clean the voice before HushMic does.
        let what = AudioClientProperties {
            cbSize: size_of::<AudioClientProperties>() as u32,
            bIsOffload: false.into(),
            eCategory: AudioCategory_Other,
            Options: options,
        };
        let told = client
            .cast::<IAudioClient2>()
            // SAFETY: a value that says its own size.
            .and_then(|c| unsafe { c.SetClientProperties(&what) })
            .at("IAudioClient2::SetClientProperties");
        if raw {
            told?;
        }
        let format = Sample::Float.format(1);
        let mode = AUDCLNT_SHAREMODE_SHARED;
        initialize(&client, mode, SHARED, [units(ROOM), 0], &format)?;
        let mut says = runs_with(mic, &client);
        if raw {
            says += ", raw";
        }
        Ok(Capture {
            came: listen(&client)?,
            packets: serve(&client, "IAudioClient::GetService(IAudioCaptureClient)")?,
            client,
            first: true,
            says,
        })
    }

    pub fn start(&self) -> Result<(), Error> {
        start(&self.client)
    }

    /// Set whenever a packet came.
    pub fn came(&self) -> &Event {
        &self.came
    }

    /// Hands over what came since the last time, and says how many packets
    /// that were. Fails when the device has gone meanwhile, too.
    pub fn read(&mut self, mut take: impl FnMut(Packet)) -> Result<usize, Error> {
        // Far more than the room above holds: a driver that never runs out
        // of packets must not keep the thread here.
        for n in 0..256 {
            // SAFETY: a plain call on a live object.
            let next = unsafe { self.packets.GetNextPacketSize() }
                .at("IAudioCaptureClient::GetNextPacketSize")?;
            if next == 0 {
                return Ok(n);
            }
            let (mut data, mut frames, mut flags, mut heard) = (std::ptr::null_mut(), 0, 0, 0);
            // SAFETY: a place for each answer.
            unsafe {
                self.packets
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut heard))
            }
            .at("IAudioCaptureClient::GetBuffer")?;
            if frames == 0 {
                return Ok(n); // and then there is nothing to give back
            }
            let says = |flag: _AUDCLNT_BUFFERFLAGS| flags & flag.0 as u32 != 0;
            let silent = says(AUDCLNT_BUFFERFLAGS_SILENT) || data.is_null();
            take(Packet {
                frames: frames as usize,
                // SAFETY: so many frames of one `f32` each, ours until they
                // are given back.
                sound: (!silent)
                    .then(|| unsafe { std::slice::from_raw_parts(data.cast(), frames as usize) }),
                heard: (!says(AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR)).then_some(heard as i64),
                gap: says(AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY) && !self.first,
            });
            self.first = false;
            // SAFETY: what `GetBuffer` gave.
            unsafe { self.packets.ReleaseBuffer(frames) }
                .at("IAudioCaptureClient::ReleaseBuffer")?;
        }
        Ok(256)
    }

    /// The device's own format and period, for people.
    pub fn says(&self) -> &str {
        &self.says
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // SAFETY: a plain call; the stream ends in any case.
        let _ = unsafe { self.client.Stop() };
    }
}

// --- to an output ----------------------------------------------------------------------

/// The period to ask for where HushMic has the cable alone. Shorter ones
/// were not faster on the way through VB-CABLE.
const SHORT: Duration = Duration::from_millis(5);
/// What a shared stream keeps in Windows' buffer: three of its periods. With
/// two, one late wake was heard.
const LEAD: Duration = Duration::from_millis(30);

/// VB-CABLE keeps what was on its way when a stream ends, up to 25 ms of it,
/// and lets it out when the next one begins. 20 ms of silence push it out
/// where HushMic has the cable alone, 100 ms where it shares it (40 did not).
const FLUSH_ALONE: Duration = Duration::from_millis(40);
const FLUSH_SHARED: Duration = Duration::from_millis(150);

/// An output that is played into.
pub struct Render {
    client: IAudioClient,
    buffers: IAudioRenderClient,
    wants: Event,
    sample: Sample,
    /// Of the sound, and how often each sample is written: a mono voice goes
    /// into both channels.
    channels: usize,
    copies: usize,
    /// The device's buffer, frames.
    size: usize,
    /// What a shared stream keeps in there. None: HushMic has the device
    /// alone, and writes all of the buffer each time.
    lead: Option<usize>,
    sound: Vec<f32>,
}

impl Render {
    /// The way into the cable, for HushMic alone. A mono voice.
    pub fn alone(cable: &IMMDevice) -> Result<Render, Error> {
        let mode = AUDCLNT_SHAREMODE_EXCLUSIVE;
        let client = activate(cable)?;
        let takes = |(sample, channels): &(Sample, u16)| {
            let format = sample.format(*channels);
            // SAFETY: a live object, and a format that says its own size.
            unsafe { client.IsFormatSupported(mode, &format.Format, None) }.is_ok()
        };
        let samples = [
            Sample::Bits24,
            Sample::Bits24In32,
            Sample::Bits32,
            Sample::Float,
            Sample::Bits16,
        ];
        let all = [2, 1].map(|channels| samples.map(|s| (s, channels)));
        let best = all.into_iter().flatten().find(takes);
        let (sample, channels) = best.ok_or(Error {
            call: "IAudioClient::IsFormatSupported",
            code: AUDCLNT_E_UNSUPPORTED_FORMAT.0,
        })?;
        let (mut usual, mut least) = (0, 0);
        // SAFETY: a place for each number.
        unsafe { client.GetDevicePeriod(Some(&mut usual), Some(&mut least)) }
            .at("IAudioClient::GetDevicePeriod")?;
        drop(client);

        let format = sample.format(channels);
        let short = units(SHORT).max(least);
        let mut opened = Render::with_period(cable, &format, short);
        if usual > short && opened.as_ref().is_err_and(|e| meaning(e) == Meaning::Other) {
            opened = Render::with_period(cable, &format, usual);
        }
        Render::new(opened?, sample, 1, channels as usize, None)
    }

    fn with_period(
        cable: &IMMDevice,
        format: &WAVEFORMATEXTENSIBLE,
        period: i64,
    ) -> Result<IAudioClient, Error> {
        let mode = AUDCLNT_SHAREMODE_EXCLUSIVE;
        let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
        let client = activate(cable)?;
        let done = initialize(&client, mode, flags, [period; 2], format);
        if done.as_ref().err().map(|e| e.code) != Some(AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED.0) {
            return done.map(|()| client);
        }
        // The one that was refused still says which size is the next that
        // fits. It cannot be used for anything else.
        // SAFETY: a plain call.
        let size = unsafe { client.GetBufferSize() }.at("IAudioClient::GetBufferSize")?;
        drop(client);
        let period = (1e7 * f64::from(size) / f64::from(RATE)).round() as i64;
        let client = activate(cable)?;
        initialize(&client, mode, flags, [period; 2], format)?;
        Ok(client)
    }

    /// The way into the cable beside other programs' sound. A mono voice.
    pub fn beside(cable: &IMMDevice) -> Result<Render, Error> {
        // Nobody hears HushMic itself, so nobody means it who turns programs
        // down: what was set in Windows' mixer is not kept, and a call does
        // not lower it.
        let r = Render::shared(cable, 1, 2, AUDCLNT_STREAMFLAGS_NOPERSIST)?;
        let session: Result<IAudioSessionControl2, _> =
            serve(&r.client, "IAudioClient::GetService(IAudioSessionControl2)");
        if let Ok(session) = session {
            // SAFETY: a plain call on a live object.
            let _ = unsafe { session.SetDuckingPreference(true) };
        }
        Ok(r)
    }

    /// An output somebody listens to. `channels` of sound.
    pub fn to_ears(output: &IMMDevice, channels: u16) -> Result<Render, Error> {
        match channels {
            1 => Render::shared(output, 1, 2, 0),
            n => Render::shared(output, n.into(), 1, 0),
        }
    }

    fn shared(
        output: &IMMDevice,
        channels: usize,
        copies: usize,
        more: u32,
    ) -> Result<Render, Error> {
        let client = activate(output)?;
        let format = Sample::Float.format((channels * copies) as u16);
        // Room for one period more than the lead.
        let length = units(LEAD) + units(Duration::from_millis(10));
        let mode = AUDCLNT_SHAREMODE_SHARED;
        initialize(&client, mode, SHARED | more, [length, 0], &format)?;
        Render::new(client, Sample::Float, channels, copies, Some(frames(LEAD)))
    }

    fn new(
        client: IAudioClient,
        sample: Sample,
        channels: usize,
        copies: usize,
        lead: Option<usize>,
    ) -> Result<Render, Error> {
        // SAFETY: a plain call.
        let size = unsafe { client.GetBufferSize() }.at("IAudioClient::GetBufferSize")? as usize;
        Ok(Render {
            wants: listen(&client)?,
            buffers: serve(&client, "IAudioClient::GetService(IAudioRenderClient)")?,
            client,
            sample,
            channels,
            copies,
            size,
            lead: lead.map(|l| l.min(size)),
            sound: vec![0.0; size * channels],
        })
    }

    /// Fills the buffer with silence. An output starts with a full one: with
    /// this, or with a first [`Render::fill`].
    pub fn silence(&mut self) -> Result<(), Error> {
        let frames = self.lead.unwrap_or(self.size) as u32;
        // SAFETY: as in `write`; Windows writes the silence.
        unsafe { self.buffers.GetBuffer(frames) }.at("IAudioRenderClient::GetBuffer")?;
        let silent = AUDCLNT_BUFFERFLAGS_SILENT.0 as u32;
        // SAFETY: what `GetBuffer` gave.
        unsafe { self.buffers.ReleaseBuffer(frames, silent) }
            .at("IAudioRenderClient::ReleaseBuffer")
    }

    pub fn start(&self) -> Result<(), Error> {
        start(&self.client)
    }

    /// HushMic has the device to itself.
    pub fn is_alone(&self) -> bool {
        self.lead.is_none()
    }

    /// Plays nothing any more, until it is started again: with a full
    /// buffer, as at first.
    pub fn stop(&self) -> Result<(), Error> {
        // SAFETY: a plain call on a live object.
        unsafe { self.client.Stop() }.at("IAudioClient::Stop")?;
        // It may have asked for more just before.
        self.wants.wait(Some(Duration::ZERO));
        // SAFETY: a plain call on a live object.
        unsafe { self.client.Reset() }.at("IAudioClient::Reset")
    }

    /// The last thing to do with a stream into the cable: nothing of the
    /// voice is left in there for whoever records it next.
    pub fn flush(&mut self) -> Result<(), Error> {
        let time = match self.lead {
            None => FLUSH_ALONE,
            Some(_) => FLUSH_SHARED,
        };
        let start = Instant::now();
        while start.elapsed() < time && self.wants.wait(Some(FLUSH_ALONE)) {
            self.fill(&mut |out| out.fill(0.0))?;
        }
        Ok(())
    }

    /// Set whenever the device wants more.
    pub fn wants(&self) -> &Event {
        &self.wants
    }

    /// Lets `make` write what the device wants now, if it wants anything.
    pub fn fill(&mut self, make: &mut dyn FnMut(&mut [f32])) -> Result<(), Error> {
        let frames = match self.lead {
            Some(lead) => lead.saturating_sub(self.waiting()?),
            None => self.size,
        };
        if frames == 0 {
            return Ok(());
        }
        // The thread came late, and the device is busy with the buffer it
        // would write into: the next one, then.
        let too_late = [AUDCLNT_E_BUFFER_ERROR.0, AUDCLNT_E_BUFFER_TOO_LARGE.0];
        match self.write(frames, make) {
            Err(e) if self.lead.is_none() && too_late.contains(&e.code) => Ok(()),
            done => done,
        }
    }

    fn write(&mut self, frames: usize, make: &mut dyn FnMut(&mut [f32])) -> Result<(), Error> {
        // SAFETY: a plain call on a live object.
        let place =
            unsafe { self.buffers.GetBuffer(frames as u32) }.at("IAudioRenderClient::GetBuffer")?;
        let sound = &mut self.sound[..frames * self.channels];
        make(sound);
        let bytes = sound.len() * self.copies * self.sample.bytes();
        // SAFETY: so many frames in the format it was opened with, ours
        // until they are given back.
        let out = unsafe { std::slice::from_raw_parts_mut(place, bytes) };
        self.sample.write(sound, self.copies, out);
        // SAFETY: what `GetBuffer` gave.
        unsafe { self.buffers.ReleaseBuffer(frames as u32, 0) }
            .at("IAudioRenderClient::ReleaseBuffer")
    }

    /// Frames in the device's buffer that nobody has heard yet. Fails when
    /// the device has gone.
    pub fn waiting(&self) -> Result<usize, Error> {
        // SAFETY: a plain call on a live object.
        unsafe { self.client.GetCurrentPadding() }
            .at("IAudioClient::GetCurrentPadding")
            .map(|n| n as usize)
    }

    /// How it runs, for people: "exclusive, 5 ms", "shared, 30 ms".
    pub fn says(&self) -> String {
        match self.lead {
            None => format!("exclusive, {}", ms(self.size)),
            Some(lead) => format!("shared, {}", ms(lead)),
        }
    }

    /// The clock that says how much was heard.
    pub fn clock(&self) -> Result<Clock, Error> {
        let clock: IAudioClock = serve(&self.client, "IAudioClient::GetService(IAudioClock)")?;
        // SAFETY: a plain call on a live object.
        let per_second = unsafe { clock.GetFrequency() }.at("IAudioClock::GetFrequency")?;
        Ok(Clock {
            clock,
            per_second: per_second.max(1),
        })
    }
}

impl Drop for Render {
    fn drop(&mut self) {
        // SAFETY: a plain call; the stream ends in any case.
        let _ = unsafe { self.client.Stop() };
    }
}

/// An output's own clock.
pub struct Clock {
    clock: IAudioClock,
    per_second: u64,
}

impl Clock {
    /// Frames that came out of the device since it was started.
    pub fn heard(&self) -> Result<u64, Error> {
        let mut position = 0;
        // SAFETY: a place for a number.
        unsafe { self.clock.GetPosition(&mut position, None) }.at("IAudioClock::GetPosition")?;
        Ok((u128::from(position) * u128::from(RATE) / u128::from(self.per_second)) as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_runs_in_units_of_100_ns() {
        // One look at our clock lies between two at Rust's, at both ends.
        let (outer, start, inner) = (Instant::now(), now(), Instant::now());
        std::thread::sleep(Duration::from_millis(50));
        let (least, ours, most) = (inner.elapsed(), now() - start, outer.elapsed());
        // Each of them rounds.
        let real = units(least) - 1..=units(most) + 1;
        assert!(real.contains(&ours), "{ours} against {real:?}");
    }

    #[test]
    fn numbers_for_people() {
        assert_eq!(ms(240), "5 ms");
        assert_eq!(ms(1440), "30 ms");
        assert_eq!(ms(256), "5.3 ms");
        assert_eq!(frames(Duration::from_millis(30)), 1440);
        assert_eq!(units(Duration::from_millis(5)), 50_000);
    }

    #[test]
    fn errors_mean_what_the_app_can_say() {
        let e = |code: HRESULT| Error {
            call: "IAudioClient::Initialize",
            code: code.0,
        };
        let other = AUDCLNT_E_UNSUPPORTED_FORMAT;
        let detail = "IAudioClient::Initialize: 0x88890008".to_string();
        for (code, mic, cable) in [
            (
                AUDCLNT_E_SERVICE_NOT_RUNNING,
                Fault::AudioService,
                Fault::AudioService,
            ),
            (
                HRESULT(0x8007_06ba_u32 as i32),
                Fault::AudioService,
                Fault::AudioService,
            ),
            (
                AUDCLNT_E_DEVICE_INVALIDATED,
                Fault::MicGone,
                Fault::CableMissing,
            ),
            (
                HRESULT(super::super::devices::GONE),
                Fault::MicGone,
                Fault::CableMissing,
            ),
            (
                AUDCLNT_E_DEVICE_IN_USE,
                Fault::MicBusy { by: None },
                Fault::CableBusy { by: None },
            ),
            (
                E_ACCESSDENIED,
                Fault::MicDenied,
                Fault::OutputFailed {
                    detail: "IAudioClient::Initialize: 0x80070005".into(),
                },
            ),
            (
                other,
                Fault::MicFailed {
                    detail: detail.clone(),
                },
                Fault::OutputFailed { detail },
            ),
        ] {
            assert_eq!((mic_fault(&e(code)), cable_fault(&e(code))), (mic, cable));
        }
        let late = mic_fault(&e(HRESULT(LATE)));
        let detail = "IAudioClient::Initialize: no answer".into();
        assert_eq!(late, Fault::MicFailed { detail });
    }

    #[test]
    fn samples_as_devices_take_them() {
        let write = |sample: Sample, sound: &[f32], copies| {
            let mut out = vec![0xee; sound.len() * copies * sample.bytes()];
            sample.write(sound, copies, &mut out);
            out
        };
        assert_eq!(
            write(Sample::Bits16, &[1.0, -1.0, 0.5], 1),
            [0xff, 0x7f, 0x01, 0x80, 0x00, 0x40]
        );
        assert_eq!(
            write(Sample::Bits24, &[1.0, -2.0], 2),
            [0xff, 0xff, 0x7f, 0xff, 0xff, 0x7f, 0x01, 0, 0x80, 0x01, 0, 0x80]
        );
        assert_eq!(
            write(Sample::Bits24In32, &[1.0, -1.0], 1),
            [0, 0xff, 0xff, 0x7f, 0, 1, 0, 0x80]
        );
        assert_eq!(
            write(Sample::Bits32, &[1.0, -1.0], 1),
            [0xff, 0xff, 0xff, 0x7f, 0, 0, 0, 0x80]
        );
        assert_eq!(
            write(Sample::Float, &[0.25, 1.5], 2),
            [
                [0, 0, 0x80, 0x3e],
                [0, 0, 0x80, 0x3e],
                [0, 0, 0xc0, 0x3f],
                [0, 0, 0xc0, 0x3f]
            ]
            .concat()
        );
        // Silence is exact, and what is no number is silence.
        for sample in [
            Sample::Float,
            Sample::Bits16,
            Sample::Bits24,
            Sample::Bits24In32,
            Sample::Bits32,
        ] {
            let out = write(sample, &[0.0, f32::NAN, f32::INFINITY], 2);
            assert!(out.iter().all(|b| *b == 0), "{sample:?}");
        }
    }

    #[test]
    fn formats_say_what_they_are() {
        use super::super::com::Format;
        let says = |sample: Sample, channels| {
            let f = sample.format(channels);
            // SAFETY: a format that says its own size.
            unsafe { Format::of(&f.Format) }.unwrap().to_string()
        };
        assert_eq!(says(Sample::Float, 1), "48000 Hz, 1 ch, 32 float");
        assert_eq!(says(Sample::Bits24, 2), "48000 Hz, 2 ch, 24 bit");
        assert_eq!(says(Sample::Bits24In32, 2), "48000 Hz, 2 ch, 24 bit");
        let f = Sample::Bits24.format(2).Format;
        assert_eq!({ f.nBlockAlign }, 6);
        assert_eq!({ f.nAvgBytesPerSec }, 288_000);
    }
}
