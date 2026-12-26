// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The device on Windows: plugged in through usbip-win2, alive as long as
//! the value.

mod effects;
mod endpoint;
pub(crate) mod host;
mod peer;
mod serve;
pub(crate) mod setup;
pub(crate) mod sys;
pub(crate) mod tree;

use crate::device::Device;
use crate::driver::{self, State};
use crate::layout::{self, Location, Row};
use crate::session::{admit, Counts, Question, Session};
use crate::{Error, Identity, Source};
use endpoint::Endpoint;
use host::Host;
use serve::Serving;
use std::io::{self, ErrorKind};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tree::Node;

/// Where the driver finds the device. A few fixed ports, so that a later
/// start knows what an earlier one left behind; below the range Windows
/// gives to outgoing connections.
const PORTS: std::ops::Range<u16> = 48740..48756;
/// See [`door`]. Nobody answers there.
const DOOR: u16 = 48739;
/// How many devices of one name there can be at once.
const PLACES: u32 = 4;
/// What HushMic's bus ids start with: with it a line in the driver's list is
/// HushMic's. The serial number follows.
const BUS: &str = "hushmic/";

const DOOR_WAIT: Duration = Duration::from_secs(4);
/// The longest that one is busy plugging in, with the [`door`] in its hand.
const PLUGS: Duration = Duration::from_secs(30);
const SETTLE: Duration = Duration::from_secs(2);

/// The driver has to come and ask for the device within this time.
const ATTACH: Duration = Duration::from_secs(10);
/// Windows asks a device that was plugged in what it is within milliseconds.
const TALK: Duration = Duration::from_secs(5);
/// Until the microphone is listed. A quarter of a second; the very first
/// time Windows looks for a driver, which it can also do on the internet.
const LIST: Duration = Duration::from_secs(30);
/// How often one that is not listed yet is asked for among those that are
/// switched off.
const OFF: Duration = Duration::from_millis(500);
/// Until a device that was unplugged is gone from Windows' tree.
const GONE: Duration = Duration::from_secs(5);

/// See [`crate`].
pub struct Mic {
    serving: Option<Serving>,
    /// Its line in the driver's list.
    row: Row,
    /// The device in Windows' tree.
    instance: String,
    endpoint: Endpoint,
    /// Since when it is not there.
    missing: Mutex<Option<Instant>>,
}

/// An open controller of the release HushMic speaks to.
fn open() -> Result<Host, Error> {
    let look = || match driver::look() {
        (State::Yes(_), Some(host)) => Ok(host),
        (State::Old(v) | State::New(v), _) => Err(Error::Version(v)),
        (State::Restart, _) => Err(Error::Restart),
        _ => Err(Error::NoDriver),
    };
    // While its driver is set up or taken away, a controller is for a moment
    // as one that waits for a restart.
    let settled = || Some(look()).filter(|r| !matches!(r, Err(Error::Restart)));
    until(SETTLE, settled).unwrap_or(Err(Error::Restart))
}

/// Waits until `done` has an answer, looking every 10 ms.
fn until<T>(limit: Duration, mut done: impl FnMut() -> Option<T>) -> Option<T> {
    let start = Instant::now();
    loop {
        if let Some(t) = done() {
            return Some(t);
        }
        if start.elapsed() > limit {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn late(what: &str) -> Error {
    io::Error::new(ErrorKind::TimedOut, what).into()
}

/// While the value lives, no other HushMic plugs in: two users' look for a
/// place one after the other (when the computer wakes up, both come at the
/// same moment), and the driver does not go from under one that plugs in.
/// None: after `limit` it is still taken, perhaps by another program.
fn door(limit: Duration) -> Option<TcpListener> {
    until(limit, || {
        TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, DOOR)).ok()
    })
}

/// Unplugs what a HushMic that was killed left behind, and says what the
/// others that run have plugged in.
fn others(host: &Host) -> io::Result<Vec<Location>> {
    let mut stay = Vec::new();
    for row in host.rows()? {
        let here = row.at.host == Ipv4Addr::LOCALHOST.to_string();
        let port = row.at.service.parse().unwrap_or(0);
        if !here || !row.at.bus_id.starts_with(BUS) {
            continue;
        }
        // The driver notices by itself when the other end is gone, but takes
        // its time to unplug.
        if peer::is_served(port) || host.plug_out(&row).is_err() {
            stay.push(row.at);
        }
    }
    Ok(stay)
}

/// The serial number for a device `who`: the first that no other has now.
fn place(who: &Identity, others: &[Location]) -> io::Result<String> {
    let free = |serial: &String| {
        let bus_id = format!("{BUS}{serial}");
        // One that was unplugged just now is still on its way out.
        let gone = || Node::find(&who.instance(serial)).is_none().then_some(());
        others.iter().all(|o| o.bus_id != bus_id) && until(GONE, gone).is_some()
    };
    (1..=PLACES)
        .map(|nth| who.serial(nth))
        .find(free)
        .ok_or_else(|| {
            let text = format!("{PLACES} microphones called {} are there already", who.name);
            io::Error::new(ErrorKind::AlreadyExists, text)
        })
}

/// Takes a free port for the device `bus_id`.
fn listen(host: &Host, bus_id: &str, others: &[Location]) -> io::Result<(TcpListener, Location)> {
    let mut free = None;
    for port in PORTS {
        let at = Location {
            bus_id: bus_id.into(),
            service: port.to_string(),
            host: Ipv4Addr::LOCALHOST.to_string(),
        };
        if others.iter().any(|o| o.service == at.service) {
            continue;
        }
        let Ok(l) = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)) else {
            continue;
        };
        // A device whose program ended is something the driver tries to get
        // back for hours. This one is plugged in anew, so it can stop.
        host.stop_attempts(&at)?;
        free.get_or_insert((l, at));
    }
    free.ok_or_else(|| {
        let text = format!("the ports {} to {} are taken", PORTS.start, PORTS.end - 1);
        io::Error::new(ErrorKind::AddrInUse, text)
    })
}

