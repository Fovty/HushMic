// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The microphone as a USB device: USB Audio 1.0, full speed, one channel,
//! 48 kHz, 16 bits, with a mute and a volume. What it says about itself, and
//! its answers to the control requests.
//!
//! USB Audio 1.0 and full speed because Windows' driver for it
//! (`usbaudio.sys`) takes the time of a sound from the frame number of each
//! transfer, which usbip-win2 0.9.8.1 passes on: programs then see when it
//! was recorded.

/// pid.codes, which gives ids to open source projects.
pub const VENDOR: u16 = 0x1209;
/// Two of the ids pid.codes keeps for tests: HushMic's own microphone, and
/// the one that plays the part of a real microphone in tests. They are not
/// unique, and not for use outside of tests.
pub const PRODUCT: u16 = 0x0001;
pub const TEST_PRODUCT: u16 = 0x0002;
/// To be raised with every change of a descriptor: Windows remembers what a
/// device of the same ids and release looked like.
const RELEASE: u16 = 0x0100;

/// Samples a second.
pub const RATE: u32 = 48_000;
/// Bytes of one packet: a frame (1 ms) of 16-bit samples.
pub const FRAME_BYTES: usize = 96;
/// The endpoint the sound comes from.
pub const SOUND: u8 = 0x81;
pub const INTERFACES: u8 = 2;

/// The volume's range, in 1/256 dB, as USB counts it: 48 dB down to 0.
const VOLUME_MIN: i16 = -48 * 256;
const VOLUME_MAX: i16 = 0;
const VOLUME_STEP: i16 = 256;
/// "Silence" instead of a number of decibels.
const VOLUME_OFF: i16 = i16::MIN;

#[rustfmt::skip]
const CONFIGURATION: [u8; 109] = [
    // The configuration: 109 bytes, 2 interfaces, powered by the bus, 100 mA.
    9, 2, 109, 0, INTERFACES, 1, 0, 0x80, 50,
    // Interface 0: control of a sound device, no endpoint.
    9, 4, 0, 0, 0, 1, 1, 0, 0,
    //   Its header: USB Audio 1.00, 39 bytes in all, one sound interface: 1.
    9, 0x24, 1, 0x00, 0x01, 39, 0, 1, 1,
    //   Terminal 1: a microphone, one channel.
    12, 0x24, 2, 1, 0x01, 0x02, 0, 1, 0, 0, 0, 0,
    //   Unit 2, behind terminal 1: mute and volume of the whole.
    9, 0x24, 6, 2, 1, 1, 0x03, 0, 0,
    //   Terminal 3, behind unit 2: to the computer.
    9, 0x24, 3, 3, 0x01, 0x01, 0, 2, 0,
    // Interface 1, setting 0: nobody listens, no endpoint.
    9, 4, 1, 0, 0, 1, 2, 0, 0,
    // Interface 1, setting 1: the sound.
    9, 4, 1, 1, 1, 1, 2, 0, 0,
    //   From terminal 3, a delay of one frame, PCM.
    7, 0x24, 1, 3, 1, 1, 0,
    //   One channel, 2 bytes a sample, 16 bits, one rate: 48000 Hz.
    11, 0x24, 2, 1, 1, 2, 16, 1, 0x80, 0xBB, 0x00,
    //   Endpoint 0x81: isochronous, in step with the bus, 96 bytes a frame.
    9, 5, SOUND, 0x0D, FRAME_BYTES as u8, 0, 1, 0, 0,
    //   It has no controls of its own.
    7, 0x25, 1, 0, 0, 0, 0,
];

/// The device refuses the request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stall;

/// What a control request brings back, and how it changed the device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
    /// So many bytes of the answer.
    Answer(usize),
    /// The sound interface has this setting now: 1 when Windows wants sound.
    Setting(u8),
}

/// The longest answer is a text of 126 letters.
pub type Answer = [u8; 256];

pub struct Device {
    descriptor: [u8; 18],
    /// Maker, name and serial number, ready to be sent.
    texts: [Vec<u8>; 3],
    configured: u8,
    setting: u8,
    pub level: Level,
}

/// A string descriptor, cut to the length USB allows.
fn text(s: &str) -> Vec<u8> {
    let units: Vec<u8> = s
        .encode_utf16()
        .take(126)
        .flat_map(|u| u.to_le_bytes())
        .collect();
    [&[units.len() as u8 + 2, 3][..], &units].concat()
}

