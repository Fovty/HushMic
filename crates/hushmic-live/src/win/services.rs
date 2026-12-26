// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Windows' services: a word when one of the two for sound stops or starts,
//! which nothing that asks for devices or sessions hears of; which service
//! runs in a process; and whether a driver is loaded, which is a service
//! too.

use super::com::{text, wide, At, Event};
use super::Error;
use crate::programs::Service;
use std::ffi::c_void;
use windows::core::{w, Owned, PCWSTR};
use windows::Win32::Foundation::{HANDLE, WIN32_ERROR};
use windows::Win32::System::Services::{
    EnumServicesStatusExW, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx,
    SubscribeServiceChangeNotifications, UnsubscribeServiceChangeNotifications,
    ENUM_SERVICE_STATUS_PROCESSW, PSC_NOTIFICATION_REGISTRATION, SC_ENUM_PROCESS_INFO,
    SC_EVENT_STATUS_CHANGE, SC_HANDLE, SC_MANAGER_CONNECT, SC_MANAGER_ENUMERATE_SERVICE,
    SC_STATUS_PROCESS_INFO, SERVICE_ACTIVE, SERVICE_QUERY_STATUS, SERVICE_RUNNING,
    SERVICE_STATUS_PROCESS, SERVICE_STOPPED, SERVICE_WIN32,
};

/// The one that runs the sound, and the one that knows the devices.
const SOUND: PCWSTR = w!("Audiosrv");
const DEVICES: PCWSTR = w!("AudioEndpointBuilder");

fn manager(rights: u32) -> Result<Owned<SC_HANDLE>, Error> {
    // SAFETY: a plain call; the handle is ours.
    unsafe { OpenSCManagerW(None, None, rights).map(|h| Owned::new(h)) }.at("OpenSCManagerW")
}

fn service(manager: &Owned<SC_HANDLE>, name: PCWSTR) -> Result<Owned<SC_HANDLE>, Error> {
    // SAFETY: a live handle and a NUL-terminated name; the handle is ours.
    unsafe { OpenServiceW(**manager, name, SERVICE_QUERY_STATUS).map(|h| Owned::new(h)) }
        .at("OpenServiceW")
}

/// The process the sound service runs in. What Windows itself does with a
/// device ("Listen to this device") it does from there.
pub fn sound_process() -> Result<u32, Error> {
    Ok(status(SOUND)?.dwProcessId)
}

pub fn sound_runs() -> Result<bool, Error> {
    Ok(status(SOUND)?.dwCurrentState == SERVICE_RUNNING)
}

/// The driver of that name is loaded.
pub fn driver_runs(name: &str) -> bool {
    let name = wide(name);
    status(PCWSTR(name.as_ptr())).is_ok_and(|s| s.dwCurrentState != SERVICE_STOPPED)
}

fn status(name: PCWSTR) -> Result<SERVICE_STATUS_PROCESS, Error> {
    let service = service(&manager(SC_MANAGER_CONNECT)?, name)?;
    let mut status = SERVICE_STATUS_PROCESS::default();
    let mut len = 0;
    // SAFETY: plain numbers, seen as the bytes the call writes.
    unsafe {
        let bytes = std::slice::from_raw_parts_mut(
            (&raw mut status).cast::<u8>(),
            size_of::<SERVICE_STATUS_PROCESS>(),
        );
        QueryServiceStatusEx(*service, SC_STATUS_PROCESS_INFO, Some(bytes), &mut len)
    }
    .at("QueryServiceStatusEx")?;
    Ok(status)
}

/// `SERVICE_USERSERVICE_INSTANCE`, which the crate `windows` does not have.
const OF_A_USER: u32 = 0x80;

