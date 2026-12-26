// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Who records a microphone, and who plays into an output.

use super::com::{given_text, stay, At, Com, Event};
use super::devices::{self, GONE};
use super::notices::Notices;
use super::programs::Programs;
use super::services::{self, Services};
use super::Error;
use crate::users::{watch, Computer, Whose};
use std::collections::{BTreeMap, HashMap};
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use windows::core::{implement, Interface, Ref, Result as Answer, BOOL, GUID, PCWSTR};
use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::Audio::{
    eAll, AudioSessionDisconnectReason, AudioSessionState, AudioSessionStateActive,
    AudioSessionStateExpired, IAudioSessionControl, IAudioSessionControl2, IAudioSessionEnumerator,
    IAudioSessionEvents, IAudioSessionEvents_Impl, IAudioSessionManager2,
    IAudioSessionNotification, IAudioSessionNotification_Impl, IMMDevice, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::CLSCTX_ALL;

pub use crate::users::Users;

/// Watches one device: `tell` hears who uses it now, and again on every
/// change ([`crate::users`]). HushMic's own processes are told apart
/// (`ours`), not left out. Letting it go ends it without waiting: no new
/// call of `tell` begins then, one under way goes on to its end.
///
/// One for each device is enough: with four threads that ask about the same
/// sessions at the same moment, Windows lost about 1 KB with every look
/// (build 26200); with one it loses nothing.
pub struct Sessions(Arc<Signal>);

struct Signal {
    /// Something may have changed.
    wake: Arc<Event>,
    ended: AtomicBool,
}

impl Sessions {
    /// `endpoint` is the id WASAPI opens (`{0.0.1.00000000}.{…}`). `tell`
    /// runs on the watch's own thread. A device that goes away has no users,
    /// and is watched again when it is back.
    pub fn watch(
        endpoint: &str,
        tell: impl FnMut(Users) + Send + 'static,
    ) -> Result<Sessions, Error> {
        let signal = Arc::new(Signal {
            wake: Arc::new(Event::new()?),
            ended: AtomicBool::new(false),
        });
        let (theirs, endpoint) = (signal.clone(), endpoint.to_string());
        std::thread::Builder::new()
            .name("hushmic-sessions".into())
            .spawn(move || follow(&theirs, &endpoint, tell))
            .map_err(|e| Error {
                call: "CreateThread",
                code: windows::core::Error::from(e).code().0,
            })?;
        Ok(Sessions(signal))
    }
}

impl Drop for Sessions {
    fn drop(&mut self) {
        self.0.ended.store(true, Ordering::Release);
        self.0.wake.set();
    }
}

fn follow(signal: &Signal, endpoint: &str, tell: impl FnMut(Users)) {
    // Also when it fails: each look says so.
    let _com = Com::enter();
    let _services = Services::watch(&signal.wake);
    watch(&mut Here {
        signal,
        endpoint,
        place: None,
        notices: None,
        programs: Programs::default(),
        tell,
    });
}

/// This computer, for [`watch`].
struct Here<'a, T> {
    signal: &'a Signal,
    endpoint: &'a str,
    place: Option<Place>,
    notices: Option<Notices>,
    programs: Programs,
    tell: T,
}

impl<T> Here<'_, T> {
    fn users(&mut self) -> Result<Users, Error> {
        let place = self.place.as_mut();
        if let Some(users) = place.and_then(|p| p.look(&mut self.programs).ok()) {
            return Ok(users);
        }
        // What was asked before the device or the service went away is not
        // worth anything after it came back. And first ask to be told, then
        // look: so nothing falls in between.
        self.place = None;
        self.notices = None;
        self.notices = Notices::ask(&self.signal.wake).ok();
        let mut new = Place::open(self.endpoint, &self.signal.wake)?;
        let users = new.look(&mut self.programs)?;
        self.place = Some(new);
        Ok(users)
    }
}

