// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! USB/IP on the wire, protocol 1.1.1: what the driver asks and what a
//! device answers. Every number is big-endian, except the eight SETUP
//! bytes, which keep USB's own order.
//!
//! Written after Linux' `Documentation/usb/usbip_protocol.rst` and
//! usbip-win2's `include/usbip/proto.h` and `proto_op.h`.

use std::fmt;

/// In front of every request and every answer once the device is imported.
pub const HEADER: usize = 48;
/// Behind an isochronous transfer: one for each of its packets.
pub const PACKET: usize = 16;
/// A bus id's room.
pub const BUS_ID: usize = 32;
/// The import's question, and its answer when the device is there.
pub const IMPORT: usize = 8 + BUS_ID;
pub const IMPORTED: usize = 8 + 256 + BUS_ID + 24;

const VERSION: u16 = 0x0111;
const REQ_IMPORT: u16 = 0x8003;
const REP_IMPORT: u16 = 0x0003;
const CMD_SUBMIT: u32 = 1;
const CMD_UNLINK: u32 = 2;
const RET_SUBMIT: u32 = 3;
const RET_UNLINK: u32 = 4;

/// The most packets one transfer has, for the driver as for Linux.
const MAX_PACKETS: u32 = 1024;
/// The longest transfer taken. A control transfer has 64 KiB at most, and
/// Windows asks this device for some hundred bytes at a time.
const MAX_LENGTH: u32 = 1 << 18;

/// The status of a transfer: 0, or a Linux error number below it.
pub const STALL: i32 = -32;
/// A request that was taken back.
pub const TAKEN_BACK: i32 = -104;

/// The other side speaks something else: there is no way to go on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Broken(pub String);

impl fmt::Display for Broken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not USB/IP: {}", self.0)
    }
}

/// A transfer the driver asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Submit {
    pub seq: u32,
    /// The endpoint's address, with the direction bit (0x81: 1, in).
    pub endpoint: u8,
    pub length: u32,
    /// How many isochronous packets it has; 0 for every other transfer.
    pub packets: u32,
    pub setup: [u8; 8],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Submit(Submit),
    /// Takes back the request with the number `victim`.
    Unlink {
        seq: u32,
        victim: u32,
    },
}

/// One request with everything that belongs to it.
#[derive(Debug, PartialEq, Eq)]
pub struct Message<'a> {
    pub command: Command,
    /// What the driver sends along, for the direction out.
    pub data: &'a [u8],
    /// The isochronous packets' table, [`PACKET`] bytes each.
    pub packets: &'a [u8],
}

fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// The header's meaning, and how many bytes belong to the request with it.
fn parse(h: &[u8]) -> Result<(Command, usize, usize), Broken> {
    let seq = be32(h, 4);
    match be32(h, 0) {
        CMD_SUBMIT => {
            let (direction, number) = (be32(h, 12), be32(h, 16));
            if direction > 1 || number > 15 {
                return Err(Broken(format!("endpoint {number}, direction {direction}")));
            }
            let length = be32(h, 24);
            if length > MAX_LENGTH {
                return Err(Broken(format!("a transfer of {length} bytes")));
            }
            // Linux says 0 for a transfer without packets, usbip-win2 -1.
            let packets = match be32(h, 32) {
                u32::MAX => 0,
                n if n <= MAX_PACKETS => n,
                n => return Err(Broken(format!("a transfer of {n} packets"))),
            };
            let mut setup = [0; 8];
            setup.copy_from_slice(&h[40..48]);
            let s = Submit {
                seq,
                endpoint: number as u8 | (direction as u8) << 7,
                length,
                packets,
                setup,
            };
            let data = if direction == 0 { length as usize } else { 0 };
            Ok((Command::Submit(s), data, packets as usize * PACKET))
        }
        CMD_UNLINK => {
            let victim = be32(h, 20);
            Ok((Command::Unlink { seq, victim }, 0, 0))
        }
        c => Err(Broken(format!("request {c:#x}"))),
    }
}

/// What came in and is not worked off yet. A stream has no borders: a
/// request may come in pieces, and several at once.
#[derive(Default)]
pub struct Inbox {
    buf: Vec<u8>,
    /// Where the next request starts.
    at: usize,
}

impl Inbox {
    pub fn new() -> Inbox {
        Inbox {
            buf: Vec::with_capacity(8192),
            at: 0,
        }
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.drain(..self.at);
        self.at = 0;
        self.buf.extend_from_slice(bytes);
    }