impl Device {
    /// `serial` keeps the device apart from others of its kind: the same one
    /// is the same microphone for Windows, with the settings it had.
    pub fn new(name: &str, serial: &str, product: u16) -> Device {
        let [v, w] = VENDOR.to_le_bytes();
        let [p, q] = product.to_le_bytes();
        let [r, s] = RELEASE.to_le_bytes();
        Device {
            // USB 2.0, its class said by the interfaces, control transfers
            // of 64 bytes; ids; texts 1 to 3; one configuration.
            descriptor: [18, 1, 0, 2, 0, 0, 0, 64, v, w, p, q, r, s, 1, 2, 3, 1],
            texts: [text("HushMic"), text(name), text(serial)],
            configured: 0,
            setting: 0,
            level: Level::default(),
        }
    }

    pub fn descriptor(&self) -> &[u8; 18] {
        &self.descriptor
    }

    /// Answers a control request. `data` is what came with it.
    pub fn control(
        &mut self,
        setup: &[u8; 8],
        data: &[u8],
        answer: &mut Answer,
    ) -> Result<Done, Stall> {
        let value = u16::from_le_bytes([setup[2], setup[3]]);
        let index = u16::from_le_bytes([setup[4], setup[5]]);
        let room = u16::from_le_bytes([setup[6], setup[7]]) as usize;
        let mut say = |bytes: &[u8]| {
            let n = bytes.len().min(room);
            answer[..n].copy_from_slice(&bytes[..n]);
            Ok(Done::Answer(n))
        };
        match (setup[0], setup[1]) {
            // The state of the device, an interface, an endpoint: nothing
            // special.
            (0x80..=0x82, 0) => say(&[0, 0]),
            // An endpoint goes on after a fault. It never has one.
            (0x02, 1) if value == 0 => Ok(Done::Answer(0)),
            // The address: the bus is not a real one.
            (0x00, 5) => Ok(Done::Answer(0)),
            (0x80, 6) => match (value >> 8, value & 0xFF) {
                (1, 0) => say(&self.descriptor),
                (2, 0) => say(&CONFIGURATION),
                // The languages: English (United States).
                (3, 0) => say(&[4, 3, 0x09, 0x04]),
                (3, n) => say(self.texts.get(n as usize - 1).ok_or(Stall)?),
                // What only a faster device has, among others.
                _ => Err(Stall),
            },
            (0x80, 8) => say(&[self.configured]),
            (0x00, 9) if value <= 1 => {
                self.configured = value as u8;
                self.setting = 0;
                Ok(Done::Setting(0))
            }
            (0x81, 10) => match index {
                0 => say(&[0]),
                1 => say(&[self.setting]),
                _ => Err(Stall),
            },
            (0x01, 11) => match (index, value) {
                (0, 0) => Ok(Done::Answer(0)),
                (1, 0..=1) => {
                    self.setting = value as u8;
                    Ok(Done::Setting(self.setting))
                }
                _ => Err(Stall),
            },
            // Mute and volume: unit 2 behind interface 0, the whole device
            // (channel 0).
            (0xA1, ask) if index == 0x0200 => match (value, ask) {
                (0x0100, 0x81) => say(&[self.level.mute as u8]),
                (0x0200, 0x81) => say(&self.level.volume.to_le_bytes()),
                (0x0200, 0x82) => say(&VOLUME_MIN.to_le_bytes()),
                (0x0200, 0x83) => say(&VOLUME_MAX.to_le_bytes()),
                (0x0200, 0x84) => say(&VOLUME_STEP.to_le_bytes()),
                _ => Err(Stall),
            },
            (0x21, 0x01) if index == 0x0200 => match (value, data) {
                (0x0100, [on]) => {
                    self.level.mute = *on != 0;
                    Ok(Done::Answer(0))
                }
                (0x0200, [low, high]) => {
                    let v = i16::from_le_bytes([*low, *high]);
                    self.level.volume = match v {
                        VOLUME_OFF => v,
                        v => v.clamp(VOLUME_MIN, VOLUME_MAX),
                    };
                    Ok(Done::Answer(0))
                }
                _ => Err(Stall),
            },
            // The rate, asked at the endpoint. It cannot be changed, and the
            // descriptors say so; a driver that asks anyway hears it.
            (0xA2, 0x81) if (value, index) == (0x0100, SOUND.into()) => {
                say(&RATE.to_le_bytes()[..3])
            }
            (0x22, 0x01) if (value, index) == (0x0100, SOUND.into()) => {
                match data == &RATE.to_le_bytes()[..3] {
                    true => Ok(Done::Answer(0)),
                    false => Err(Stall),
                }
            }
            _ => Err(Stall),
        }
    }
}

