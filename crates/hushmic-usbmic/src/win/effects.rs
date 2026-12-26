// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Windows' own effects on the microphone.
//!
//! Windows 11 works on the sound of every microphone ("Voice Clarity"): a
//! filter for all programs, and noise suppression on top for calls. What
//! comes from HushMic is clean already and would only suffer.
//!
//! The switch is the one called "Audio enhancements" in Windows' sound
//! settings. A program without administrator rights reaches it only through
//! an interface that Microsoft does not describe; it has been the same since
//! Windows 7. Where it is missing, the calls here fail and nothing else
//! happens.
//!
//! Windows ends a stream of the microphone when the switch changes, and the
//! program that records may be left with nothing. Which stream is a matter
//! of luck: one that is there, the next one, or one of the next seconds.

use super::sys::{failed, wide, Com};
use super::until;
use std::ffi::c_void;
use std::io;
use std::time::Duration;
use windows::core::{IUnknown, Interface, BOOL, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, PKEY_AudioEndpoint_Disable_SysFx,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::System::Variant::VT_EMPTY;

const SHOWN: Duration = Duration::from_secs(3);

/// `CPolicyConfigClient` and its `IPolicyConfig`.
const CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const POLICY: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

/// The interface's functions up to the two used here.
#[repr(C)]
struct Table {
    unknown: [usize; 3],
    formats_and_periods: [usize; 8],
    get: unsafe extern "system" fn(
        *mut c_void,
        PCWSTR,
        BOOL,
        *const PROPERTYKEY,
        *mut PROPVARIANT,
    ) -> HRESULT,
    set: unsafe extern "system" fn(
        *mut c_void,
        PCWSTR,
        BOOL,
        *const PROPERTYKEY,
        *const PROPVARIANT,
    ) -> HRESULT,
    set_default: usize,
    show: unsafe extern "system" fn(*mut c_void, PCWSTR, BOOL) -> HRESULT,
}

/// The sound device whose id is `id`, and the interface to change it by.
struct Switch {
    id: Vec<u16>,
    policy: IUnknown,
    _com: Com,
}

impl Switch {
    fn new(id: &str) -> io::Result<Switch> {
        let com = Com::new();
        // SAFETY: COM is there; what `query` gives is an object of its own,
        // freed by its owner.
        let policy = unsafe {
            let client: IUnknown = CoCreateInstance(&CLIENT, None, CLSCTX_ALL)
                .map_err(|e| failed("PolicyConfig", e))?;
            let mut raw = std::ptr::null_mut();
            client
                .query(&POLICY, &mut raw)
                .ok()
                .map_err(|e| failed("PolicyConfig", e))?;
            IUnknown::from_raw(raw)
        };
        Ok(Switch {
            id: wide(id),
            policy,
            _com: com,
        })
    }

    fn table(&self) -> &Table {
        // SAFETY: an object of this interface starts with the address of its
        // table, which is there as long as the object.
        unsafe { &**self.policy.as_raw().cast::<*const Table>() }
    }

    /// None: nobody chose yet, and the effects are on.
    fn off(&self) -> io::Result<Option<bool>> {
        let mut v = PROPVARIANT::default();
        // SAFETY: the arguments live through the call; `v` is freed by its
        // owner.
        unsafe {
            (self.table().get)(
                self.policy.as_raw(),
                PCWSTR(self.id.as_ptr()),
                true.into(),
                &PKEY_AudioEndpoint_Disable_SysFx,
                &mut v,
            )
        }
        .ok()
        .map_err(|e| failed("GetPropertyValue", e))?;
        Ok((v.vt() != VT_EMPTY).then(|| u32::try_from(&v).is_ok_and(|v| v != 0)))
    }

    fn set_off(&self, off: bool) -> io::Result<()> {
        self.write(&PROPVARIANT::from(u32::from(off)))
    }

    fn write(&self, v: &PROPVARIANT) -> io::Result<()> {
        // SAFETY: the arguments live through the call.
        unsafe {
            (self.table().set)(
                self.policy.as_raw(),
                PCWSTR(self.id.as_ptr()),
                true.into(),
                &PKEY_AudioEndpoint_Disable_SysFx,
                v,
            )
        }
        .ok()
        .map_err(|e| failed("SetPropertyValue", e))
    }

    /// Whether programs see the sound device at all.
    fn show(&self, on: bool) -> io::Result<()> {
        let id = PCWSTR(self.id.as_ptr());
        // SAFETY: the arguments live through the call.
        unsafe { (self.table().show)(self.policy.as_raw(), id, on.into()) }
            .ok()
            .map_err(|e| failed("SetEndpointVisibility", e))
    }

    /// Has Windows work out the format of the sound device, which it then
    /// keeps.
    fn ask_format(&self) -> windows::core::Result<()> {
        // SAFETY: plain calls on live objects, which free themselves; the
        // format is the caller's to free.
        unsafe {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = all.GetDevice(PCWSTR(self.id.as_ptr()))?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            CoTaskMemFree(Some(client.GetMixFormat()?.cast()));
        }
        Ok(())
    }
}

/// Switches the effects of the sound device `id` on or off. True: that
/// changed something. A switch that stands right already is left alone:
/// whatever is written to it, Windows ends all streams of the device.
pub fn set(id: &str, on: bool) -> io::Result<bool> {
    let switch = Switch::new(id)?;
    let change = switch.off()? != Some(!on);
    if change {
        switch.set_off(!on)?;
    }
    Ok(change)
}

/// Takes the choice back, as on a microphone Windows has never seen.
pub fn forget(id: &str) -> io::Result<()> {
    Switch::new(id)?.write(&PROPVARIANT::default())
}

/// Switches them off, unless somebody chose already how they are to be. Takes
/// 0.1 s that one time, and no program loses a stream it opens after that.
pub fn off_at_first(id: &str) -> io::Result<()> {
    let switch = Switch::new(id)?;
    if switch.off()?.is_some() {
        return Ok(());
    }
    // On a microphone that is hidden meanwhile, Windows makes the change when
    // it works out the format anew: for the first stream after that, which
    // it ends, unless somebody asked for the format before.
    let hidden = switch.show(false);
    let done = switch.set_off(true);
    hidden.and_then(|()| switch.show(true))?;
    done?;
    // It is there again after a moment.
    until(SHOWN, || switch.ask_format().ok());
    Ok(())
}