impl<T: FnMut(Users)> Computer for Here<'_, T> {
    fn look(&mut self) -> Option<Users> {
        self.users().ok()
    }

    fn tell(&mut self, users: Users) {
        (self.tell)(users);
    }

    fn ended(&mut self) -> bool {
        self.signal.ended.load(Ordering::Acquire)
    }

    fn wait(&mut self, time: Duration) {
        self.signal.wake.wait(Some(time));
    }
}

/// The session manager of each device that was ever watched. The next watch
/// uses it again, also after the device was away; only the end of the sound
/// service wears it out.
///
/// None is ever let go of. When the last hold on one ends just while Windows
/// tells it something (a session, a device that comes or goes), Windows' own
/// code (AudioSes.dll, seen in build 26200) waits for itself for ever. No
/// notice about devices comes to this process after that, and whoever takes
/// back his wish for them hangs too.
static KEPT: Mutex<BTreeMap<String, Kept>> = Mutex::new(BTreeMap::new());

struct Kept(ManuallyDrop<IAudioSessionManager2>);

// SAFETY: it lives in the apartment that all threads share, which `stay`
// keeps up, and each of them may call it.
unsafe impl Send for Kept {}

fn kept() -> MutexGuard<'static, BTreeMap<String, Kept>> {
    KEPT.lock().unwrap_or_else(PoisonError::into_inner)
}

fn manager(endpoint: &str, device: &IMMDevice) -> Result<IAudioSessionManager2, Error> {
    if let Some(Kept(manager)) = kept().get(endpoint) {
        return Ok((**manager).clone());
    }
    stay()?;
    // SAFETY: a plain call on a live object.
    let manager: IAudioSessionManager2 = unsafe { device.Activate(CLSCTX_ALL, None) }
        .at("IMMDevice::Activate(IAudioSessionManager2)")?;
    let keep = Kept(ManuallyDrop::new(manager.clone()));
    kept().insert(endpoint.into(), keep);
    Ok(manager)
}

/// One that does not answer is not used again.
fn worn(endpoint: &str, manager: &IAudioSessionManager2) {
    let mut kept = kept();
    if kept.get(endpoint).is_some_and(|k| *k.0 == *manager) {
        kept.remove(endpoint);
    }
}

/// The sessions of one device, and Windows' promises to tell about them.
struct Place {
    endpoint: String,
    device: IMMDevice,
    manager: IAudioSessionManager2,
    created: IAudioSessionNotification,
    known: HashMap<String, Session>,
    wake: Arc<Event>,
    /// Windows' own sound process.
    windows: Option<u32>,
}

impl Place {
    fn open(endpoint: &str, wake: &Arc<Event>) -> Result<Place, Error> {
        let device = devices::listed(endpoint, eAll)?;
        let manager = manager(endpoint, &device)?;
        let created = Created(wake.clone()).into();
        // SAFETY: both live until `drop` has taken it back.
        unsafe { manager.RegisterSessionNotification(&created) }
            .at("IAudioSessionManager2::RegisterSessionNotification")
            .inspect_err(|_| worn(endpoint, &manager))?;
        Ok(Place {
            endpoint: endpoint.into(),
            device,
            manager,
            created,
            known: HashMap::new(),
            wake: wake.clone(),
            windows: services::sound_process().ok(),
        })
    }

    fn list(&self) -> Result<(IAudioSessionEnumerator, i32), Error> {
        // SAFETY: plain calls on live objects.
        unsafe {
            let list = self
                .manager
                .GetSessionEnumerator()
                .at("IAudioSessionManager2::GetSessionEnumerator")?;
            // Windows tells about new sessions only after this was asked.
            let count = list.GetCount().at("IAudioSessionEnumerator::GetCount")?;
            Ok((list, count))
        }
    }

