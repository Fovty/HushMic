// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Windows' tree of devices.

use super::sys::{text, wide};
use windows::core::PCWSTR;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Child, CM_Get_DevNode_PropertyW, CM_Get_DevNode_Status, CM_Get_Device_IDW,
    CM_Get_Device_ID_ListW, CM_Get_Device_ID_List_SizeW, CM_Get_Sibling, CM_Locate_DevNodeW,
    CM_DEVNODE_STATUS_FLAGS, CM_GETIDLIST_FILTER_ENUMERATOR, CM_LOCATE_DEVNODE_FLAGS,
    CM_LOCATE_DEVNODE_NORMAL, CM_LOCATE_DEVNODE_PHANTOM, CM_PROB, CR_BUFFER_SMALL, CR_SUCCESS,
    DN_HAS_PROBLEM, DN_STARTED,
};
use windows::Win32::Devices::Properties::{
    DEVPROPTYPE, DEVPROP_TYPE_STRING, DEVPROP_TYPE_STRING_LIST,
};
use windows::Win32::Foundation::DEVPROPKEY;

/// A device that is there. It can be gone at the next call, which then says
/// None.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node(pub u32);

impl Node {
    /// The device with this instance id, if it is plugged in.
    pub fn find(id: &str) -> Option<Node> {
        Node::locate(id, CM_LOCATE_DEVNODE_NORMAL)
    }

    /// Also one that is not plugged in, as long as Windows remembers it.
    pub fn known(id: &str) -> Option<Node> {
        Node::locate(id, CM_LOCATE_DEVNODE_PHANTOM)
    }

    fn locate(id: &str, how: CM_LOCATE_DEVNODE_FLAGS) -> Option<Node> {
        let id = wide(id);
        let mut node = 0;
        // SAFETY: a text with its end; writes the one number.
        let r = unsafe { CM_Locate_DevNodeW(&mut node, PCWSTR(id.as_ptr()), how) };
        (r == CR_SUCCESS).then_some(Node(node))
    }

    /// Its instance id.
    pub fn id(self) -> Option<String> {
        // The longest is 200 characters.
        let mut id = [0; 256];
        // SAFETY: writes into the buffer, whose length it knows.
        let r = unsafe { CM_Get_Device_IDW(self.0, &mut id, 0) };
        (r == CR_SUCCESS).then(|| text(&id))
    }

    pub fn children(self) -> Vec<Node> {
        let mut node = 0;
        let mut all = Vec::new();
        // SAFETY: writes the one number.
        let mut r = unsafe { CM_Get_Child(&mut node, self.0, 0) };
        while r == CR_SUCCESS {
            all.push(Node(node));
            // SAFETY: as above.
            r = unsafe { CM_Get_Sibling(&mut node, node, 0) };
        }
        all
    }

    /// It runs. Otherwise what Windows says is wrong with it, 0 when it does
    /// not say.
    pub fn runs(self) -> Result<(), CM_PROB> {
        let mut status = CM_DEVNODE_STATUS_FLAGS::default();
        let mut problem = CM_PROB::default();
        // SAFETY: writes the two numbers.
        let r = unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, self.0, 0) };
        if r != CR_SUCCESS {
            return Err(CM_PROB(0));
        }
        if status.0 & DN_HAS_PROBLEM.0 != 0 {
            return Err(problem);
        }
        match status.0 & DN_STARTED.0 {
            0 => Err(CM_PROB(0)),
            _ => Ok(()),
        }
    }

    fn property(self, key: &DEVPROPKEY, wanted: DEVPROPTYPE) -> Option<Vec<u16>> {
        let (mut kind, mut size) = (DEVPROPTYPE::default(), 1024u32);
        loop {
            let mut buf = vec![0u16; size as usize / 2 + 1];
            // SAFETY: writes at most `size` bytes into the buffer.
            let r = unsafe {
                CM_Get_DevNode_PropertyW(
                    self.0,
                    key,
                    &mut kind,
                    Some(buf.as_mut_ptr().cast()),
                    &mut size,
                    0,
                )
            };
            match r {
                CR_SUCCESS if kind == wanted => {
                    buf.truncate(size as usize / 2);
                    return Some(buf);
                }
                CR_BUFFER_SMALL => {}
                _ => return None,
            }
        }
    }

    pub fn string(self, key: &DEVPROPKEY) -> Option<String> {
        self.property(key, DEVPROP_TYPE_STRING).map(|b| text(&b))
    }

    pub fn strings(self, key: &DEVPROPKEY) -> Vec<String> {
        let all = self
            .property(key, DEVPROP_TYPE_STRING_LIST)
            .unwrap_or_default();
        split(&all)
    }
}

/// The texts of a list Windows gives in one piece.
fn split(list: &[u16]) -> Vec<String> {
    list.split(|u| *u == 0)
        .filter(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

/// The instance ids of a bus' devices, also of those that are not plugged in
/// now.
pub fn known(bus: &str) -> Vec<String> {
    let bus = wide(bus);
    let filter = PCWSTR(bus.as_ptr());
    loop {
        let mut len = 0;
        // SAFETY: a text with its end; writes the one number.
        let r = unsafe {
            CM_Get_Device_ID_List_SizeW(&mut len, filter, CM_GETIDLIST_FILTER_ENUMERATOR)
        };
        let mut list = vec![0; len as usize];
        if r != CR_SUCCESS || list.is_empty() {
            return Vec::new();
        }
        // SAFETY: writes into the buffer, whose length it is told.
        let r =
            unsafe { CM_Get_Device_ID_ListW(filter, &mut list, CM_GETIDLIST_FILTER_ENUMERATOR) };
        match r {
            CR_SUCCESS => return split(&list),
            CR_BUFFER_SMALL => {}
            _ => return Vec::new(),
        }
    }
}
