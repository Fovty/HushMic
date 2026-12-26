// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Windows' tree of devices: what hangs on what, which driver a device runs
//! on, and whether it works. Asked for sound devices alone, whose names
//! anybody may change: here they keep what their maker gave them.

use super::com::{from_wide, wide};
use windows::core::PCWSTR;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::*;
use windows::Win32::Foundation::DEVPROPKEY;

/// One device. A number that is good as long as the system runs, also after
/// the device went away.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Node(u32);

/// What Windows cannot do with a device: its problem number (0: it works),
/// as the device manager shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub problem: u32,
    pub needs_restart: bool,
}

/// The class of sound devices, as `{4d36e96c-…}` (`GUID_DEVCLASS_MEDIA`).
const MEDIA: &str = "{4d36e96c-e325-11ce-bfc1-08002be10318}";

/// The sound devices that are there now, whether they work or not.
pub fn sound_devices() -> Vec<Node> {
    let class = wide(MEDIA);
    let flags = CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT;
    let filter = PCWSTR(class.as_ptr());
    let mut ids = Vec::new();
    // The list can grow between the two calls.
    for _ in 0..5 {
        let mut len = 0;
        // SAFETY: an output number and a NUL-terminated filter.
        if unsafe { CM_Get_Device_ID_List_SizeW(&mut len, filter, flags) } != CR_SUCCESS {
            return Vec::new();
        }
        ids.resize(len as usize, 0);
        // SAFETY: a buffer of the size it says.
        match unsafe { CM_Get_Device_ID_ListW(filter, &mut ids, flags) } {
            CR_SUCCESS => return list(&ids).filter_map(|i| Node::find(&i)).collect(),
            CR_BUFFER_SMALL => {}
            _ => break,
        }
    }
    Vec::new()
}

/// The strings of a list as the system writes it: one after the other, each
/// with its NUL, and an empty one at the end.
fn list(s: &[u16]) -> impl Iterator<Item = String> + '_ {
    s.split(|c| *c == 0)
        .take_while(|s| !s.is_empty())
        .map(from_wide)
}

impl Node {
    /// The device of that instance id (`USB\VID_…\…`), if it is there now.
    pub fn find(instance: &str) -> Option<Node> {
        Node::locate(instance, CM_LOCATE_DEVNODE_NORMAL)
    }

    /// Also one that Windows only remembers.
    pub fn remembered(instance: &str) -> Option<Node> {
        Node::locate(instance, CM_LOCATE_DEVNODE_PHANTOM)
    }

    fn locate(instance: &str, flags: CM_LOCATE_DEVNODE_FLAGS) -> Option<Node> {
        let id = wide(instance);
        let mut n = 0;
        // SAFETY: an output number and a NUL-terminated id.
        let r = unsafe { CM_Locate_DevNodeW(&mut n, PCWSTR(id.as_ptr()), flags) };
        (r == CR_SUCCESS).then_some(Node(n))
    }

    /// The node of a sound endpoint, by the id WASAPI opens
    /// (`{0.0.1.00000000}.{…}`). Its parent is the device it belongs to.
    pub fn endpoint(id: &str) -> Option<Node> {
        Node::remembered(&format!("SWD\\MMDEVAPI\\{id}"))
    }

    pub fn parent(self) -> Option<Node> {
        let mut n = 0;
        // SAFETY: an output number.
        let r = unsafe { CM_Get_Parent(&mut n, self.0, 0) };
        (r == CR_SUCCESS).then_some(Node(n))
    }

    /// It and what it hangs on, up to the computer itself.
    pub fn line(self) -> impl Iterator<Item = Node> {
        // A tree has no circles; Windows' is some ten levels deep.
        std::iter::successors(Some(self), |n| n.parent()).take(64)
    }

    /// Where the device sits and what it is: `ROOT\MEDIA\0000`.
    pub fn instance(self) -> Option<String> {
        self.text(&DEVPKEY_Device_InstanceId)
    }

    /// The most exact first, as its maker wrote them.
    pub fn hardware_ids(self) -> Vec<String> {
        match self.property(&DEVPKEY_Device_HardwareIds) {
            Some((DEVPROP_TYPE_STRING_LIST, bytes)) => list(&units(&bytes)).collect(),
            _ => Vec::new(),
        }
    }

