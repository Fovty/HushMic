// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! A USB microphone that exists only in software: Windows sees a device
//! called HushMic, and what it "hears" comes from the program that has it.
//! The device side of USB/IP, spoken to the signed usbip-win2 driver on the
//! same computer.
//!
//! [`Mic`] is the device: there while the value lives. [`driver`] says
//! whether the driver is there, and installs it.
#![cfg_attr(not(windows), allow(dead_code))]

use std::fmt;

mod clock;
mod device;
#[cfg(windows)]
pub mod driver;
mod layout;
mod session;
#[cfg(windows)]
mod win;
mod wire;

pub use session::{Counts, Question};
#[cfg(windows)]
pub use win::Mic;

/// Where the microphone's sound comes from.
pub trait Source: Send {
    /// A program opened the microphone (true), or the last one closed it.
    /// Called on the sound thread: be quick.
    fn listened(&mut self, on: bool);
    /// The next piece, 48 kHz mono, asked for as the device's clock says:
    /// some milliseconds' worth at a time. Always fill all of it (zeros when
    /// there is nothing).
    fn fill(&mut self, out: &mut [i16]);
}

/// Which microphone it is, for Windows and for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    /// Its name. Windows lists it as "Microphone (name)".
    pub name: String,
    /// Its USB product id.
    pub product: u16,
}

impl Default for Identity {
    /// HushMic's own microphone.
    fn default() -> Identity {
        Identity {
            name: "HushMic".into(),
            product: device::PRODUCT,
        }
    }
}

impl Identity {
    /// A microphone that plays the part of a real one in tests. Another
    /// product id than HushMic's own: that one HushMic never offers as a
    /// microphone to clean.
    pub fn test() -> Identity {
        Identity {
            name: "HushMic Test Microphone".into(),
            product: device::TEST_PRODUCT,
        }
    }

    /// What its instance ids in Windows' tree of devices start with.
    pub fn hardware(&self) -> String {
        format!(r"USB\VID_{:04X}&PID_{:04X}", device::VENDOR, self.product)
    }

    fn instance(&self, serial: &str) -> String {
        format!(r"{}\{serial}", self.hardware())
    }

    /// Its serial number: the name in capitals, letters and digits only.
    /// Windows keeps a microphone's settings by it and its place as the
    /// default, so it stays the same for good. The `nth` of the same name at
    /// the same time (1 is the first) has another one, and Windows calls it
    /// "Microphone (2- HushMic)".
    fn serial(&self, nth: u32) -> String {
        let good = |c: &char| c.is_ascii_alphanumeric();
        let mut s: String = self.name.chars().filter(good).take(20).collect();
        s.make_ascii_uppercase();
        if s.is_empty() {
            s.push_str("MIC");
        }
        if nth > 1 {
            s.push_str(&format!("-{nth}"));
        }
        s
    }
}

#[derive(Debug)]
pub enum Error {
    /// The driver is not installed, or it is being installed or taken away
    /// at this moment.
    NoDriver,
    /// It is, and Windows wants a restart first.
    Restart,
    /// It is another version than the ones we know how to speak to.
    Version(String),
    /// Another reason.
    Io(std::io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NoDriver => write!(f, "the usbip-win2 driver is not installed"),
            Error::Restart => write!(f, "the usbip-win2 driver needs a restart of Windows"),
            Error::Version(v) => write!(f, "usbip-win2 {v} is not a version HushMic knows"),
            Error::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Error {
        Error::Io(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows keeps a microphone's settings by its instance id: a change
    /// here makes HushMic a new device for everybody who has it.
    #[test]
    fn the_serial_number_stays_the_same_for_good() {
        let own = Identity::default();
        assert_eq!(own.serial(1), "HUSHMIC");
        assert_eq!(own.serial(2), "HUSHMIC-2");
        assert_eq!(own.instance("HUSHMIC"), r"USB\VID_1209&PID_0001\HUSHMIC");
        let test = Identity::test();
        assert_eq!(test.serial(1), "HUSHMICTESTMICROPHON");
        assert_eq!(test.hardware(), r"USB\VID_1209&PID_0002");
    }

    /// Letters and digits are all that every part of Windows takes there.
    #[test]
    fn any_name_gives_a_serial_number() {
        let serial = |name: &str| {
            let name = name.to_string();
            Identity { name, product: 1 }.serial(1)
        };
        assert_eq!(serial("Büro, links (2)"), "BROLINKS2");
        assert_eq!(serial("麦克风"), "MIC");
        assert_eq!(serial(""), "MIC");
        assert_eq!(serial(&"a".repeat(300)).len(), 20);
    }
}