    fn look(&mut self, programs: &mut Programs) -> Result<Users, Error> {
        // A manager answers also while its device is away.
        is_there(&self.device)?;
        let (list, count) = self
            .list()
            .inspect_err(|_| worn(&self.endpoint, &self.manager))?;
        let mut users = Vec::new();
        let (mut there, mut pids) = (Vec::new(), Vec::new());
        for i in 0..count {
            // One that ends while it is asked is none.
            // SAFETY: as above.
            let session = unsafe { list.GetSession(i) }.and_then(|s| s.cast());
            let Ok(session) = session else { continue };
            let Some((name, pid)) = self.ask(&session) else {
                continue;
            };
            there.push(name);
            let Some(pid) = pid else { continue };
            pids.push(pid);
            users.extend(programs.who(pid, &there[there.len() - 1]));
        }
        self.known.retain(|name, _| there.contains(name));
        programs.keep(&pids);
        Ok(Users::of(users))
    }

    /// The session's identifier, and whose process it is while its sound
    /// runs. None for Windows' own sessions.
    fn ask(&mut self, session: &IAudioSessionControl2) -> Option<(String, Option<u32>)> {
        // SAFETY: plain calls on a live object; the string is ours to free.
        unsafe {
            let system = session.IsSystemSoundsSession() == S_OK;
            let pid = session.GetProcessId().ok()?;
            let whose = Whose::of(system, pid, self.windows, std::process::id());
            if whose == Whose::Windows {
                return None;
            }
            let name = session.GetSessionInstanceIdentifier().ok()?;
            let name = given_text(name);
            // A program that opens the device again gets a new session with
            // the old one's identifier. And first ask to be told, then see
            // how it stands. Never of this process itself: whatever it opens
            // would leave more and more behind in Windows until it ends (event
            // registrations, 1.6 GB of the kernel's memory after 1,500
            // streams), and then it takes minutes to end.
            let follow = whose != Whose::Mine;
            if follow && !self.known.get(&name).is_some_and(Session::lives) {
                if let Ok(s) = Session::follow(session.clone(), &self.wake) {
                    self.known.insert(name.clone(), s);
                }
            }
            let runs = session.GetState().ok()? == AudioSessionStateActive;
            Some((name, runs.then_some(pid)))
        }
    }
}

fn is_there(device: &IMMDevice) -> Result<(), Error> {
    // SAFETY: a plain call.
    match unsafe { device.GetState() }.at("IMMDevice::GetState")? {
        DEVICE_STATE_ACTIVE => Ok(()),
        _ => Err(Error {
            call: "IMMDevice::GetState",
            code: GONE,
        }),
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        // SAFETY: the counterpart of the call in `open`.
        let _ = unsafe { self.manager.UnregisterSessionNotification(&self.created) };
    }
}

/// One session, which tells when its sound starts and stops.
struct Session {
    session: IAudioSessionControl2,
    to: IAudioSessionEvents,
}

impl Session {
    fn follow(session: IAudioSessionControl2, wake: &Arc<Event>) -> Result<Session, Error> {
        let to = Changed(wake.clone()).into();
        // SAFETY: both live until `drop` has taken it back.
        unsafe { session.RegisterAudioSessionNotification(&to) }
            .at("IAudioSessionControl::RegisterAudioSessionNotification")?;
        Ok(Session { session, to })
    }

    /// Its program still has a stream there.
    fn lives(&self) -> bool {
        // SAFETY: a plain call on a live object.
        unsafe { self.session.GetState() }.is_ok_and(|s| s != AudioSessionStateExpired)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: the counterpart of the call in `follow`.
        let _ = unsafe { self.session.UnregisterAudioSessionNotification(&self.to) };
    }
}

// Both are called on threads of the system's, which must not be held up:
// they only say that something happened.

#[implement(IAudioSessionNotification)]
struct Created(Arc<Event>);

#[allow(non_snake_case)]
impl IAudioSessionNotification_Impl for Created_Impl {
    fn OnSessionCreated(&self, _: Ref<IAudioSessionControl>) -> Answer<()> {
        self.0.set();
        Ok(())
    }
}

#[implement(IAudioSessionEvents)]
struct Changed(Arc<Event>);