    /// The next request, once all of it is there.
    pub fn next(&mut self) -> Result<Option<Message<'_>>, Broken> {
        let rest = &self.buf[self.at..];
        if rest.len() < HEADER {
            return Ok(None);
        }
        let (command, data, packets) = parse(rest)?;
        let Some(all) = rest.get(HEADER..HEADER + data + packets) else {
            return Ok(None);
        };
        self.at += HEADER + data + packets;
        let (data, packets) = all.split_at(data);
        Ok(Some(Message {
            command,
            data,
            packets,
        }))
    }
}

/// Where an isochronous packet lies in the driver's buffer, and its room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet {
    pub offset: u32,
    pub length: u32,
}

/// The packets of a request's table.
pub fn packets(table: &[u8]) -> impl Iterator<Item = Packet> + '_ {
    table.as_chunks::<PACKET>().0.iter().map(|p| Packet {
        offset: be32(p, 0),
        length: be32(p, 4),
    })
}

fn put(out: &mut Vec<u8>, numbers: &[u32]) {
    for n in numbers {
        out.extend_from_slice(&n.to_be_bytes());
    }
}

/// The answer to a transfer without packets, with the data it brings in.
/// For the direction out, `length` is what was taken.
pub fn answer(out: &mut Vec<u8>, seq: u32, status: i32, length: usize, data: &[u8]) {
    put(out, &[RET_SUBMIT, seq, 0, 0, 0]);
    put(out, &[status as u32, length as u32, 0, 0, 0, 0, 0]);
    out.extend_from_slice(data);
}

/// The start of the answer to an isochronous transfer: the packets' data
/// follows without gaps, `length` bytes in all, then their table
/// ([`answer_packet`]).
pub fn answer_packets(out: &mut Vec<u8>, seq: u32, length: usize, frame: u32, count: usize) {
    put(out, &[RET_SUBMIT, seq, 0, 0, 0]);
    put(out, &[0, length as u32, frame, count as u32, 0, 0, 0]);
}

/// One line of the table: the driver compares the offsets with its own and
/// spreads the data out by them.
pub fn answer_packet(out: &mut Vec<u8>, p: Packet, length: u32) {
    put(out, &[p.offset, p.length, length, 0]);
}

/// A refused isochronous transfer: no data, but its whole table.
pub fn refuse_packets(out: &mut Vec<u8>, seq: u32, status: i32, table: &[u8]) {
    let count = (table.len() / PACKET) as u32;
    put(out, &[RET_SUBMIT, seq, 0, 0, 0]);
    put(out, &[status as u32, 0, 0, count, count, 0, 0]);
    for p in packets(table) {
        put(out, &[p.offset, p.length, 0, status as u32]);
    }
}

/// The answer to an [`Command::Unlink`].
pub fn answer_unlink(out: &mut Vec<u8>, seq: u32, status: i32) {
    put(out, &[RET_UNLINK, seq, 0, 0, 0, status as u32]);
    put(out, &[0, 0, 0, 0, 0, 0]);
}

/// The bus id an import asks for. None: it asks for something else.
pub fn import(question: &[u8; IMPORT]) -> Option<&[u8]> {
    let code = u16::from_be_bytes([question[2], question[3]]);
    let id = &question[8..];
    let end = id.iter().position(|b| *b == 0)?;
    (code == REQ_IMPORT).then_some(&id[..end])
}

/// "Yes, here it is": the device's record, after its device descriptor. The
/// driver goes on only if the bus id is the one it asked for.
pub fn imported(bus_id: &str, device: &[u8; 18], interfaces: u8) -> [u8; IMPORTED] {
    /// USB's "full speed", 12 Mbit/s.
    const FULL_SPEED: u32 = 2;
    let mut b = Vec::with_capacity(IMPORTED);
    b.extend_from_slice(&VERSION.to_be_bytes());
    b.extend_from_slice(&REP_IMPORT.to_be_bytes());
    put(&mut b, &[0]);
    for (text, room) in [(bus_id, 256), (bus_id, BUS_ID)] {
        let n = text.len().min(room - 1);
        b.extend_from_slice(&text.as_bytes()[..n]);
        b.resize(b.len() + room - n, 0);
    }
    // The bus and the device's number on it.
    put(&mut b, &[1, 2, FULL_SPEED]);
    // The descriptor has these little-endian: vendor, product, release.
    for at in [8, 10, 12] {
        b.extend_from_slice(&[device[at + 1], device[at]]);
    }
    // Class, subclass, protocol; the configuration in use, how many there
    // are, and the interfaces of this one.
    b.extend_from_slice(&[device[4], device[5], device[6], 1, device[17], interfaces]);
    let mut all = [0; IMPORTED];
    all.copy_from_slice(&b);
    all
}

