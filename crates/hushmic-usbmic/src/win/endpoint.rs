// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The microphone as programs see it: an entry in Windows' list of sound
//! devices.

use super::sys::{failed, text, Com};
use super::tree::Node;
use std::io;
use windows::core::{Result, GUID};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Devices::Properties::DEVPKEY_Device_FriendlyName;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    eCapture, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE,
    DEVICE_STATE_ACTIVE, DEVICE_STATE_DISABLED,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};

/// Its id and the name programs list.
pub struct Endpoint {
    pub id: String,
    pub name: String,
}

/// The id of the sound device that hangs on the USB device `node`, in
/// capitals: Windows puts it below the driver's part of the device.
fn id(node: Node) -> Option<String> {
    const LISTED: &str = r"SWD\MMDEVAPI\";
    let functions = node.children();
    let below = functions.iter().flat_map(|f| f.children());
    below
        .filter_map(|n| n.id())
        .find_map(|id| Some(id.to_ascii_uppercase().strip_prefix(LISTED)?.to_owned()))
}

/// The microphone of the USB device `node`, once programs can have it.
pub fn listed(node: Node) -> io::Result<Option<Endpoint>> {
    let Some(upper) = id(node) else {
        return Ok(None);
    };
    let _com = Com::new();
    let all = enumerator().map_err(|e| failed("MMDeviceEnumerator", e))?;
    // Between the tree and the list there can be a moment.
    let Ok(Some(id)) = spelled(&all, &upper) else {
        return Ok(None);
    };
    let entry = Node::find(&format!(r"SWD\MMDEVAPI\{upper}"));
    let name = entry.and_then(|n| n.string(&DEVPKEY_Device_FriendlyName));
    Ok(name.map(|name| Endpoint { id, name }))
}

/// The microphone of the USB device `node`, if the user switched it off in
/// Windows' sound settings: then it is only in the list, and no longer in the
/// tree.
pub fn switched_off(node: Node) -> Option<Endpoint> {
    let functions: Vec<String> = node.children().into_iter().filter_map(Node::id).collect();
    let _com = Com::new();
    let is_it = |device: &IMMDevice| {
        let of = property(device, &DEVICE).unwrap_or_default();
        let of = of.to_ascii_uppercase();
        functions
            .iter()
            .any(|f| of.ends_with(&f.to_ascii_uppercase()))
    };
    let all = microphones(&enumerator().ok()?, DEVICE_STATE_DISABLED).ok()?;
    let device = all.iter().find(|d| is_it(d))?;
    Some(Endpoint {
        id: own_id(device).ok()?,
        name: property(device, &PKEY_Device_FriendlyName).ok()?,
    })
}

/// The device a microphone belongs to, as `{1}.USB\VID_…`. Microsoft does
/// not describe it. Without it nobody says why a microphone that is switched
/// off does not come, and all else goes on.
const DEVICE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xb3f8fa53_0004_438e_9003_51a46e139bfc),
    pid: 2,
};

fn property(device: &IMMDevice, key: &PROPERTYKEY) -> Result<String> {
    // SAFETY: plain calls on a live object.
    unsafe {
        Ok(device
            .OpenPropertyStore(STGM_READ)?
            .GetValue(key)?
            .to_string())
    }
}

/// Windows' list. COM has to be there.
fn enumerator() -> Result<IMMDeviceEnumerator> {
    // SAFETY: a plain call; the object frees itself.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn microphones(all: &IMMDeviceEnumerator, state: DEVICE_STATE) -> Result<Vec<IMMDevice>> {
    // SAFETY: plain calls on live objects.
    unsafe {
        let list = all.EnumAudioEndpoints(eCapture, state)?;
        (0..list.GetCount()?).map(|k| list.Item(k)).collect()
    }
}

fn own_id(device: &IMMDevice) -> Result<String> {
    // SAFETY: a plain call; the id is the caller's to free.
    unsafe {
        let given = device.GetId()?;
        let own = text(given.as_wide());
        CoTaskMemFree(Some(given.0.cast()));
        Ok(own)
    }
}

/// The id of the microphone `upper` as the list spells it. Programs compare
/// ids letter by letter, and a device that is asked for by its id says back
/// just what it was asked by.
fn spelled(all: &IMMDeviceEnumerator, upper: &str) -> Result<Option<String>> {
    for device in microphones(all, DEVICE_STATE_ACTIVE)? {
        let id = own_id(&device)?;
        if id.eq_ignore_ascii_case(upper) {
            return Ok(Some(id));
        }
    }
    Ok(None)
}