    /// `3.5.2.0`. None without a driver.
    pub fn driver_version(self) -> Option<String> {
        self.text(&DEVPKEY_Device_DriverVersion)
    }

    /// When it came to this computer, in Windows' own count. A device that
    /// was removed and set up again came anew; a new driver changes nothing.
    pub fn came(self) -> Option<u64> {
        match self.property(&DEVPKEY_Device_FirstInstallDate)? {
            (DEVPROP_TYPE_FILETIME, bytes) => Some(u64::from_le_bytes(bytes.try_into().ok()?)),
            _ => None,
        }
    }

    /// None: it is not there now.
    pub fn status(self) -> Option<Status> {
        let (mut status, mut problem) = (CM_DEVNODE_STATUS_FLAGS(0), CM_PROB(0));
        // SAFETY: two output numbers.
        let r = unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, self.0, 0) };
        if r != CR_SUCCESS {
            return None;
        }
        let has = |f: CM_DEVNODE_STATUS_FLAGS| status.0 & f.0 != 0;
        let problem = if has(DN_HAS_PROBLEM) { problem.0 } else { 0 };
        Some(Status {
            problem,
            needs_restart: has(DN_NEED_RESTART)
                || problem == CM_PROB_NEED_RESTART.0
                || self.flag(&DEVPKEY_Device_IsRebootRequired) == Some(true),
        })
    }

    pub fn text(self, key: &DEVPROPKEY) -> Option<String> {
        match self.property(key)? {
            (DEVPROP_TYPE_STRING, bytes) => Some(from_wide(&units(&bytes))),
            _ => None,
        }
        .filter(|s| !s.is_empty())
    }

    fn flag(self, key: &DEVPROPKEY) -> Option<bool> {
        match self.property(key)? {
            (DEVPROP_TYPE_BOOLEAN, bytes) => bytes.first().map(|b| *b != 0),
            _ => None,
        }
    }

    fn property(self, key: &DEVPROPKEY) -> Option<(DEVPROPTYPE, Vec<u8>)> {
        let mut bytes = Vec::new();
        for _ in 0..5 {
            let (mut kind, mut len) = (DEVPROPTYPE(0), bytes.len() as u32);
            let to = (len > 0).then_some(bytes.as_mut_ptr());
            // SAFETY: a buffer of the length given, or none and zero.
            let r = unsafe { CM_Get_DevNode_PropertyW(self.0, key, &mut kind, to, &mut len, 0) };
            match r {
                CR_SUCCESS => {
                    bytes.truncate(len as usize);
                    return Some((kind, bytes));
                }
                CR_BUFFER_SMALL => bytes.resize(len as usize, 0),
                _ => return None,
            }
        }
        None
    }
}

fn units(bytes: &[u8]) -> Vec<u16> {
    let (units, _) = bytes.as_chunks();
    units.iter().map(|b| u16::from_le_bytes(*b)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_end_with_an_empty_string() {
        let s: Vec<u16> = "one\0two\0\0rest".encode_utf16().collect();
        assert_eq!(list(&s).collect::<Vec<_>>(), ["one", "two"]);
        assert_eq!(list(&[0, 0]).count(), 0);
        assert_eq!(list(&[]).count(), 0);
    }

    /// The top of the tree is there on every computer.
    #[test]
    fn the_tree_can_be_climbed() {
        let top = Node::find("HTREE\\ROOT\\0").expect("the computer itself");
        assert_eq!(top.parent(), None);
        assert_eq!(top.instance().as_deref(), Some("HTREE\\ROOT\\0"));
        assert_eq!(Node::find("USB\\NO_SUCH\\1"), None);
        assert_eq!(Node::remembered("USB\\NO_SUCH\\1"), None);
        assert_eq!(Node::endpoint("{0.0.1.00000000}.{no}"), None);
        for n in sound_devices() {
            assert_eq!(n.line().last(), Some(top), "{:?}", n.instance());
            assert!(!n.hardware_ids().is_empty(), "{:?}", n.instance());
            assert!(n.status().is_some(), "{:?}", n.instance());
            assert!(n.came().is_some(), "{:?}", n.instance());
        }
    }
}
