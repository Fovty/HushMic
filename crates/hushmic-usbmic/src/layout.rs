// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The requests usbip-win2's virtual host controller takes, byte by byte
//! (`include/usbip/vhci.h` at the tag `v.0.9.8.1`).
//!
//! The structures changed with nearly every release, and the driver takes a
//! request only if its `size` is what its own compiler counted. So a wrong
//! size does no harm, and the size it takes tells which release it is.
//!
//! The table of releases follows airhand-dock (`usbip_win2/layout.rs`,
//! MIT License, Copyright (c) 2026 sqlpxc).

/// The one release HushMic speaks to: the first with both a low-latency
/// receive path that works and frame numbers Windows can use.
pub const RELEASE: &str = "0.9.8.1";

/// Where a device is to be found: three texts, always in this order and with
/// this much room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub bus_id: String,
    pub service: String,
    pub host: String,
}
const ROOMS: [usize; 3] = [32, 32, 1025];

impl Location {
    fn write(&self, b: &mut [u8]) {
        let mut at = 0;
        for (text, room) in [&self.bus_id, &self.service, &self.host]
            .into_iter()
            .zip(ROOMS)
        {
            let n = text.len().min(room - 1);
            b[at..at + n].copy_from_slice(&text.as_bytes()[..n]);
            at += room;
        }
    }

    fn read(b: &[u8]) -> Location {
        let mut at = 0;
        let [bus_id, service, host] = ROOMS.map(|room| {
            let text = &b[at..at + room];
            at += room;
            let end = text.iter().position(|c| *c == 0).unwrap_or(room);
            String::from_utf8_lossy(&text[..end]).into_owned()
        });
        Location {
            bus_id,
            service,
            host,
        }
    }
}

/// A request that starts with its own size.
fn sized(size: usize) -> Vec<u8> {
    let mut b = vec![0; size];
    b[..4].copy_from_slice(&(size as u32).to_le_bytes());
    b
}

fn number(b: &[u8], at: usize) -> i32 {
    i32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// `plugin_hardware`: attach the device at `at`. The driver's serial number
/// field stays empty: with one in it the driver would put its own in place
/// of the device's.
pub fn plug_in(at: &Location) -> Vec<u8> {
    let mut b = sized(1124);
    at.write(&mut b[12..]);
    // `wsk_events`, the low-latency receive path. The other one can bring
    // Windows down (usbip-win2 issue 209).
    b[1120] = 1;
    b
}

/// The hub port the driver answers with, and how much it writes for that.
pub const PLUGGED: usize = 8;
pub fn plugged(b: &[u8]) -> i32 {
    number(b, 4)
}

/// `plugout_hardware`. Not for 0 or less: that means every port.
pub fn plug_out(port: i32) -> Vec<u8> {
    let mut b = sized(8);
    b[4..].copy_from_slice(&port.to_le_bytes());
    b
}

/// `stop_attach_attempts`: no more tries to get the device at `at` back.
/// All three texts must be there: with none of them every program's
/// attempts end, and with one or two the driver only checks the size and
/// says no, which is a question without an effect.
pub fn stop_attempts(at: &Location) -> Vec<u8> {
    let mut b = sized(1108);
    at.write(&mut b[12..]);
    b
}

/// How long a line of the list of devices is, in each release that had
/// another length, newest first.
pub const ROWS: [usize; 3] = [ROW, 1128, 1108];
/// The one of [`RELEASE`].
pub const ROW: usize = 1132;

/// `get_imported_devices`: the size says one line, the buffer holds more.
/// 255 ports are the most a controller has.
pub fn list(row: usize) -> Vec<u8> {
    let mut b = vec![0; 4 + 255 * row];
    b[..4].copy_from_slice(&(4 + row as u32).to_le_bytes());
    b
}

/// A device that hangs on the controller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub port: i32,
    pub at: Location,
}

