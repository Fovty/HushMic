// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! A microphone's plain signal, for a page that shows its level before
//! HushMic runs on it.

use super::com::{enumerator, given_text, At, Com};
use super::streams::{Quiet, DEAD, FIRST, LOOK, QUIET_IF_DENIED};
use super::wasapi::{mic_fault, Capture};
use super::worker::{Sign, Woken, Worker, LATE};
use super::{devices, privacy, Error};
use crate::proto::Fault;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::{eCapture, eConsole};

/// Until the first sound; a driver that takes longer hangs.
const OPEN: Duration = Duration::from_secs(10);

/// Records until dropped.
pub struct Recorder {
    worker: Option<Worker>,
    ended: Arc<Ended>,
}

type Say = Box<dyn FnOnce(Fault) + Send>;

/// Said once, by whoever knows first; not after the recorder was let go.
struct Ended(Mutex<Option<Say>>);

impl Ended {
    fn take(&self) -> Option<Say> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    fn say(&self, fault: Fault) {
        if let Some(ended) = self.take() {
            ended(fault);
        }
    }
}

impl Recorder {
    /// `mic` is a [`Device::id`](crate::proto::Device::id); None: Windows'
    /// default microphone. `take` gets the sound in pieces, 48 kHz mono, and
    /// `ended` hears why it stopped by itself. Neither runs on the caller's
    /// thread.
    pub fn start(
        mic: Option<&str>,
        take: impl FnMut(&[f32]) + Send + 'static,
        ended: impl FnOnce(Fault) + Send + 'static,
    ) -> Recorder {
        let ended = Arc::new(Ended(Mutex::new(Some(Box::new(ended)))));
        let (opens, opened) = channel();
        let (mic, theirs) = (mic.map(str::to_string), Arc::clone(&ended));
        let worker = Worker::start("hushmic-recorder", move |sign| {
            if let Err(fault) = record(sign, mic.as_deref(), take, opens, &theirs) {
                theirs.say(fault);
            }
        });
        let (watched, theirs) = (worker.clone(), Arc::clone(&ended));
        let watch = move || match watched {
            Ok(worker) => {
                if opened.recv_timeout(OPEN) == Err(RecvTimeoutError::Timeout) {
                    worker.give_up();
                    let detail = "its driver does not answer".into();
                    theirs.say(Fault::MicFailed { detail });
                }
            }
            Err(e) => theirs.say(mic_fault(&e)),
        };
        let name = "hushmic-recorder-opens".to_string();
        let watches = std::thread::Builder::new().name(name).spawn(watch);
        if let (Err(e), Err(_)) = (&worker, watches) {
            ended.say(mic_fault(e)); // there is no other thread to say it
        }
        Recorder {
            worker: worker.ok(),
            ended,
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.ended.take();
        if let Some(worker) = &self.worker {
            worker.stop();
        }
    }
}

/// `opens` goes when the microphone has brought sound. The end of a stream
/// is said before it is let go of: with a driver that hangs, that may never
/// come to an end.
fn record(
    sign: &Sign,
    mic: Option<&str>,
    take: impl FnMut(&[f32]),
    opens: Sender<()>,
    ended: &Ended,
) -> Result<(), Fault> {
    let failed = |e: Error| mic_fault(&e);
    let _com = Com::enter().map_err(failed)?;
    let id = mic.map_or_else(default, |id| Ok(id.into()));
    let mic = id.and_then(|id| devices::endpoint(&id)).map_err(failed)?;
    // With some drivers such a microphone opens all the same, and is silent.
    let denied = privacy::denied().is_some();
    let mut stream = Capture::open(&mic, true).map_err(failed)?;
    if sign.is_stop() {
        return Ok(());
    }
    if let Err(fault) = listen(sign, &mut stream, denied, take, opens) {
        ended.say(fault);
    }
    Ok(())
}

fn listen(
    sign: &Sign,
    stream: &mut Capture,
    denied: bool,
    mut take: impl FnMut(&[f32]),
    opens: Sender<()>,
) -> Result<(), Fault> {
    let failed = |e: Error| mic_fault(&e);
    stream.start().map_err(failed)?;
    let mut opens = Some(opens);
    let started = Instant::now();
    let (mut last, mut quiet) = (started, Quiet::default());
    let silence = [0.0; 480];
    loop {
        if sign.wait_for(stream.came(), LOOK) == Woken::Stop {
            return Ok(());
        }
        let came = stream.read(|p| {
            quiet.see(&p);
            match p.sound {
                Some(sound) => take(sound),
                None => (0..p.frames)
                    .step_by(silence.len())
                    .for_each(|at| take(&silence[..silence.len().min(p.frames - at)])),
            }
        });
        if came.map_err(failed)? == 0 {
            if last.elapsed() > if opens.is_none() { DEAD } else { FIRST } {
                return Err(failed(Error {
                    call: "the microphone",
                    code: LATE,
                }));
            }
            continue;
        }
        last = Instant::now();
        opens = None;
        if denied && !quiet.sound && started.elapsed() > QUIET_IF_DENIED {
            return Err(Fault::MicDenied);
        }
        if quiet.is_denied() {
            return Err(Fault::MicDenied);
        }
    }
}

/// Windows' default microphone, also when that is HushMic's own: which then
/// counts as gone.
fn default() -> Result<String, Error> {
    // SAFETY: plain calls on live objects; the string is ours to free.
    unsafe {
        let mic = enumerator()?
            .GetDefaultAudioEndpoint(eCapture, eConsole)
            .at("IMMDeviceEnumerator::GetDefaultAudioEndpoint")?;
        mic.GetId().at("IMMDevice::GetId").map(|id| given_text(id))
    }
}

#[cfg(test)]
mod tests {
    use super::super::worker::tests::alone;
    use super::*;

    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn a_microphone_that_is_not_there() {
        let _alone = alone();
        let (tell, told) = channel();
        let recorder = Recorder::start(
            Some("{0.0.1.00000000}.{no-such-device}"),
            |_| panic!("sound"),
            move |fault| tell.send(fault).unwrap(),
        );
        assert_eq!(told.recv_timeout(LONG), Ok(Fault::MicGone));
        drop(recorder);
        assert!(told.recv_timeout(LONG).is_err(), "said once");
    }

    #[test]
    fn let_go_it_says_nothing_any_more() {
        let (tell, told) = channel();
        let say = move |fault| tell.send(fault).unwrap();
        let ended = Arc::new(Ended(Mutex::new(Some(Box::new(say)))));
        drop(Recorder {
            worker: None,
            ended: Arc::clone(&ended),
        });
        ended.say(Fault::MicGone);
        assert!(told.try_recv().is_err());
    }
}
