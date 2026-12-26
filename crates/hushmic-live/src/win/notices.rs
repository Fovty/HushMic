// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Windows' notices about sound devices.

use super::com::{enumerator, At, Event};
use super::devices::STABLE_ID;
use super::Error;
use std::sync::Arc;
use windows::core::{implement, Result as Answer, PCWSTR};
use windows::Win32::Devices::FunctionDiscovery::{
    PKEY_Device_DeviceDesc, PKEY_Device_FriendlyName,
};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl, PKEY_AudioEngine_DeviceFormat, DEVICE_STATE,
};

/// As long as it lives, the event is set when a device comes, goes, or is
/// switched on or off, when it gets another name or format, and when another
/// microphone becomes the default.
pub struct Notices {
    all: IMMDeviceEnumerator,
    to: IMMNotificationClient,
}

impl Notices {
    pub fn ask(changed: &Arc<Event>) -> Result<Notices, Error> {
        let all = enumerator()?;
        let to = Listener(changed.clone()).into();
        // SAFETY: both live until `drop` has taken it back.
        unsafe { all.RegisterEndpointNotificationCallback(&to) }
            .at("IMMDeviceEnumerator::RegisterEndpointNotificationCallback")?;
        Ok(Notices { all, to })
    }
}

impl Drop for Notices {
    fn drop(&mut self) {
        // SAFETY: the counterpart of the call in `ask`.
        let _ = unsafe { self.all.UnregisterEndpointNotificationCallback(&self.to) };
    }
}

/// Called on threads of the system's, which must not be held up: it only
/// says that something happened.
#[implement(IMMNotificationClient)]
struct Listener(Arc<Event>);

#[allow(non_snake_case)]
impl IMMNotificationClient_Impl for Listener_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Answer<()> {
        self.0.set();
        Ok(())
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> Answer<()> {
        self.0.set();
        Ok(())
    }

    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Answer<()> {
        self.0.set();
        Ok(())
    }

    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Answer<()> {
        if flow == eCapture && role == eConsole {
            self.0.set();
        }
        Ok(())
    }

    /// Windows writes dozens of properties whenever somebody opens a device.
    fn OnPropertyValueChanged(&self, _: &PCWSTR, key: &PROPERTYKEY) -> Answer<()> {
        let ours = [
            PKEY_Device_FriendlyName,
            PKEY_Device_DeviceDesc,
            PKEY_AudioEngine_DeviceFormat,
            STABLE_ID,
        ];
        if ours.contains(key) {
            self.0.set();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use windows::Win32::Media::Audio::{
        eCommunications, eRender, PKEY_AudioEndpoint_FormFactor, DEVICE_STATE_ACTIVE,
    };

    /// Called as Windows does it. Without a filter a look would follow every
    /// stream that somebody opens.
    #[test]
    fn it_hears_of_what_is_listed_and_no_more() {
        let changed = Arc::new(Event::new().unwrap());
        let to: IMMNotificationClient = Listener(changed.clone()).into();
        let heard = |r: Answer<()>| {
            r.unwrap();
            changed.wait(Some(Duration::ZERO))
        };
        let id = PCWSTR::null();
        // SAFETY: plain calls; nobody looks at the id.
        unsafe {
            assert!(heard(to.OnDeviceAdded(id)));
            assert!(heard(to.OnDeviceRemoved(id)));
            assert!(heard(to.OnDeviceStateChanged(id, DEVICE_STATE_ACTIVE)));
            assert!(heard(to.OnDefaultDeviceChanged(eCapture, eConsole, id)));
            assert!(!heard(to.OnDefaultDeviceChanged(eRender, eConsole, id)));
            let calls = to.OnDefaultDeviceChanged(eCapture, eCommunications, id);
            assert!(!heard(calls));
            for key in [
                PKEY_Device_FriendlyName,
                PKEY_Device_DeviceDesc,
                PKEY_AudioEngine_DeviceFormat,
                STABLE_ID,
            ] {
                assert!(heard(to.OnPropertyValueChanged(id, key)), "{key:?}");
            }
            let form = to.OnPropertyValueChanged(id, PKEY_AudioEndpoint_FormFactor);
            assert!(!heard(form));
        }
    }
}
