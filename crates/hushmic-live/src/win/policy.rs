// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What Windows' own sound settings do and Microsoft describes nowhere: to
//! choose the default devices, and to switch a device on. The interface
//! behind it has been the same since Windows 7. This crate uses it only
//! here; when a Windows no longer has it, everything here fails with an
//! error and nothing else in the crate does.

// The functions carry the names people know them by.
#![allow(non_snake_case)]

use super::com::{enumerator, given_text, wide, At, Com};
use super::Error;
use crate::defaults::Defaults;
use windows::core::{interface, IUnknown, IUnknown_Vtbl, BOOL, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eMultimedia, eRender, EDataFlow, ERole,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

/// `CPolicyConfigClient`.
const CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

/// The functions above the last two only hold their places in the table. They
/// are never called, so what they take is not written down.
#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    fn GetMixFormat(&self) -> HRESULT;
    fn GetDeviceFormat(&self) -> HRESULT;
    fn ResetDeviceFormat(&self) -> HRESULT;
    fn SetDeviceFormat(&self) -> HRESULT;
    fn GetProcessingPeriod(&self) -> HRESULT;
    fn SetProcessingPeriod(&self) -> HRESULT;
    fn GetShareMode(&self) -> HRESULT;
    fn SetShareMode(&self) -> HRESULT;
    fn GetPropertyValue(&self) -> HRESULT;
    fn SetPropertyValue(&self) -> HRESULT;
    fn SetDefaultEndpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
    fn SetEndpointVisibility(&self, id: PCWSTR, visible: BOOL) -> HRESULT;
}

/// As [`Defaults`] orders them.
const ROLES: [ERole; crate::defaults::ROLES] = [eConsole, eMultimedia, eCommunications];

fn policy() -> Result<IPolicyConfig, Error> {
    // SAFETY: a plain call; it asks the object for exactly this interface
    // and fails where it has another one.
    unsafe { CoCreateInstance(&CLIENT, None, CLSCTX_ALL) }.at("CoCreateInstance(IPolicyConfig)")
}

/// The default devices as they are now.
pub fn defaults() -> Result<Defaults, Error> {
    let _com = Com::enter()?;
    let devices = enumerator()?;
    let one = |flow: EDataFlow, role: ERole| {
        // SAFETY: plain calls; the string is ours to free.
        let id = unsafe {
            devices
                .GetDefaultAudioEndpoint(flow, role)
                .and_then(|d| d.GetId())
                .map(|p| given_text(p))
        };
        match id {
            Ok(id) => Ok(Some(id)),
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(None),
            Err(e) => Err(e).at("IMMDeviceEnumerator::GetDefaultAudioEndpoint"),
        }
    };
    let three = |flow| -> Result<_, Error> {
        Ok([
            one(flow, ROLES[0])?,
            one(flow, ROLES[1])?,
            one(flow, ROLES[2])?,
        ])
    };
    Ok(Defaults {
        play: three(eRender)?,
        record: three(eCapture)?,
    })
}

/// Chooses again what is now one of the `new` devices and was another one
/// `before`. How many there were; what cannot be chosen (it was unplugged
/// meanwhile) does not keep the others from it.
pub fn give_back(before: &Defaults, new: impl Fn(&str) -> bool) -> Result<usize, Error> {
    let moved = before.moved_to(&defaults()?, new);
    if moved.is_empty() {
        return Ok(0);
    }
    let _com = Com::enter()?;
    let policy = policy()?;
    let mut done = Ok(0);
    for (role, id) in &moved {
        let id = wide(id);
        // SAFETY: a NUL-terminated id that lives through the call.
        let r = unsafe { policy.SetDefaultEndpoint(PCWSTR(id.as_ptr()), ROLES[*role]) };
        match (r.at("IPolicyConfig::SetDefaultEndpoint"), &mut done) {
            (Ok(()), Ok(n)) => *n += 1,
            (Err(e), Ok(_)) => done = Err(e),
            _ => {}
        }
    }
    done
}

/// Switches a device on (or off) as the sound settings do. Needs no
/// administrator rights.
pub fn switch(id: &str, on: bool) -> Result<(), Error> {
    let _com = Com::enter()?;
    let policy = policy()?;
    let id = wide(id);
    // SAFETY: as above.
    unsafe { policy.SetEndpointVisibility(PCWSTR(id.as_ptr()), on.into()) }
        .at("IPolicyConfig::SetEndpointVisibility")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::devices;

    const NOBODY: &str = "{0.0.1.00000000}.{no-such-device}";

    /// This Windows still has it.
    #[test]
    fn the_interface_is_there() {
        let _com = Com::enter().unwrap();
        policy().unwrap();
    }

    #[test]
    fn a_device_nobody_knows_is_an_error() {
        let e = switch(NOBODY, true).unwrap_err();
        assert_eq!(e.call, "IPolicyConfig::SetEndpointVisibility");
    }

    /// Here the defaults were a device that is gone now. Windows refuses to
    /// choose that, so nothing moves on the computer the test runs on.
    #[test]
    fn only_what_moved_to_a_new_device_is_given_back() {
        // It does not say which they are while its sound service is stopped.
        if !devices::look().service || defaults().unwrap() == Defaults::default() {
            return;
        }
        let gone = || std::array::from_fn(|_| Some(NOBODY.to_string()));
        let before = Defaults {
            play: gone(),
            record: gone(),
        };
        assert_eq!(give_back(&before, |_| false), Ok(0), "the user's choice");
        let e = give_back(&before, |_| true).unwrap_err();
        assert_eq!(e.call, "IPolicyConfig::SetDefaultEndpoint");
    }

    /// `hushmic --doctor` tells them by their places.
    #[test]
    fn the_roles_are_in_the_order_of_the_defaults() {
        assert_eq!(ROLES, [eConsole, eMultimedia, eCommunications]);
    }
}