#[allow(non_snake_case)]
impl IAudioSessionEvents_Impl for Changed_Impl {
    fn OnStateChanged(&self, _: AudioSessionState) -> Answer<()> {
        self.0.set();
        Ok(())
    }

    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Answer<()> {
        self.0.set();
        Ok(())
    }

    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Answer<()> {
        Ok(())
    }

    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Answer<()> {
        Ok(())
    }

    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> Answer<()> {
        Ok(())
    }

    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Answer<()> {
        Ok(())
    }

    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Answer<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::com::{enumerator, Given};
    use super::*;
    use crate::ends::{kind, End, Kind, State};
    use std::io::{BufRead, BufReader, Write};
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::mpsc::channel;
    use std::time::Instant;
    use windows::Win32::Media::Audio::{
        IAudioClient, AUDCLNT_SHAREMODE_SHARED, DEVICE_STATE, DEVICE_STATEMASK_ALL,
    };
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    const LONG: Duration = Duration::from_secs(20);

    /// A device nobody has (and none at all) is one nobody uses.
    #[test]
    fn a_device_that_is_not_there_has_no_users() {
        let (tx, rx) = channel();
        let tell = move |u| tx.send(u).unwrap();
        let watch = Sessions::watch("{0.0.1.00000000}.{no-such-device}", tell).unwrap();
        let first = rx.recv_timeout(LONG).unwrap();
        assert_eq!(first, Users::default());
        drop(watch);
        // The thread ends, and with it the sender.
        assert!(rx.recv_timeout(LONG).is_err());
    }

    /// Letting go waits for nobody: here `tell` is what does not come back.
    #[test]
    fn a_watch_is_let_go_at_once() {
        let (begun, begins) = channel();
        let (go, wait) = channel::<()>();
        let tell = move |_| {
            begun.send(()).unwrap();
            let _ = wait.recv();
        };
        let watch = Sessions::watch("{0.0.1.00000000}.{no-such-device}", tell).unwrap();
        begins.recv_timeout(LONG).unwrap();
        drop(watch);
        go.send(()).unwrap();
    }

    #[test]
    fn a_device_keeps_its_manager_until_that_fails() {
        let _com = Com::enter().unwrap();
        let wake = Arc::new(Event::new().unwrap());
        for end in devices::facts().ends {
            // Those that are away now, or go away meanwhile, have none.
            let open = || Place::open(&end.id, &wake).ok().map(|p| p.manager.clone());
            let (Some(first), Some(again)) = (open(), open()) else {
                continue;
            };
            assert!(first == again, "{}", end.name);
            worn(&end.id, &first);
            assert!(open().is_none_or(|new| new != first), "{}", end.name);
        }
    }

    /// The real devices of this computer. All of them refuse while the sound
    /// service is stopped, so then there are none.
    fn ends() -> Vec<End> {
        let facts = devices::facts();
        let there = |e: &End| facts.service && e.state == State::Active;
        facts.ends.into_iter().filter(there).collect()
    }

    /// Whoever uses them just now. One that comes or goes may be listed and
    /// yet refuse; Windows tells about it then.
    #[test]
    fn every_device_can_be_watched() {
        let _com = Com::enter().unwrap();
        let (wake, moved) = (Event::new().unwrap(), Event::new().unwrap());
        let (wake, moved) = (Arc::new(wake), Arc::new(moved));
        let _notices = Notices::ask(&moved).unwrap();
        for end in ends() {
            let look = |mut p: Place| p.look(&mut Programs::default());
            while let Err(e) = Place::open(&end.id, &wake).and_then(look) {
                let told = moved.wait(Some(LONG));
                assert!(told, "{}: {e}", end.name);
                if !ends().contains(&end) {
                    break;
                }
            }
        }
    }