/// The one that runs in that process (the first, where there are several).
pub fn of_process(pid: u32) -> Option<Service> {
    let manager = manager(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE).ok()?;
    // Entries hold pointers into the rest of the buffer.
    let mut list: Vec<u64> = Vec::new();
    let (mut need, mut count) = (0, 0);
    // The list can grow between two calls.
    for _ in 0..5 {
        // SAFETY: a buffer that is ours, seen as bytes, and output numbers.
        let r = unsafe {
            let bytes = std::slice::from_raw_parts_mut(list.as_mut_ptr().cast(), list.len() * 8);
            EnumServicesStatusExW(
                *manager,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_ACTIVE,
                Some(bytes),
                &mut need,
                &mut count,
                None,
                None,
            )
        };
        if r.is_ok() {
            // SAFETY: that many entries lie at the start of the buffer, and
            // their strings behind them.
            return unsafe {
                let all = list.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>();
                let all = std::slice::from_raw_parts(all, count as usize);
                let mut mine = all
                    .iter()
                    .filter(|s| s.ServiceStatusProcess.dwProcessId == pid);
                mine.next().map(|s| {
                    let [id, name] = [s.lpServiceName, s.lpDisplayName].map(|s| text(PCWSTR(s.0)));
                    let kind = s.ServiceStatusProcess.dwServiceType.0;
                    Service::new(&id, &name, kind & OF_A_USER != 0)
                })
            };
        }
        // `need` is what did not fit.
        let bytes = list.len() * 8 + need as usize + 4096;
        list = vec![0; bytes.div_ceil(8)];
    }
    None
}

/// As long as it lives, each stop and start of them sets the event.
pub struct Services<'a> {
    asked: Vec<(PSC_NOTIFICATION_REGISTRATION, Owned<SC_HANDLE>)>,
    changed: std::marker::PhantomData<&'a Event>,
}

impl Services<'_> {
    pub fn watch(changed: &Event) -> Result<Services<'_>, Error> {
        let manager = manager(SC_MANAGER_CONNECT)?;
        let mut all = Services {
            asked: Vec::new(),
            changed: std::marker::PhantomData,
        };
        for name in [DEVICES, SOUND] {
            let service = service(&manager, name)?;
            let mut asked = PSC_NOTIFICATION_REGISTRATION::default();
            // SAFETY: the context is the event's handle, which is no memory;
            // it stays open until after `drop` took this back.
            let r = unsafe {
                SubscribeServiceChangeNotifications(
                    *service,
                    SC_EVENT_STATUS_CHANGE,
                    Some(tell),
                    Some(changed.handle().0),
                    &mut asked,
                )
            };
            WIN32_ERROR(r)
                .ok()
                .at("SubscribeServiceChangeNotifications")?;
            all.asked.push((asked, service));
        }
        Ok(all)
    }
}

impl Drop for Services<'_> {
    fn drop(&mut self) {
        for (asked, _service) in self.asked.drain(..) {
            // SAFETY: from a call that succeeded, and taken back once. It
            // waits for a notice under way, which only sets the event.
            unsafe { UnsubscribeServiceChangeNotifications(asked) };
        }
    }
}

/// Runs on a thread of the system's.
unsafe extern "system" fn tell(_what: u32, event: *const c_void) {
    // SAFETY: the handle of an event that is open.
    let _ = unsafe { windows::Win32::System::Threading::SetEvent(HANDLE(event.cast_mut())) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sound_service_runs() {
        assert_eq!(sound_runs().unwrap(), sound_process().unwrap() != 0);
    }

    /// Windows cannot run without this one, and has never heard of the other.
    #[test]
    fn a_driver_is_loaded_or_not() {
        assert!(driver_runs("disk"));
        assert!(!driver_runs("hushmic-no-such-driver"));
    }

    /// Anybody may ask, without administrator rights.
    #[test]
    fn it_can_be_asked_and_taken_back() {
        let changed = Event::new().unwrap();
        for _ in 0..3 {
            let all = Services::watch(&changed).unwrap();
            assert_eq!(all.asked.len(), 2);
        }
    }
}
