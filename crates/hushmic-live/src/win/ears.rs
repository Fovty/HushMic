// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Where the user hears Windows ([`Ear`]), and when to look again.

use super::com::{enumerator, At};
use super::devices::{end, list, Tree, GONE};
use super::privacy::{number, Root};
use super::Error;
use crate::ends::{Ear, End};
use std::sync::atomic::{AtomicBool, Ordering::*};
use std::sync::Arc;
use windows::core::{implement, Result as Answer, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    eConsole, eRender, EDataFlow, ERole, IMMDevice, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl, DEVICE_STATE, DEVICE_STATE_ACTIVE,
};

/// There is no output, or only HushMic's own.
pub(super) const NONE: Error = Error {
    call: "a sound output besides HushMic's own",
    code: GONE,
};

pub(super) struct Ears {
    all: IMMDeviceEnumerator,
    to: IMMNotificationClient,
    moved: Arc<AtomicBool>,
}

impl Ears {
    pub fn watch() -> Result<Ears, Error> {
        let all = enumerator()?;
        let moved: Arc<AtomicBool> = Arc::default();
        let to = Listener(Arc::clone(&moved)).into();
        // SAFETY: both live until `drop` has taken it back.
        unsafe { all.RegisterEndpointNotificationCallback(&to) }
            .at("IMMDeviceEnumerator::RegisterEndpointNotificationCallback")?;
        Ok(Ears { all, to, moved })
    }

    /// Fails with [`NONE`] where there is none.
    pub fn now(&self) -> Result<Ear<IMMDevice>, Error> {
        let mut tree = Tree::default();
        // SAFETY: a plain call.
        let default = unsafe { self.all.GetDefaultAudioEndpoint(eRender, eConsole) }
            .at("IMMDeviceEnumerator::GetDefaultAudioEndpoint")?;
        let default = (end(&default, &mut tree)?, default);
        let others = || {
            let all = list(&self.all, eRender, DEVICE_STATE_ACTIVE)?.into_iter();
            // (one that goes away while it is asked is not there)
            Ok(all
                .filter_map(|d| Some((end(&d, &mut tree).ok()?, d)))
                .collect())
        };
        Ear::find(default, others, chosen)?.ok_or(NONE)
    }

    /// Another one may be the default since the last time.
    pub fn moved(&self) -> bool {
        self.moved.swap(false, AcqRel)
    }
}

impl Drop for Ears {
    fn drop(&mut self) {
        // SAFETY: the counterpart of the call in `watch`.
        let _ = unsafe { self.all.UnregisterEndpointNotificationCallback(&self.to) };
    }
}

/// Windows' own count of the default outputs: the one that is chosen gets the
/// next number, and when it goes away, the highest of the others follows it.
/// Written down nowhere (seen in build 26200); without it all have 0.
fn chosen(output: &End) -> u64 {
    const KEPT: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render";
    let guid = output.id.rsplit('.').next().unwrap_or_default();
    number(Root::Computer, &format!(r"{KEPT}\{guid}"), "Level:0").unwrap_or(0)
}

/// Called on threads of the system's: it only says that something happened.
#[implement(IMMNotificationClient)]
struct Listener(Arc<AtomicBool>);

#[allow(non_snake_case)]
impl IMMNotificationClient_Impl for Listener_Impl {
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Answer<()> {
        if flow == eRender && role == eConsole {
            self.0.store(true, Release);
        }
        Ok(())
    }

    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Answer<()> {
        Ok(())
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> Answer<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Answer<()> {
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Answer<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::com::Com;
    use super::super::services;
    use super::*;
    use crate::ends::{kind, Kind};

    /// Whatever this computer has, and whichever one is its default.
    #[test]
    fn it_is_there_and_never_hushmics_own() {
        let _com = Com::enter().unwrap();
        // With a name of its own: a `match` at the end of a function keeps
        // what has none until COM is gone, and Windows crashes then.
        let ears = Ears::watch().unwrap();
        match ears.now() {
            Ok(ear) => {
                let end = end(&ear.device, &mut Tree::default()).unwrap();
                assert_eq!(end.id, ear.id);
                assert!(!matches!(kind(&end), Kind::Own(_)), "{end:?}");
            }
            Err(e) => assert!(e.code == GONE || !services::sound_runs().unwrap(), "{e}"),
        }
    }
}