/// Lets the driver attach the device that waits at `listener`, and only the
/// driver. The connection, and the device's line in the driver's list.
fn attach(
    host: &Host,
    listener: TcpListener,
    at: Location,
    device: &[u8; 18],
) -> io::Result<(TcpStream, Row)> {
    listener.set_nonblocking(true)?;
    let refused = |e: io::Error| {
        let text = format!("usbip-win2 did not attach the device: {}", host::said(&e));
        io::Error::new(e.kind(), text)
    };
    let mut asked = host.plug_in(&at).map_err(refused)?;
    let start = Instant::now();
    let mut line = None;
    loop {
        // The driver answers once it has the device, or has given up.
        if let Some(r) = asked.answer(Duration::from_millis(1)) {
            let b = r.map_err(refused)?;
            let port = if b.len() < layout::PLUGGED {
                0
            } else {
                layout::plugged(&b)
            };
            return match line {
                Some(line) if port > 0 => Ok((line, Row { port, at })),
                _ => Err(refused(ErrorKind::InvalidData.into())),
            };
        }
        if start.elapsed() > ATTACH {
            return Err(asked.give_up());
        }
        if line.is_some() {
            continue;
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                if !peer::is_kernel(&stream) {
                    continue;
                }
                stream.set_nonblocking(false)?;
                stream.set_read_timeout(Some(ATTACH))?;
                stream.set_write_timeout(Some(ATTACH))?;
                if admit(&mut stream, &at.bus_id, device)? {
                    line = Some(stream);
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {}
            Err(e) => return Err(e),
        }
    }
}

impl Mic {
    /// Plugs in HushMic's microphone. Returns when Windows lists it, mostly
    /// after a quarter of a second, or with why it does not. That can take
    /// more than a minute when several things are slow at once.
    ///
    /// One that the user switched off in Windows' sound settings is there as
    /// well, and nobody can record it: they show it only while it is plugged
    /// in, and there the user switches it on.
    pub fn plug(source: Box<dyn Source>) -> Result<Mic, Error> {
        let mic = Mic::plug_as(&Identity::default(), source)?;
        // It works without, only less well.
        let _ = effects::off_at_first(&mic.endpoint.id);
        Ok(mic)
    }

    /// Plugs in a microphone of another name, and leaves Windows' effects on
    /// it as they are.
    pub fn plug_as(who: &Identity, source: Box<dyn Source>) -> Result<Mic, Error> {
        // The door first, and both no longer than needed: while anybody has
        // the controller open, Windows cannot take it away.
        let door = door(DOOR_WAIT);
        // Also without the door: usbip-win2 0.9.8.1 can take Windows down
        // with it when its controller goes while a device comes or goes.
        if setup::runs() {
            return Err(Error::NoDriver);
        }
        let host = open()?;
        let others = others(&host)?;
        let serial = place(who, &others)?;
        let session = Session::new(Device::new(&who.name, &serial, who.product));
        let (listener, at) = listen(&host, &format!("{BUS}{serial}"), &others)?;
        let (stream, row) = attach(&host, listener, at, session.descriptor())?;
        drop((host, door));
        let mut mic = Mic {
            serving: Some(Serving::start(stream, session, source)?),
            row,
            instance: who.instance(&serial),
            endpoint: Endpoint {
                id: String::new(),
                name: String::new(),
            },
            missing: Mutex::new(None),
        };
        // From here on a failure unplugs it: `mic` goes.
        mic.endpoint = mic.appear()?;
        Ok(mic)
    }

    /// Waits until Windows lists it.
    fn appear(&self) -> Result<Endpoint, Error> {
        let seen = &self.serving.as_ref().expect("plugged in").seen;
        let over = || seen.over.load(Relaxed);
        let talked = || (seen.asked.load(Relaxed) > 0 || over()).then_some(());
        if until(TALK, talked).is_none() {
            // Windows still has an older device at this port and does not
            // look at the new one. One stays behind when only its connection
            // was closed (`usbip detach --all=closeonly`): usbip-win2's own
            // setup has Windows do that at every shutdown, and a "Fast
            // Startup" brings back the devices of the day before.
            return Err(Error::Restart);
        }
        let start = Instant::now();
        let mut ask = OFF;
        let listed = || -> Option<Result<Endpoint, Error>> {
            if over() {
                let gone = io::Error::new(ErrorKind::ConnectionReset, "unplugged by the driver");
                return Some(Err(gone.into()));
            }
            let node = Node::find(&self.instance)?;
            if let Some(found) = endpoint::listed(node).transpose() {
                return Some(found.map_err(Error::from));
            }
            if start.elapsed() < ask {
                return None;
            }
            ask = start.elapsed() + OFF;
            endpoint::switched_off(node).map(Ok)
        };
        until(LIST, listed).unwrap_or_else(|| {
            let what = match Node::find(&self.instance).map(Node::runs) {
                None => "Windows did not take the device".to_string(),
                Some(Ok(())) => "Windows does not list the microphone".to_string(),
                Some(Err(p)) => format!("Windows did not start the device (problem {})", p.0),
            };
            Err(late(&what))
        })
    }

    /// What programs record: the id WASAPI opens, and the name they list.
    pub fn endpoint(&self) -> (&str, &str) {
        (&self.endpoint.id, &self.endpoint.name)
    }

    /// Still plugged in and answering. False: drop it and plug in anew.
    /// Takes well under a millisecond; to be asked every few seconds.
    pub fn alive(&self) -> bool {
        // The driver closes the connection when the device is unplugged,
        // whoever did that.
        let over = |s: &Serving| s.seen.over.load(Relaxed);
        if self.serving.as_ref().is_none_or(over) {
            return false;
        }
        let mut missing = self.missing.lock().unwrap_or_else(|e| e.into_inner());
        if Node::find(&self.instance).is_some_and(|n| n.runs().is_ok()) {
            *missing = None;
            return true;
        }
        // Windows takes a device away and brings it back by itself when the
        // computer wakes up.
        missing.get_or_insert_with(Instant::now).elapsed() < GONE
    }

    /// Switches Windows' own effects on this microphone on or off: on every
    /// microphone but HushMic's they are on until the user chooses
    /// otherwise. True: they were not as wanted. Such a change ends every
    /// stream of this microphone, and mostly the next one that is opened,
    /// too.
    pub fn set_effects(&self, on: bool) -> io::Result<bool> {
        effects::set(&self.endpoint.id, on)
    }

    /// Unplugs it and leaves it as if it were new to Windows: nobody chose
    /// yet how its effects are to be. For tests of the very first time.
    pub fn unplug_as_new(mut self) -> io::Result<()> {
        self.end();
        effects::forget(&self.endpoint.id)
    }

    /// What it went through so far.
    pub fn counts(&self) -> Counts {
        let Some(s) = &self.serving else {
            return Counts::default();
        };
        s.seen.counts()
    }

    /// Runs the device's clock this much too fast, in parts per million, as
    /// a real microphone's own crystal does. For tests.
    pub fn set_drift(&self, ppm: i32) {
        if let Some(s) = &self.serving {
            s.seen.ppm.store(ppm, Relaxed);
        }
    }

    /// Unplugs it and says what Windows asked it. For tests; otherwise just
    /// drop it.
    pub fn unplug(mut self) -> Vec<Question> {
        self.end()
    }

    fn end(&mut self) -> Vec<Question> {
        let Some(serving) = self.serving.take() else {
            return Vec::new();
        };
        // First the driver, then the connection: when the connection ends
        // first, the driver tries to get the device back.
        let _ = self.unhook();
        serving.stop().unwrap_or_default()
    }

    fn unhook(&self) -> Result<(), Error> {
        let host = open()?;
        // The port may belong to another device by now.
        if host.rows()?.contains(&self.row) {
            host.plug_out(&self.row)?;
        }
        // Where the connection ended first, it tries already.
        Ok(host.stop_attempts(&self.row.at)?)
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.end();
    }
}