/// The answer to [`list`] for [`ROW`].
pub fn rows(b: &[u8]) -> Vec<Row> {
    let (lines, _) = b.get(4..).unwrap_or_default().as_chunks::<ROW>();
    lines
        .iter()
        .map(|l| Row {
            port: number(l, 0),
            at: Location::read(&l[8..]),
        })
        .filter(|r| r.port > 0)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// The driver's header, as a C++ compiler lays it out: a base class is
    /// like a first member.
    #[repr(C)]
    struct ImportedDeviceLocation {
        port: i32,
        location_hash: u32,
        busid: [u8; 32],
        service: [u8; 32],
        host: [u8; 1025],
    }
    #[repr(C)]
    struct ImportedDeviceProperties {
        devid: u32,
        speed: i32,
        vendor: u16,
        product: u16,
        serial: [u8; 16],
        iserial: u8,
        wsk_events: bool,
    }
    #[repr(C)]
    struct ImportedDevice {
        location: ImportedDeviceLocation,
        properties: ImportedDeviceProperties,
    }
    #[repr(C)]
    struct PluginHardware {
        size: u32,
        location: ImportedDeviceLocation,
        serial: [u8; 16],
        wsk_events: bool,
    }
    #[repr(C)]
    struct StopAttachAttempts {
        size: u32,
        location: ImportedDeviceLocation,
        count: i32,
    }

    #[test]
    fn the_requests_are_as_long_as_the_header_says() {
        assert_eq!(size_of::<PluginHardware>(), 1124);
        assert_eq!(size_of::<StopAttachAttempts>(), 1108);
        assert_eq!(size_of::<ImportedDevice>(), ROW);
        assert_eq!(offset_of!(PluginHardware, location.port), 4);
        assert_eq!(offset_of!(PluginHardware, location.busid), 12);
        assert_eq!(offset_of!(PluginHardware, wsk_events), 1120);
        assert_eq!(offset_of!(StopAttachAttempts, location.busid), 12);
        assert_eq!(offset_of!(ImportedDevice, location.busid), 8);
        assert_eq!(offset_of!(ImportedDeviceLocation, service), 40);
        assert_eq!(offset_of!(ImportedDeviceLocation, host), 72);
    }

    fn somewhere() -> Location {
        Location {
            bus_id: "hushmic".into(),
            service: "48740".into(),
            host: "127.0.0.1".into(),
        }
    }

    #[test]
    fn the_requests_say_what_they_should() {
        let b = plug_in(&somewhere());
        assert_eq!(
            (b.len(), &b[..12]),
            (1124, &[100, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0][..])
        );
        assert_eq!(b[12..20], *b"hushmic\0");
        assert_eq!(b[44..50], *b"48740\0");
        assert_eq!(b[76..86], *b"127.0.0.1\0");
        // No serial number, low latency.
        assert_eq!(b[1101..], [&[0; 19][..], &[1, 0, 0, 0]].concat());

        let b = stop_attempts(&somewhere());
        assert_eq!((b.len(), number(&b, 0)), (1108, 1108));
        assert_eq!(Location::read(&b[12..]), somewhere());
        assert_eq!(plug_out(3), [8, 0, 0, 0, 3, 0, 0, 0]);
        // Too long a text is cut and keeps its end.
        let long = Location {
            bus_id: "x".repeat(40),
            ..somewhere()
        };
        let b = plug_in(&long);
        assert_eq!((b[42], b[43], b[44]), (b'x', 0, b'4'));
    }

    #[test]
    fn the_list_is_read_line_by_line() {
        let mut b = list(ROW);
        assert_eq!((b.len(), number(&b, 0)), (4 + 255 * 1132, 1136));
        for (line, port) in [(0, 2), (1, 0), (2, 7)] {
            let l = &mut b[4 + line * ROW..][..ROW];
            l[..4].copy_from_slice(&i32::to_le_bytes(port));
            somewhere().write(&mut l[8..]);
        }
        let found = rows(&b[..4 + 3 * ROW]);
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].port, found[1].port), (2, 7));
        assert_eq!(found[0].at, somewhere());
        assert_eq!(rows(&b[..4]), []);
        assert_eq!(rows(&[]), []);
        assert_eq!(rows(&b[..4 + ROW - 1]), []);
    }
}