    /// A manager goes on answering for a device that went away.
    #[test]
    fn a_device_that_went_away_has_no_users() {
        let _com = Com::enter().unwrap();
        let wake = Arc::new(Event::new().unwrap());
        let all = DEVICE_STATE(DEVICE_STATEMASK_ALL);
        let all = devices::list(&enumerator().unwrap(), eAll, all).unwrap();
        let away = all.iter().find(|d| is_there(d).is_err());
        let one = |e: End| {
            let mut place = Place::open(&e.id, &wake).ok()?;
            place.look(&mut Programs::default()).ok().map(|_| place)
        };
        let place = ends().into_iter().find_map(one);
        let (Some(away), Some(mut place)) = (away, place) else {
            return;
        };
        place.device = away.clone();
        match place.look(&mut Programs::default()) {
            Err(e) => assert_eq!(e.code, GONE),
            Ok(_) => assert!(is_there(away).is_ok(), "it came back"),
        }
    }

    const DEVICE: &str = "HUSHMIC_TEST_DEVICE";

    /// Opens a microphone, and records while it is told to.
    #[test]
    #[ignore = "the next one starts it"]
    fn one_that_records() {
        let _com = Com::enter().unwrap();
        let device = devices::endpoint(&std::env::var(DEVICE).unwrap()).unwrap();
        // SAFETY: plain calls on live objects, with the format Windows gave.
        let open = || unsafe {
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = client.GetMixFormat()?;
            let _own = Given::new(format);
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 2_000_000, 0, format, None)?;
            Ok::<_, windows::core::Error>(client)
        };
        // Another test may just have switched it off for this program.
        let begin = Instant::now();
        let client = loop {
            match open() {
                Ok(client) => break client,
                Err(e) if begin.elapsed() > LONG => panic!("{e}"),
                Err(_) => std::thread::sleep(Duration::from_millis(200)),
            }
        };
        println!("done");
        for word in std::io::stdin().lines() {
            // SAFETY: as above.
            match word.unwrap().as_str() {
                "start" => unsafe { client.Start() },
                _ => unsafe { client.Stop() },
            }
            .unwrap();
            println!("done");
        }
    }

    /// With another program, for the sessions of this one are not followed.
    /// Whatever else happens on this computer wakes the watch too.
    #[test]
    fn a_program_is_a_user_while_it_records() {
        let _com = Com::enter().unwrap();
        let real = |e: &End| matches!(kind(e), Kind::Microphone | Kind::Other);
        let all = ends().into_iter().filter(|e| e.records && real(e));
        // One that nobody pulls out meanwhile, if there is one.
        let plugs = |e: &End| e.line.iter().any(|d| d.instance.starts_with("USB\\"));
        let Some(id) = all.min_by_key(plugs).map(|e| e.id) else {
            return;
        };
        let wake = Arc::new(Event::new().unwrap());
        let (mut place, mut programs) = (Place::open(&id, &wake).unwrap(), Programs::default());
        // Windows tells about new sessions from here on.
        place.look(&mut programs).unwrap();
        while wake.wait(Some(Duration::from_millis(100))) {}

        let name = "win::sessions::tests::one_that_records";
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([name, "--exact", "--ignored", "--nocapture"])
            .env(DEVICE, &id)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .unwrap();
        let pid = child.id();
        let mut words = child.stdin.take().unwrap();
        // (The test harness writes there, too.)
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut done = || lines.any(|l| l.unwrap().ends_with("done"));
        let mut records = || {
            let users = place.look(&mut programs).unwrap();
            users.others.iter().any(|u| u.pid == pid)
        };
        assert!(done());
        assert!(wake.wait(Some(LONG)), "a new session is told");
        assert!(!records(), "it only waits");
        for word in ["start", "stop", "start", "stop"] {
            while wake.wait(Some(Duration::from_millis(100))) {}
            writeln!(words, "{word}").unwrap();
            assert!(done());
            assert!(wake.wait(Some(LONG)), "{word} is told");
            while records() != (word == "start") {
                assert!(wake.wait(Some(LONG)), "{word} is seen");
            }
        }
        drop(words);
        assert!(child.wait().unwrap().success());
    }
}
