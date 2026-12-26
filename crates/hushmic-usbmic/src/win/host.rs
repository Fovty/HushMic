// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! usbip-win2's virtual host controller: plug a device in, out, list them.
//! Every user may do that. Every call has a time limit: the driver works
//! off attaching and detaching one after the other, so another program's
//! attach that hangs holds up ours.
//!
//! The way a request is given up follows airhand-dock (`usbip_win2/vhci.rs`,
//! MIT License, Copyright (c) 2026 sqlpxc).

use super::sys::{self, failed, text, wide, Handle};
use super::tree::Node;
use crate::layout::{self, Location, Row};
use std::io;
use std::time::Duration;
use windows::core::{GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW,
    CM_Get_Device_Interface_PropertyW, CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CR_BUFFER_SMALL,
    CR_SUCCESS,
};
use windows::Win32::Devices::Properties::{
    DEVPKEY_Device_InstanceId, DEVPROPTYPE, DEVPROP_TYPE_STRING,
};
use windows::Win32::Foundation::{
    ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER, ERROR_INVALID_USER_BUFFER,
    ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::{CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED};

/// `GUID_DEVINTERFACE_USBIP_VHCI`.
const INTERFACE: GUID = GUID::from_u128(0xb4030c06_dc5f_4fcc_87eb_e5515a0935c0);

/// `CTL_CODE(FILE_DEVICE_UNKNOWN, n, METHOD_BUFFERED, read and write)`.
const fn code(n: u32) -> u32 {
    0x22 << 16 | 3 << 14 | n << 2
}
const PLUG_OUT: u32 = code(0x801);
const LIST: u32 = code(0x802);
const STOP_ATTEMPTS: u32 = code(0x805);
/// The attach that is tried once. (The other one, 0x800, goes on trying in
/// the driver.)
const PLUG_IN_ONCE: u32 = code(0x806);

/// For everything the driver answers at once.
const QUICK: Duration = Duration::from_secs(3);

/// Which driver answers at a controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speaks {
    /// [`layout::RELEASE`].
    Ours,
    Older,
    /// None of the releases known here: a newer one.
    Newer,
}

fn which(mut ask: impl FnMut(u32, Vec<u8>, usize) -> io::Result<Vec<u8>>) -> io::Result<Speaks> {
    for row in layout::ROWS {
        match ask(LIST, layout::list(row), 4) {
            Err(e) if is_size(&e) => {}
            Err(e) => return Err(e),
            Ok(_) if row != layout::ROW => return Ok(Speaks::Older),
            Ok(_) => {
                // A later one has lines of this length too. It differs in
                // this request, which the driver refuses for its missing
                // texts once the size is right.
                let half = Location {
                    bus_id: String::new(),
                    service: String::new(),
                    host: "127.0.0.1".into(),
                };
                let request = layout::stop_attempts(&half);
                let len = request.len();
                return match ask(STOP_ATTEMPTS, request, len) {
                    Err(e) if is(&e, ERROR_INVALID_PARAMETER.0) => Ok(Speaks::Ours),
                    Err(e) if !is_size(&e) => Err(e),
                    _ => Ok(Speaks::Newer),
                };
            }
        }
    }
    Ok(Speaks::Newer)
}

/// The controllers that are there and run: the paths to open them by. There
/// can be two when another program's setup came after ours.
pub fn controllers() -> Vec<Vec<u16>> {
    controllers_of("")
}

/// The path of the controller with this instance id, or of all if it is
/// empty.
pub fn controllers_of(id: &str) -> Vec<Vec<u16>> {
    let id = wide(id);
    let id = if id.len() > 1 {
        PCWSTR(id.as_ptr())
    } else {
        PCWSTR::null()
    };
    loop {
        let mut len = 0;
        // SAFETY: writes the one number.
        let r = unsafe {
            CM_Get_Device_Interface_List_SizeW(
                &mut len,
                &INTERFACE,
                id,
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            )
        };
        let mut list = vec![0; len as usize];
        if r != CR_SUCCESS || list.is_empty() {
            return Vec::new();
        }
        // SAFETY: writes into the buffer, whose length it is told.
        let r = unsafe {
            CM_Get_Device_Interface_ListW(
                &INTERFACE,
                id,
                &mut list,
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            )
        };
        match r {
            CR_SUCCESS => {
                return list
                    .split(|u| *u == 0)
                    .filter(|path| !path.is_empty())
                    .map(|path| [path, &[0]].concat())
                    .collect()
            }
            // One came between the two calls.
            CR_BUFFER_SMALL => {}
            _ => return Vec::new(),
        }
    }
}