/// The mute and the volume Windows sets, for this microphone alone. Windows
/// leaves both to a device that has them, so they are applied here.
#[derive(Clone, Debug, Default)]
pub struct Level {
    mute: bool,
    /// 1/256 dB.
    volume: i16,
    /// What the last sample was multiplied with. None: no sample yet.
    gain: Option<f32>,
}

/// A change is spread over 1 ms, so that it does not click.
const RAMP: usize = 48;

impl Level {
    fn target(&self) -> f32 {
        match self.volume {
            _ if self.mute => 0.0,
            VOLUME_OFF => 0.0,
            v => 10f32.powf(v as f32 / 256.0 / 20.0),
        }
    }

    pub fn apply(&mut self, samples: &mut [i16]) {
        if samples.is_empty() {
            return;
        }
        let to = self.target();
        let from = self.gain.unwrap_or(to);
        self.gain = Some(to);
        let changing = if from == to {
            0
        } else {
            RAMP.min(samples.len())
        };
        let (ramp, rest) = samples.split_at_mut(changing);
        for (i, s) in ramp.iter_mut().enumerate() {
            let g = from + (to - from) * (i + 1) as f32 / changing as f32;
            *s = (*s as f32 * g).round() as i16;
        }
        if to == 0.0 {
            rest.fill(0);
        } else if to != 1.0 {
            for s in rest {
                *s = (*s as f32 * to).round() as i16;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device() -> Device {
        Device::new("HushMic", "HM0123456789", PRODUCT)
    }

    /// Bytes as the USB documents write them.
    fn hex(s: &str) -> Vec<u8> {
        let byte = |b: &str| u8::from_str_radix(b, 16).unwrap();
        s.split_whitespace().map(byte).collect()
    }

    fn ask(d: &mut Device, setup: [u8; 8], data: &[u8]) -> Result<Vec<u8>, Stall> {
        let mut answer = [0; 256];
        Ok(match d.control(&setup, data, &mut answer)? {
            Done::Answer(n) => answer[..n].to_vec(),
            Done::Setting(s) => vec![s],
        })
    }

    #[test]
    fn the_descriptors_byte_for_byte() {
        let mut d = device();
        let whole = hex("12 01 00 02 00 00 00 40 09 12 01 00 00 01 01 02 03 01");
        assert_eq!(ask(&mut d, [0x80, 6, 0, 1, 0, 0, 18, 0], &[]), Ok(whole));
        let whole = hex("09 02 6D 00 02 01 00 80 32
             09 04 00 00 00 01 01 00 00
             09 24 01 00 01 27 00 01 01
             0C 24 02 01 01 02 00 01 00 00 00 00
             09 24 06 02 01 01 03 00 00
             09 24 03 03 01 01 00 02 00
             09 04 01 00 00 01 02 00 00
             09 04 01 01 01 01 02 00 00
             07 24 01 03 01 01 00
             0B 24 02 01 01 02 10 01 80 BB 00
             09 05 81 0D 60 00 01 00 00
             07 25 01 00 00 00 00");
        assert_eq!(whole.len(), 109);
        let all = [0x80, 6, 0, 2, 0, 0, 109, 0];
        assert_eq!(ask(&mut d, all, &[]), Ok(whole.clone()));
        // Windows asks for the first nine bytes before it knows the length,
        // and for more than there is.
        let head = [0x80, 6, 0, 2, 0, 0, 9, 0];
        assert_eq!(ask(&mut d, head, &[]), Ok(whole[..9].to_vec()));
        let more = [0x80, 6, 0, 2, 0, 0, 0xFF, 0];
        assert_eq!(ask(&mut d, more, &[]), Ok(whole.clone()));
        // Every part is as long as it says, and the sound control's parts
        // as long as their header says.
        let mut at = 0;
        let mut control = 0;
        while at < whole.len() {
            let part = &whole[at..at + whole[at] as usize];
            if part[1] == 0x24 && at < 9 + 9 + 39 {
                control += part.len();
            }
            at += part.len();
        }
        assert_eq!((at, control), (whole.len(), 0x27));
    }

    #[test]
    fn its_texts() {
        let mut d = Device::new("HushMic Test Microphone", "HMABCDEF0123", TEST_PRODUCT);
        let mut say = |n: u8| ask(&mut d, [0x80, 6, n, 3, 9, 4, 0xFF, 0], &[]);
        assert_eq!(say(0), Ok(hex("04 03 09 04")));
        assert_eq!(
            say(1),
            Ok(hex("10 03 48 00 75 00 73 00 68 00 4D 00 69 00 63 00"))
        );
        for (n, text) in [(2, "HushMic Test Microphone"), (3, "HMABCDEF0123")] {
            let b = say(n).unwrap();
            assert_eq!((b[0] as usize, b[1]), (b.len(), 3));
            let units: Vec<u16> = b[2..]
                .chunks(2)
                .map(|u| u16::from_le_bytes([u[0], u[1]]))
                .collect();
            assert_eq!(String::from_utf16(&units).unwrap(), text);
        }
        assert_eq!(say(4), Err(Stall));
        // Microsoft's own question, which a device need not know.
        assert_eq!(say(0xEE), Err(Stall));
        assert_eq!(d.descriptor()[8..12], [0x09, 0x12, 0x02, 0x00]);
        // As long as USB allows, not longer.
        assert_eq!(text(&"x".repeat(300)).len(), 254);
    }

    #[test]
    fn it_can_be_set_up_and_switched() {
        let mut d = device();
        assert_eq!(ask(&mut d, [0x80, 8, 0, 0, 0, 0, 1, 0], &[]), Ok(vec![0]));
        assert_eq!(ask(&mut d, [0, 5, 3, 0, 0, 0, 0, 0], &[]), Ok(vec![]));
        let mut done = |setup: [u8; 8]| d.control(&setup, &[], &mut [0; 256]);
        assert_eq!(done([0, 9, 1, 0, 0, 0, 0, 0]), Ok(Done::Setting(0)));
        assert_eq!(done([1, 11, 1, 0, 1, 0, 0, 0]), Ok(Done::Setting(1)));
        // There is no other configuration, interface or setting.
        assert_eq!(done([0, 9, 2, 0, 0, 0, 0, 0]), Err(Stall));
        assert_eq!(done([1, 11, 2, 0, 1, 0, 0, 0]), Err(Stall));
        assert_eq!(done([1, 11, 1, 0, 0, 0, 0, 0]), Err(Stall));
        assert_eq!(done([1, 11, 0, 0, 2, 0, 0, 0]), Err(Stall));
        assert_eq!(done([1, 11, 0, 0, 0, 0, 0, 0]), Ok(Done::Answer(0)));
        // An endpoint that is told to go on.
        assert_eq!(done([2, 1, 0, 0, 0x81, 0, 0, 0]), Ok(Done::Answer(0)));
        assert_eq!(ask(&mut d, [0x80, 8, 0, 0, 0, 0, 1, 0], &[]), Ok(vec![1]));
        let setting = |n: u8| [0x81, 10, 0, 0, n, 0, 1, 0];
        assert_eq!(ask(&mut d, setting(0), &[]), Ok(vec![0]));
        assert_eq!(ask(&mut d, setting(1), &[]), Ok(vec![1]));
        assert_eq!(ask(&mut d, setting(2), &[]), Err(Stall));
        // Set up anew, the sound is off.
        assert_eq!(ask(&mut d, [0, 9, 1, 0, 0, 0, 0, 0], &[]), Ok(vec![0]));
        assert_eq!(ask(&mut d, setting(1), &[]), Ok(vec![0]));
        for state in [0x80, 0x81, 0x82] {
            let r = ask(&mut d, [state, 0, 0, 0, 0, 0, 2, 0], &[]);
            assert_eq!(r, Ok(vec![0, 0]));
        }
        // What only faster devices have, what a maker might ask, nonsense.
        for unknown in [
            [0x80, 6, 0, 6, 0, 0, 10, 0],
            [0x80, 6, 0, 15, 0, 0, 5, 0],
            [0x80, 6, 1, 2, 0, 0, 9, 0],
            [0xC0, 0x20, 0, 0, 4, 0, 40, 0],
            [0x00, 3, 1, 0, 0, 0, 0, 0],
            [0xFF; 8],
            [0; 8],
        ] {
            assert_eq!(ask(&mut d, unknown, &[]), Err(Stall), "{unknown:x?}");
        }
    }

    #[test]
    fn mute_and_volume_are_there_to_be_set() {
        let mut d = device();
        let get = |what: u8, control: u8, room: u8| [0xA1, what, 0, control, 0, 2, room, 0];
        let set = |control: u8, room: u8| [0x21, 1, 0, control, 0, 2, room, 0];
        assert_eq!(ask(&mut d, get(0x81, 1, 1), &[]), Ok(vec![0]));
        assert_eq!(ask(&mut d, get(0x81, 2, 2), &[]), Ok(hex("00 00")));
        assert_eq!(ask(&mut d, get(0x82, 2, 2), &[]), Ok(hex("00 D0")));
        assert_eq!(ask(&mut d, get(0x83, 2, 2), &[]), Ok(hex("00 00")));
        assert_eq!(ask(&mut d, get(0x84, 2, 2), &[]), Ok(hex("00 01")));
        assert_eq!(ask(&mut d, set(1, 1), &[1]), Ok(vec![]));
        assert_eq!(ask(&mut d, get(0x81, 1, 1), &[]), Ok(vec![1]));
        assert_eq!(ask(&mut d, set(2, 2), &hex("00 F4")), Ok(vec![]));
        assert_eq!(ask(&mut d, get(0x81, 2, 2), &[]), Ok(hex("00 F4")));
        // Out of range, "silence", and requests with too little in them.
        assert_eq!(ask(&mut d, set(2, 2), &hex("00 10")), Ok(vec![]));
        assert_eq!(ask(&mut d, get(0x81, 2, 2), &[]), Ok(hex("00 00")));
        assert_eq!(ask(&mut d, set(2, 2), &hex("00 80")), Ok(vec![]));
        assert_eq!(ask(&mut d, get(0x81, 2, 2), &[]), Ok(hex("00 80")));
        assert_eq!(ask(&mut d, set(2, 2), &[1]), Err(Stall));
        assert_eq!(ask(&mut d, set(1, 1), &[]), Err(Stall));
        assert_eq!(ask(&mut d, set(3, 1), &[1]), Err(Stall));
        // One channel of its own, another unit.
        assert_eq!(ask(&mut d, [0xA1, 0x81, 1, 2, 0, 2, 2, 0], &[]), Err(Stall));
        assert_eq!(ask(&mut d, [0xA1, 0x81, 0, 2, 0, 3, 2, 0], &[]), Err(Stall));
        // The rate can be asked for, not changed.
        let rate = |what: u8, way: u8| [way, what, 0, 1, 0x81, 0, 3, 0];
        let d = &mut d;
        assert_eq!(ask(d, rate(0x81, 0xA2), &[]), Ok(hex("80 BB 00")));
        assert_eq!(ask(d, rate(1, 0x22), &hex("80 BB 00")), Ok(vec![]));
        assert_eq!(ask(d, rate(1, 0x22), &hex("44 AC 00")), Err(Stall));
    }

    #[test]
    fn windows_mute_silences_it_and_the_volume_counts() {
        let mut d = device();
        let hear = |d: &mut Device| {
            let mut s = [10_000i16; 480];
            d.level.apply(&mut s);
            s
        };
        // As it came, to the bit.
        assert_eq!(hear(&mut d), [10_000; 480]);
        ask(&mut d, [0x21, 1, 0, 1, 0, 2, 1, 0], &[1]).unwrap();
        let s = hear(&mut d);
        // Away within one millisecond, without a jump, and silent then.
        assert!(s.windows(2).all(|w| w[0] >= w[1] && w[0] - w[1] < 250));
        assert_eq!((s[0], &s[47..]), (9792, &[0; 433][..]));
        assert_eq!(hear(&mut d), [0; 480]);
        ask(&mut d, [0x21, 1, 0, 1, 0, 2, 1, 0], &[0]).unwrap();
        let s = hear(&mut d);
        assert_eq!((s[0], s[46] < 10_000, s[47]), (208, true, 10_000));
        // 12 dB less are a quarter (3.98).
        ask(&mut d, [0x21, 1, 0, 2, 0, 2, 2, 0], &hex("00 F4")).unwrap();
        hear(&mut d);
        assert_eq!(hear(&mut d), [2512; 480]);
        ask(&mut d, [0x21, 1, 0, 2, 0, 2, 2, 0], &hex("00 80")).unwrap();
        hear(&mut d);
        assert_eq!(hear(&mut d), [0; 480]);
        // Muted before the first sound: not a single sample of it.
        let mut d = device();
        ask(&mut d, [0x21, 1, 0, 1, 0, 2, 1, 0], &[1]).unwrap();
        assert_eq!(hear(&mut d), [0; 480]);
        d.level.apply(&mut []);
        assert_eq!(hear(&mut d), [0; 480]);
    }
}