/// "No."
pub fn refused() -> [u8; 8] {
    let [v, w] = VERSION.to_be_bytes();
    let [c, d] = REP_IMPORT.to_be_bytes();
    // 1: not available.
    [v, w, c, d, 0, 0, 0, 1]
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// What the driver sends for a transfer.
    pub fn submit(
        seq: u32,
        endpoint: u8,
        setup: [u8; 8],
        length: u32,
        data: &[u8],
        packets: &[Packet],
    ) -> Vec<u8> {
        let mut b = Vec::new();
        let (number, direction) = (u32::from(endpoint & 15), u32::from(endpoint >> 7));
        // usbip-win2 says -1 where there are no packets.
        let count = match packets.len() {
            0 => u32::MAX,
            n => n as u32,
        };
        put(&mut b, &[CMD_SUBMIT, seq, 0x0001_0002, direction, number]);
        put(&mut b, &[0, length, 0, count, 4]);
        b.extend_from_slice(&setup);
        b.extend_from_slice(data);
        for p in packets {
            put(&mut b, &[p.offset, p.length, 0, 0]);
        }
        b
    }

    pub fn unlink(seq: u32, victim: u32) -> Vec<u8> {
        let mut b = Vec::new();
        put(&mut b, &[CMD_UNLINK, seq, 0x0001_0002, 0, 0, victim]);
        b.resize(HEADER, 0);
        b
    }

    /// An answer, taken apart as the driver does it.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Reply {
        pub unlink: bool,
        pub seq: u32,
        pub status: i32,
        pub length: u32,
        pub frame: u32,
        pub errors: u32,
        pub data: Vec<u8>,
        /// Offset, room, length and status of each packet.
        pub packets: Vec<[u32; 4]>,
    }

    /// `asked` says for a number whether its transfer brings data in, and
    /// how many packets it has.
    pub fn replies(mut b: &[u8], asked: impl Fn(u32) -> (bool, usize)) -> Vec<Reply> {
        let mut all = Vec::new();
        while !b.is_empty() {
            let h: Vec<u32> = (0..HEADER / 4).map(|i| be32(b, i * 4)).collect();
            b = &b[HEADER..];
            assert_eq!(h[2..5], [0, 0, 0], "a device leaves these empty");
            assert!(h[0] == RET_SUBMIT || h[0] == RET_UNLINK, "{h:?}");
            let mut r = Reply {
                unlink: h[0] == RET_UNLINK,
                seq: h[1],
                status: h[5] as i32,
                length: h[6],
                frame: h[7],
                errors: h[9],
                data: Vec::new(),
                packets: Vec::new(),
            };
            assert_eq!(h[10..], [0, 0]);
            if !r.unlink {
                let (brings, packets) = asked(r.seq);
                assert_eq!(h[8] as usize, packets);
                let n = if brings { r.length as usize } else { 0 };
                let (data, rest) = b.split_at(n);
                r.data = data.to_vec();
                let (table, rest) = rest.split_at(packets * PACKET);
                let line = |p: &[u8; PACKET]| [0, 4, 8, 12].map(|at| be32(p, at));
                r.packets = table.as_chunks().0.iter().map(line).collect();
                b = rest;
            }
            all.push(r);
        }
        all
    }

    type Whole = (Command, Vec<u8>, Vec<Packet>);

    fn drain(inbox: &mut Inbox) -> Result<Vec<Whole>, Broken> {
        let mut all = Vec::new();
        while let Some(m) = inbox.next()? {
            all.push((m.command, m.data.to_vec(), packets(m.packets).collect()));
        }
        Ok(all)
    }

    #[test]
    fn requests_come_whole_in_pieces_and_several_at_once() {
        let two = [(0, 96), (96, 96)].map(|(offset, length)| Packet { offset, length });
        let mut stream = submit(1, 0, [0x21, 1, 0, 1, 0, 2, 1, 0], 1, &[1], &[]);
        stream.extend(submit(2, 0x81, [0; 8], 192, &[], &two));
        stream.extend(unlink(3, 2));
        let mut whole = Inbox::new();
        whole.push(&stream);
        let all = drain(&mut whole).unwrap();
        assert_eq!(all.len(), 3);
        let Command::Submit(s) = all[0].0 else {
            panic!("{all:?}")
        };
        assert_eq!((s.seq, s.endpoint, s.length, s.packets), (1, 0, 1, 0));
        assert_eq!(s.setup, [0x21, 1, 0, 1, 0, 2, 1, 0]);
        assert_eq!(all[0].1, [1]);
        let Command::Submit(s) = all[1].0 else {
            panic!("{all:?}")
        };
        assert_eq!((s.seq, s.endpoint, s.length, s.packets), (2, 0x81, 192, 2));
        assert_eq!(all[1].2, two);
        assert_eq!(all[2].0, Command::Unlink { seq: 3, victim: 2 });
        // The same in pieces of every size.
        for size in 1..stream.len() {
            let mut inbox = Inbox::new();
            let mut got = Vec::new();
            for piece in stream.chunks(size) {
                inbox.push(piece);
                got.extend(drain(&mut inbox).unwrap());
            }
            assert_eq!(got, all, "in pieces of {size}");
        }
    }

    #[test]
    fn what_no_driver_sends_ends_the_connection() {
        let good = submit(1, 0x81, [0; 8], 96, &[], &[]);
        for (at, value) in [
            (0, 5),
            (0, 0),
            (12, 2),
            (16, 16),
            (24, MAX_LENGTH + 1),
            (24, u32::MAX),
            (32, MAX_PACKETS + 1),
            (32, 0x8000_0000),
        ] {
            let mut bad = good.clone();
            bad[at..at + 4].copy_from_slice(&u32::to_be_bytes(value));
            let mut inbox = Inbox::new();
            inbox.push(&bad);
            assert!(inbox.next().is_err(), "{value:#x} at {at}");
        }
        // The largest of everything is still taken.
        let mut inbox = Inbox::new();
        let p = Packet {
            offset: 0,
            length: 96,
        };
        let big = vec![7; MAX_LENGTH as usize];
        let many = vec![p; MAX_PACKETS as usize];
        inbox.push(&submit(1, 1, [0; 8], MAX_LENGTH, &big, &many));
        let m = inbox.next().unwrap().unwrap();
        assert_eq!((m.data.len(), m.packets.len()), (big.len(), 1024 * PACKET));
    }

    #[test]
    fn answers_byte_for_byte() {
        let mut out = Vec::new();
        answer(&mut out, 0x0102_0304, 0, 2, &[0xAA, 0xBB]);
        #[rustfmt::skip]
        assert_eq!(out, [
            0, 0, 0, 3, 1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0xAA, 0xBB,
        ]);
        out.clear();
        answer(&mut out, 9, STALL, 0, &[]);
        assert_eq!((out.len(), &out[20..24]), (48, &[255, 255, 255, 224][..]));
        out.clear();
        answer_unlink(&mut out, 9, TAKEN_BACK);
        assert_eq!((out.len(), &out[..8]), (48, &[0, 0, 0, 4, 0, 0, 0, 9][..]));
        assert_eq!(out[20..24], [255, 255, 255, 152]);
        out.clear();
        let p = Packet {
            offset: 0x60,
            length: 0x60,
        };
        answer_packets(&mut out, 5, 0x1234, 0x0A0B_0C0D, 10);
        answer_packet(&mut out, p, 0x60);
        #[rustfmt::skip]
        assert_eq!(out, [
            0, 0, 0, 3, 0, 0, 0, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0x12, 0x34, 0x0A, 0x0B, 0x0C, 0x0D, 0, 0, 0, 10,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0x60, 0, 0, 0, 0x60, 0, 0, 0, 0x60, 0, 0, 0, 0,
        ]);
    }

    #[test]
    fn the_import_byte_for_byte() {
        let mut question = [0u8; IMPORT];
        question[..4].copy_from_slice(&[1, 0x11, 0x80, 3]);
        question[8..15].copy_from_slice(b"hushmic");
        assert_eq!(import(&question), Some(&b"hushmic"[..]));
        let mut list = question;
        list[3] = 5;
        assert_eq!(import(&list), None);
        // A name without an end is none.
        let mut endless = question;
        endless[8..].fill(b'a');
        assert_eq!(import(&endless), None);

        let device = [
            18, 1, 0, 2, 0xEF, 2, 1, 64, 0x09, 0x12, 0x01, 0x00, 0x34, 0x01, 1, 2, 3, 1,
        ];
        let b = imported("hushmic", &device, 2);
        assert_eq!(b.len(), 320);
        assert_eq!(b[..8], [1, 0x11, 0, 3, 0, 0, 0, 0]);
        assert_eq!(b[8..17], *b"hushmic\0\0");
        assert_eq!(b[264..273], *b"hushmic\0\0");
        #[rustfmt::skip]
        assert_eq!(b[296..], [
            0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 2,
            0x12, 0x09, 0x00, 0x01, 0x01, 0x34, 0xEF, 2, 1, 1, 1, 2,
        ]);
        assert_eq!(refused(), [1, 0x11, 0, 3, 0, 0, 0, 1]);
    }
}