/// The controller in Windows' tree that has this path.
pub fn node(path: &[u16]) -> Option<Node> {
    let (mut kind, mut id) = (DEVPROPTYPE::default(), [0u16; 256]);
    let mut size = size_of_val(&id) as u32;
    // SAFETY: a text with its end; writes at most `size` bytes.
    let r = unsafe {
        CM_Get_Device_Interface_PropertyW(
            PCWSTR(path.as_ptr()),
            &DEVPKEY_Device_InstanceId,
            &mut kind,
            Some(id.as_mut_ptr().cast()),
            &mut size,
            0,
        )
    };
    (r == CR_SUCCESS && kind == DEVPROP_TYPE_STRING).then(|| Node::find(&text(&id)))?
}

/// An open controller. Kept only for as long as it is used: the driver
/// cannot be removed or updated while anybody holds one.
pub struct Host(Handle);

impl Host {
    pub fn open(path: &[u16]) -> io::Result<Host> {
        // SAFETY: a text with its end.
        unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
        }
        .map(|h| Host(Handle(h)))
        .map_err(|e| failed("usbip-win2: CreateFile", e))
    }

    /// Asks which release this is, without an effect.
    pub fn speaks(&self) -> io::Result<Speaks> {
        which(|code, buf, given| self.ask(code, buf, given, QUICK))
    }

    /// The devices that hang on it, every program's.
    pub fn rows(&self) -> io::Result<Vec<Row>> {
        let list = layout::list(layout::ROW);
        Ok(layout::rows(&self.ask(LIST, list, 4, QUICK)?))
    }

    /// Starts to attach the device at `at`. The driver connects to it from
    /// another thread, asks for it, and then answers.
    pub fn plug_in(&self, at: &Location) -> io::Result<Asked<'_>> {
        let request = layout::plug_in(at);
        let len = request.len();
        self.start(PLUG_IN_ONCE, request, len)
    }

    /// Unplugs a device.
    pub fn plug_out(&self, row: &Row) -> io::Result<()> {
        assert!(row.port > 0, "every port of every program");
        let request = layout::plug_out(row.port);
        let len = request.len();
        // Behind an attach of another program that hangs, this one waits.
        match self.ask(PLUG_OUT, request, len, Duration::from_secs(5)) {
            // One whose program ended takes the driver up to 30 ms to unplug
            // by itself, and it says no in that time.
            Err(e) if self.rows()?.contains(row) => Err(e),
            _ => Ok(()),
        }
    }

    /// Ends the driver's attempts to get the device at `at` back.
    pub fn stop_attempts(&self, at: &Location) -> io::Result<()> {
        let request = layout::stop_attempts(at);
        let len = request.len();
        self.ask(STOP_ATTEMPTS, request, len, QUICK).map(drop)
    }

    fn ask(&self, code: u32, buf: Vec<u8>, given: usize, limit: Duration) -> io::Result<Vec<u8>> {
        let mut asked = self.start(code, buf, given)?;
        match asked.answer(limit) {
            Some(r) => r,
            None => Err(asked.give_up()),
        }
    }

    /// `given` bytes of `buf` are the request, and all of it is there for
    /// the answer.
    fn start(&self, code: u32, buf: Vec<u8>, given: usize) -> io::Result<Asked<'_>> {
        let event = sys::event()?;
        let mut state = Box::new(State {
            overlapped: OVERLAPPED {
                hEvent: event.0,
                ..OVERLAPPED::default()
            },
            buf,
            event,
        });
        let (data, len) = (state.buf.as_mut_ptr().cast(), state.buf.len() as u32);
        // SAFETY: the driver uses buffer and OVERLAPPED until the request is
        // done. Both are on the heap in `state`, which `Asked` only frees
        // then.
        let r = unsafe {
            DeviceIoControl(
                self.0 .0,
                code,
                Some(data),
                given as u32,
                Some(data),
                len,
                None,
                Some(&mut state.overlapped),
            )
        };
        match r {
            Err(e) if e.code() != ERROR_IO_PENDING.to_hresult() => Err(error(e)),
            _ => Ok(Asked {
                host: self,
                state: Some(state),
            }),
        }
    }
}

struct State {
    overlapped: OVERLAPPED,
    buf: Vec<u8>,
    /// Set when the request is done.
    event: Handle,
}

/// A request the driver works on.
pub struct Asked<'a> {
    host: &'a Host,
    /// None: done.
    state: Option<Box<State>>,
}

impl Asked<'_> {
    /// The answer, if it comes within `limit`.
    pub fn answer(&mut self, limit: Duration) -> Option<io::Result<Vec<u8>>> {
        let state = self.state.as_ref()?;
        let ms = limit.as_millis().min(u32::MAX as u128 - 1) as u32;
        match sys::wait(&[state.event.0], Some(ms)) {
            Ok(Some(_)) => {}
            Ok(None) => return None,
            Err(e) => return Some(Err(e)),
        }
        let state = self.state.take()?;
        let mut n = 0;
        // SAFETY: the request is done; this reads how it went.
        let r = unsafe { GetOverlappedResult(self.host.0 .0, &state.overlapped, &mut n, false) };
        let mut buf = state.buf;
        buf.truncate(n as usize);
        Some(r.map(|()| buf).map_err(error))
    }

    /// Takes the request back, and says so.
    pub fn give_up(&mut self) -> io::Error {
        let late = io::Error::new(
            io::ErrorKind::TimedOut,
            "usbip-win2: the driver does not answer",
        );
        if let Some(state) = &self.state {
            // SAFETY: this one request on an open handle.
            unsafe {
                let _ = CancelIoEx(self.host.0 .0, Some(&state.overlapped));
            }
            if self.answer(QUICK).is_none() {
                // The driver does not let go of it and may still write.
                std::mem::forget(self.state.take());
            }
        }
        late
    }
}

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        self.give_up();
    }
}

/// The driver's own errors, `messages.mc` in its sources.
const NO_FREE_PORT: u32 = 0xE100_0004;
const OTHER_SIZE: u32 = 0xE100_0005;

/// An error whose code [`is`] finds again.
fn error(e: windows::core::Error) -> io::Error {
    io::Error::from_raw_os_error(WIN32_ERROR::from_error(&e).map_or(e.code().0, |w| w.0 as i32))
}

fn is(e: &io::Error, code: u32) -> bool {
    e.raw_os_error() == Some(code as i32)
}

/// The driver's answer to a request of a length it does not know.
fn is_size(e: &io::Error) -> bool {
    let codes = [ERROR_INVALID_USER_BUFFER.0, ERROR_INSUFFICIENT_BUFFER.0];
    is(e, OTHER_SIZE) || codes.iter().any(|c| is(e, *c))
}

/// What the driver said. Windows has no words for the driver's own errors.
pub fn said(e: &io::Error) -> String {
    match e.raw_os_error().map(|c| c as u32) {
        Some(NO_FREE_PORT) => "no free port on its virtual hub".into(),
        Some(c) if c >> 28 == 0xE => format!("error {c:#x}"),
        _ => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A driver whose list has lines of `row` bytes and whose request to
    /// stop has `stop`.
    fn driver(row: usize, stop: usize) -> io::Result<Speaks> {
        which(|code, buf, given| {
            let size = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
            let no = |code: u32| Err(io::Error::from_raw_os_error(code as i32));
            match code {
                LIST if given == 4 && size == 4 + row => Ok(vec![0; 4]),
                LIST => no(OTHER_SIZE),
                STOP_ATTEMPTS if given == stop && size == stop => no(ERROR_INVALID_PARAMETER.0),
                STOP_ATTEMPTS => no(ERROR_INVALID_USER_BUFFER.0),
                _ => panic!("{code:#x} has an effect"),
            }
        })
    }

    #[test]
    fn the_release_is_told_by_the_lengths_it_takes() {
        assert_eq!(driver(1132, 1108).unwrap(), Speaks::Ours);
        assert_eq!(driver(1128, 1108).unwrap(), Speaks::Older);
        assert_eq!(driver(1108, 0).unwrap(), Speaks::Older);
        // Not made yet.
        assert_eq!(driver(1132, 1112).unwrap(), Speaks::Newer);
        assert_eq!(driver(1140, 1108).unwrap(), Speaks::Newer);
        let gone = which(|_, _, _| Err(io::Error::from_raw_os_error(1167)));
        assert_eq!(gone.unwrap_err().raw_os_error(), Some(1167));
    }

    /// Where the driver is installed, it is the release this was written
    /// for.
    #[test]
    fn the_driver_here_is_the_one_we_know() {
        for path in controllers() {
            let host = Host::open(&path).unwrap();
            assert_eq!(host.speaks().unwrap(), Speaks::Ours);
            host.rows().unwrap();
        }
    }

    #[test]
    fn the_drivers_own_errors_have_words() {
        let words = |code: u32| said(&io::Error::from_raw_os_error(code as i32));
        assert_eq!(words(NO_FREE_PORT), "no free port on its virtual hub");
        assert_eq!(words(0xE102_0001), "error 0xe1020001");
        // Windows' words, with the number once.
        assert!(words(5).ends_with("(os error 5)"));
    }
}
