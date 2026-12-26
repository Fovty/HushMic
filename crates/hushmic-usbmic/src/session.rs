// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! One connection of the driver: the requests it sends, and the answers in
//! the order and at the time a microphone on a cable would give them.
//!
//! There is no socket and no clock in here: bytes and the time go in
//! ([`Session::received`], [`Session::tick`]), bytes come out
//! ([`Session::unsent`]), and [`Session::wake`] says when to look again. So
//! all of it is tested on every system, without a driver.

use crate::clock::{Clock, MS, SECOND};
use crate::device::{Device, Done, Stall, FRAME_BYTES, INTERFACES, SOUND};
use crate::wire::{self, Broken, Command, Inbox, Packet};
use crate::Source;
use std::collections::VecDeque;
use std::io::{self, Read, Write};

/// So long nothing may be asked for until the source hears that nobody
/// listens. Windows' sound driver sometimes stops a running stream by itself
/// and starts it again, up to 2 s later.
const GRACE: u64 = 5 * SECOND / 2;

/// The most sound transfers that may wait. Windows has a handful under way.
const MAX_WAITING: usize = 256;

/// What the device went through since it was plugged in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Sound transfers answered (10 ms each, as Windows asks for them).
    pub transfers: u64,
    /// How often more than 20 ms of sound were lost because the computer was
    /// too busy to ask for them or to answer in time.
    pub gaps: u64,
    /// How often the sound was stopped and started again within 2.5 s: by a
    /// program that opened the microphone anew, or by Windows itself.
    pub restarts: u64,
    /// Control requests answered.
    pub asked: u64,
}

/// A control request: its eight SETUP bytes, and whether the device had an
/// answer.
pub type Question = ([u8; 8], bool);

/// How many of them are kept.
const QUESTIONS: usize = 512;

/// A sound transfer whose time has not come.
struct Waiting {
    seq: u32,
    start: u64,
    end: u64,
    packets: Vec<Packet>,
}

pub struct Session {
    device: Device,
    inbox: Inbox,
    clock: Clock,
    waiting: VecDeque<Waiting>,
    /// Used packet lists, kept so that nothing is allocated while sound
    /// flows.
    spare: Vec<Vec<Packet>>,
    samples: Vec<i16>,
    answer: [u8; 256],
    out: Vec<u8>,
    sent: usize,
    /// What the source was told last.
    listened: bool,
    /// Somebody wants sound: since the last tick a transfer came, or Windows
    /// switched the sound on.
    called: bool,
    /// Since when no transfer waits. None: one does.
    quiet: Option<u64>,
    /// Windows switched the sound off, and the source does not know yet.
    stopped: bool,
    transfers: u64,
    restarts: u64,
    asked: u64,
    questions: Vec<Question>,
}

impl Session {
    pub fn new(device: Device) -> Session {
        Session {
            device,
            inbox: Inbox::new(),
            clock: Clock::default(),
            waiting: VecDeque::with_capacity(MAX_WAITING),
            spare: (0..16).map(|_| Vec::with_capacity(32)).collect(),
            samples: vec![0; 4800],
            answer: [0; 256],
            out: Vec::with_capacity(16 * 1024),
            sent: 0,
            listened: false,
            called: false,
            quiet: Some(0),
            stopped: false,
            transfers: 0,
            restarts: 0,
            asked: 0,
            questions: Vec::with_capacity(QUESTIONS),
        }
    }

    pub fn descriptor(&self) -> &[u8; 18] {
        self.device.descriptor()
    }

    /// Runs the device's clock this much too fast (`Clock::set_ppm`).
    pub fn set_ppm(&mut self, ppm: i32) {
        self.clock.set_ppm(ppm);
    }

    /// Takes what the driver sent; a [`Session::tick`] belongs behind it.
    /// After an error there is no way to go on with this connection.
    pub fn received(&mut self, now: u64, bytes: &[u8]) -> Result<(), Broken> {
        self.inbox.push(bytes);
        while let Some(m) = self.inbox.next()? {
            match m.command {
                Command::Submit(s) if s.endpoint & 0x7F == 0 => {
                    let done = self.device.control(&s.setup, m.data, &mut self.answer);
                    self.asked += 1;
                    if self.questions.len() < QUESTIONS {
                        self.questions.push((s.setup, done.is_ok()));
                    }
                    let (status, length) = match done {
                        Ok(Done::Answer(n)) if s.endpoint == 0 => (0, n.max(m.data.len())),
                        Ok(Done::Answer(n)) => (0, n.min(s.length as usize)),
                        Ok(Done::Setting(alt)) => {
                            if self.waiting.is_empty() {
                                // The sound starts anew: the time between is
                                // no gap.
                                self.clock.stop();
                            }
                            if alt == 0 {
                                self.stopped = self.listened;
                            } else {
                                self.called = true;
                                if self.quiet.is_some() {
                                    self.quiet = Some(now);
                                }
                                let again = std::mem::take(&mut self.stopped);
                                self.restarts += u64::from(again);
                            }
                            (0, 0)
                        }
                        Err(Stall) => (wire::STALL, 0),
                    };
                    let data = if s.endpoint == 0 { 0 } else { length };
                    wire::answer(&mut self.out, s.seq, status, length, &self.answer[..data]);
                }
                // Sound. Whether Windows switched the interface on is not
                // asked: that request takes another way through the driver
                // and may arrive later than the first transfer, or not at
                // all where usbip-win2's hub filter is missing.
                Command::Submit(s) if s.endpoint == SOUND && s.packets > 0 => {
                    if self.waiting.len() == MAX_WAITING {
                        return Err(Broken(format!("{MAX_WAITING} transfers wait")));
                    }
                    let (start, end) = self.clock.take(now, s.packets);
                    let mut packets = self.spare.pop().unwrap_or_default();
                    packets.clear();
                    packets.extend(wire::packets(m.packets));
                    self.waiting.push_back(Waiting {
                        seq: s.seq,
                        start,
                        end,
                        packets,
                    });
                    self.called = true;
                    self.quiet = None;
                }
                Command::Submit(s) if s.packets > 0 => {
                    wire::refuse_packets(&mut self.out, s.seq, wire::STALL, m.packets);
                }
                Command::Submit(s) => {
                    wire::answer(&mut self.out, s.seq, wire::STALL, 0, &[]);
                }
                Command::Unlink { seq, victim } => {
                    let status = match self.waiting.iter().position(|w| w.seq == victim) {
                        Some(at) => {
                            let w = self.waiting.remove(at);
                            self.spare.extend(w.map(|w| w.packets));
                            if self.waiting.is_empty() {
                                self.quiet = Some(now);
                                self.clock.stop();
                            }
                            wire::TAKEN_BACK
                        }
                        // It was answered already.
                        None => 0,
                    };
                    wire::answer_unlink(&mut self.out, seq, status);
                }
            }
        }
        Ok(())
    }

    /// Answers the transfers whose time has come, with sound from `source`,
    /// and tells it when somebody starts or stops to listen.
    pub fn tick(&mut self, now: u64, source: &mut dyn Source) {
        if std::mem::take(&mut self.called) && !self.listened {
            self.listened = true;
            source.listened(true);
        }
        while self.waiting.front().is_some_and(|w| w.end <= now) {
            let mut w = self.waiting.pop_front().expect("looked at just now");
            let slip = self.clock.slip(now, w.end);
            if slip > 0 {
                w.start += slip;
                for w in &mut self.waiting {
                    w.start += slip;
                    w.end += slip;
                }
            }
            self.answer_sound(w, source);
            if self.waiting.is_empty() {
                self.quiet = Some(now);
            }
        }
        if self.listened && self.quiet.is_some_and(|q| now >= q + GRACE) {
            self.end(source);
        }
    }

    /// The connection is over, or nobody asked for sound for a while.
    pub fn end(&mut self, source: &mut dyn Source) {
        self.clock.stop();
        self.stopped = false;
        if std::mem::take(&mut self.listened) {
            source.listened(false);
        }
    }

    fn answer_sound(&mut self, w: Waiting, source: &mut dyn Source) {
        let bytes = |p: &Packet| (p.length as usize).min(FRAME_BYTES) & !1;
        let length: usize = w.packets.iter().map(bytes).sum();
        let count = length / 2;
        if self.samples.len() < count {
            self.samples.resize(count, 0);
        }
        let samples = &mut self.samples[..count];
        source.fill(samples);
        self.device.level.apply(samples);
        let frame = (w.start / MS) as u32;
        wire::answer_packets(&mut self.out, w.seq, length, frame, w.packets.len());
        for s in samples {
            self.out.extend_from_slice(&s.to_le_bytes());
        }
        for p in &w.packets {
            wire::answer_packet(&mut self.out, *p, bytes(p) as u32);
        }
        self.spare.push(w.packets);
        self.transfers += 1;
    }

    pub fn counts(&self) -> Counts {
        Counts {
            transfers: self.transfers,
            gaps: self.clock.gaps,
            restarts: self.restarts,
            asked: self.asked,
        }
    }

    /// The first control requests of the connection.
    pub fn questions(self) -> Vec<Question> {
        self.questions
    }

    /// When [`Session::tick`] has something to do again. None: only after
    /// the driver sent something.
    pub fn wake(&self) -> Option<u64> {
        let sound = self.waiting.front().map(|w| w.end);
        let quiet = self.quiet.filter(|_| self.listened).map(|q| q + GRACE);
        [sound, quiet].into_iter().flatten().min()
    }

    /// What is to be sent now.
    pub fn unsent(&self) -> &[u8] {
        &self.out[self.sent..]
    }

    /// So much of it went out.
    pub fn sent(&mut self, n: usize) {
        self.sent += n;
        if self.sent >= self.out.len() {
            self.out.clear();
            self.sent = 0;
        }
    }
}

/// The first words on a new connection: the driver asks for the device by
/// its bus id. False: it was something else, which was told so.
pub fn admit(
    stream: &mut (impl Read + Write),
    bus_id: &str,
    device: &[u8; 18],
) -> io::Result<bool> {
    let mut question = [0; wire::IMPORT];
    stream.read_exact(&mut question)?;
    if wire::import(&question) != Some(bus_id.as_bytes()) {
        stream.write_all(&wire::refused())?;
        return Ok(false);
    }
    stream.write_all(&wire::imported(bus_id, device, INTERFACES))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::PRODUCT;
    use crate::wire::tests::{replies, submit, unlink, Reply};
    use std::collections::HashMap;

    /// Everything a source is told and asked.
    #[derive(Default)]
    struct Voice {
        told: Vec<(u64, bool)>,
        now: u64,
        next: i16,
    }

    impl Source for Voice {
        fn listened(&mut self, on: bool) {
            self.told.push((self.now, on));
        }

        /// Counts up from 1, so that no sample is silence.
        fn fill(&mut self, out: &mut [i16]) {
            for s in out {
                self.next = self.next % 30_000 + 1;
                *s = self.next;
            }
        }
    }

    impl Voice {
        fn told(&self) -> Vec<bool> {
            self.told.iter().map(|t| t.1).collect()
        }
    }

    /// The driver's side of a connection.
    struct Bench {
        s: Session,
        voice: Voice,
        now: u64,
        seq: u32,
        asked: HashMap<u32, (bool, usize)>,
    }

    const ON: [u8; 8] = [1, 11, 1, 0, 1, 0, 0, 0];
    const OFF: [u8; 8] = [1, 11, 0, 0, 1, 0, 0, 0];

    impl Bench {
        fn new() -> Bench {
            Bench {
                s: Session::new(Device::new("HushMic", "HUSHMIC", PRODUCT)),
                voice: Voice::default(),
                now: 1000 * SECOND,
                seq: 0,
                asked: HashMap::new(),
            }
        }

        fn say(&mut self, bytes: &[u8]) {
            self.s.received(self.now, bytes).unwrap();
        }

        /// One control request, and its answer.
        fn control(&mut self, setup: [u8; 8], data: &[u8]) -> Reply {
            self.seq += 1;
            let length = u32::from(u16::from_le_bytes([setup[6], setup[7]]));
            let inward = setup[0] & 0x80;
            self.asked.insert(self.seq, (inward != 0, 0));
            self.say(&submit(self.seq, inward, setup, length, data, &[]));
            let mut all = self.replies();
            assert_eq!(all.len(), 1);
            all.remove(0)
        }

        /// A sound transfer as `usbaudio.sys` asks for it: ten packets with
        /// room for a frame and one sample more.
        fn sound(&mut self) -> u32 {
            self.packets(&[96; 10])
        }

        fn packets(&mut self, rooms: &[u32]) -> u32 {
            self.seq += 1;
            self.asked.insert(self.seq, (true, rooms.len()));
            let mut offset = 0;
            let mut all = Vec::new();
            for &length in rooms {
                all.push(Packet { offset, length });
                offset += length;
            }
            let bytes = submit(self.seq, SOUND, [0; 8], offset, &[], &all);
            self.say(&bytes);
            self.seq
        }

        fn unlink(&mut self, victim: u32) -> Reply {
            self.seq += 1;
            let bytes = unlink(self.seq, victim);
            self.say(&bytes);
            let mut all = self.replies();
            assert_eq!(all.len(), 1);
            all.remove(0)
        }

        /// Lets the time go on to `now`.
        fn at(&mut self, now: u64) -> Vec<Reply> {
            assert!(now >= self.now);
            self.now = now;
            self.voice.now = now;
            self.s.tick(now, &mut self.voice);
            self.replies()
        }

        fn replies(&mut self) -> Vec<Reply> {
            let bytes = self.s.unsent().to_vec();
            self.s.sent(bytes.len());
            replies(&bytes, |seq| self.asked[&seq])
        }

        /// As the sound process' thread does it: sleep until `wake`.
        fn until(&mut self, end: u64) -> Vec<(u64, Reply)> {
            let mut all = Vec::new();
            while let Some(t) = self.s.wake().filter(|t| *t <= end) {
                let now = t.max(self.now);
                all.extend(self.at(now).into_iter().map(|r| (now, r)));
            }
            self.at(end);
            all
        }
    }

    fn samples(r: &Reply) -> Vec<i16> {
        let (pairs, _) = r.data.as_chunks();
        pairs.iter().map(|b| i16::from_le_bytes(*b)).collect()
    }

    /// Three transfers ahead, as Windows does it: each comes back when its
    /// last frame is over, its frames right behind those of the one before.
    #[test]
    fn a_stream_comes_in_time_and_without_a_hole() {
        let mut b = Bench::new();
        assert_eq!(b.control(ON, &[]).status, 0);
        let start = b.now;
        for _ in 0..3 {
            b.sound();
        }
        assert_eq!(b.at(start), []);
        assert_eq!(b.voice.told, [(start, true)]);
        let mut next = 1;
        for i in 1..=1000 {
            let end = start + i * 10 * MS;
            assert_eq!(b.at(end - 1), [], "{i} came too early");
            // Windows and this thread are never exactly on time.
            let late = (i * 7919) % (4 * MS);
            let all = b.at(end + late);
            assert_eq!(all.len(), 1, "{i}");
            let r = &all[0];
            assert_eq!((r.status, r.length, r.errors), (0, 960, 0));
            assert_eq!(u64::from(r.frame), (end / MS - 10) & 0xFFFF_FFFF);
            for s in samples(r) {
                assert_eq!(s, next);
                next = next % 30_000 + 1;
            }
            for (n, p) in r.packets.iter().enumerate() {
                assert_eq!(*p, [n as u32 * 96, 96, 96, 0]);
            }
            b.sound();
        }
        let c = b.s.counts();
        assert_eq!((c.transfers, c.gaps, c.restarts), (1000, 0, 0));
    }

    /// Windows' time wraps in milliseconds after 49 days without a restart.
    #[test]
    fn the_frame_number_wraps() {
        let mut b = Bench::new();
        b.now = ((1u64 << 32) - 5) * MS;
        b.sound();
        b.sound();
        let all = b.until(b.now + SECOND);
        let frames: Vec<u32> = all.iter().map(|r| r.1.frame).collect();
        assert_eq!(frames, [u32::MAX - 4, 5]);
    }

    #[test]
    fn windows_own_restart_does_not_reach_the_source() {
        let mut b = Bench::new();
        b.control(ON, &[]);
        for _ in 0..5 {
            let ends = b.sound();
            b.until(b.now + 10 * MS);
            // Stopped, and on again 2 s later.
            assert_eq!(b.unlink(ends).status, 0);
            b.control(OFF, &[]);
            b.until(b.now + 2 * SECOND);
            b.control(ON, &[]);
        }
        b.at(b.now);
        assert_eq!(b.voice.told(), [true]);
        assert_eq!((b.s.counts().restarts, b.s.counts().gaps), (5, 0));
    }

    #[test]
    fn the_source_hears_when_the_last_program_is_gone() {
        let mut b = Bench::new();
        b.control(ON, &[]);
        b.sound();
        b.until(b.now + 10 * MS);
        b.control(OFF, &[]);
        let quiet = b.now;
        b.until(quiet + 10 * SECOND);
        assert_eq!(b.voice.told[1], (quiet + GRACE, false));
        // From then on nobody needs a clock.
        assert_eq!(b.s.wake(), None);
        // Later is no restart.
        b.control(ON, &[]);
        b.at(b.now);
        assert_eq!(b.voice.told(), [true, false, true]);
        assert_eq!(b.s.counts().restarts, 0);
    }

    /// Windows does not always say that a stream is over: a program that
    /// was killed, the computer that went to sleep.
    #[test]
    fn a_stream_nobody_reads_any_more_ends_too() {
        let mut b = Bench::new();
        b.control(ON, &[]);
        b.sound();
        b.sound();
        b.until(b.now + 20 * MS);
        let quiet = b.now;
        b.until(quiet + 10 * SECOND);
        assert_eq!(b.voice.told[1], (quiet + GRACE, false));
    }

    #[test]
    fn switched_on_and_never_read() {
        let mut b = Bench::new();
        b.control(ON, &[]);
        let start = b.now;
        b.at(start);
        b.until(start + 10 * SECOND);
        assert_eq!(b.voice.told, [(start, true), (start + GRACE, false)]);
    }

    /// Without usbip-win2's filter on the hub the device never hears that
    /// Windows switched the interface.
    #[test]
    fn sound_is_enough_to_know_that_somebody_listens() {
        let mut b = Bench::new();
        b.sound();
        assert_eq!(b.until(b.now + 10 * MS).len(), 1);
        assert_eq!(b.voice.told(), [true]);
        b.until(b.now + 10 * SECOND);
        assert_eq!(b.voice.told(), [true, false]);
    }

    #[test]
    fn what_is_taken_back_gets_no_answer_of_its_own() {
        let mut b = Bench::new();
        let (first, second, third) = (b.sound(), b.sound(), b.sound());
        let r = b.unlink(second);
        assert!(r.unlink);
        assert_eq!(r.status, wire::TAKEN_BACK);
        let all = b.until(b.now + SECOND);
        let seqs: Vec<u32> = all.iter().map(|r| r.1.seq).collect();
        assert_eq!(seqs, [first, third]);
        // Too late, twice, or never heard of.
        for victim in [first, second, 4711] {
            let r = b.unlink(victim);
            assert_eq!((r.unlink, r.status), (true, 0));
        }
        // All of them, and a new stream starts at its own time.
        b.control(OFF, &[]);
        b.control(ON, &[]);
        let last = [b.sound(), b.sound()];
        assert!(last.iter().all(|s| b.unlink(*s).status == wire::TAKEN_BACK));
        b.at(b.now + 300 * MS);
        b.sound();
        let r = b.until(b.now + SECOND).remove(0).1;
        assert_eq!(b.s.counts().gaps, 0);
        assert_eq!(u64::from(r.frame), 1_001_300);
    }

    /// Up to 20 ms late: everything is caught up with. Later: the time is
    /// given up once, and what waits moves along.
    #[test]
    fn a_computer_that_stands_still_for_a_moment() {
        let mut b = Bench::new();
        let start = b.now;
        for _ in 0..4 {
            b.sound();
        }
        let all = b.at(start + 30 * MS);
        let frames: Vec<u64> = all
            .iter()
            .map(|r| u64::from(r.frame) * MS - start)
            .collect();
        assert_eq!(frames, [0, 10 * MS, 20 * MS]);
        assert_eq!(b.s.counts().gaps, 0);
        // 300 ms: one that is over comes, the next starts there and then.
        b.sound();
        let all = b.at(start + 340 * MS);
        assert_eq!(all.len(), 1);
        assert_eq!(u64::from(all[0].frame) * MS, start + 330 * MS);
        assert_eq!(b.s.counts().gaps, 1);
        assert_eq!(b.s.wake(), Some(start + 350 * MS));
    }

    #[test]
    fn windows_mute_silences_the_microphone() {
        let mut b = Bench::new();
        b.sound();
        assert!(samples(&b.until(b.now + 10 * MS)[0].1)[0] != 0);
        let mute = [0x21, 1, 0, 1, 0, 2, 1, 0];
        assert_eq!(b.control(mute, &[1]).status, 0);
        // It fades within a millisecond.
        b.sound();
        let heard = samples(&b.until(b.now + 10 * MS)[0].1);
        assert!(heard[48..].iter().all(|s| *s == 0), "{heard:?}");
        b.sound();
        let heard = samples(&b.until(b.now + 10 * MS)[0].1);
        assert!(heard.iter().all(|s| *s == 0));
        // The source goes on: it is not its business.
        assert_eq!(b.voice.next, 3 * 480);
        assert_eq!(b.control(mute, &[0]).status, 0);
        b.sound();
        assert_eq!(samples(&b.until(b.now + 10 * MS)[0].1)[479], 4 * 480);
    }

    /// The driver decides how much room a packet has; a frame has 96 bytes.
    #[test]
    fn packets_of_every_size() {
        let mut b = Bench::new();
        b.packets(&[96, 0, 40, 41, 1023]);
        let r = b.until(b.now + SECOND).remove(0).1;
        let lengths: Vec<u32> = r.packets.iter().map(|p| p[2]).collect();
        assert_eq!(lengths, [96, 0, 40, 40, 96]);
        assert_eq!((r.length, r.data.len()), (272, 272));
        let offsets: Vec<u32> = r.packets.iter().map(|p| p[0]).collect();
        assert_eq!(offsets, [0, 96, 96, 136, 177]);
    }

    #[test]
    fn too_much_at_once_ends_the_connection() {
        let mut b = Bench::new();
        for _ in 0..MAX_WAITING {
            b.sound();
        }
        let more = submit(
            9999,
            SOUND,
            [0; 8],
            96,
            &[],
            &[Packet {
                offset: 0,
                length: 96,
            }],
        );
        assert!(b.s.received(b.now, &more).is_err());
    }

    #[test]
    fn endpoints_that_are_not_there_say_no() {
        let mut b = Bench::new();
        let one = [Packet {
            offset: 0,
            length: 96,
        }];
        // In and out, with packets and without; sound without packets.
        for (endpoint, packets) in [
            (0x82, &one[..]),
            (0x01, &one),
            (0x83, &[]),
            (2, &[]),
            (SOUND, &[]),
        ] {
            b.seq += 1;
            b.asked.insert(b.seq, (endpoint & 0x80 != 0, packets.len()));
            let data = [7; 96];
            let data = if endpoint & 0x80 == 0 { &data[..] } else { &[] };
            let bytes = submit(b.seq, endpoint, [0; 8], 96, data, packets);
            b.say(&bytes);
            let all = b.replies();
            assert_eq!(
                (all.len(), all[0].status, all[0].length),
                (1, wire::STALL, 0)
            );
            assert!(all[0]
                .packets
                .iter()
                .all(|p| p[2] == 0 && p[3] as i32 == wire::STALL));
        }
    }

    /// The socket takes as much as it likes at a time.
    #[test]
    fn what_goes_out_in_pieces_is_the_same() {
        let whole = |piece: usize| {
            let mut b = Bench::new();
            let mut out = Vec::new();
            for _ in 0..3 {
                b.sound();
                b.now += 10 * MS;
                b.s.tick(b.now, &mut b.voice);
                let n = b.s.unsent().len().min(piece);
                out.extend_from_slice(&b.s.unsent()[..n]);
                b.s.sent(n);
            }
            while !b.s.unsent().is_empty() {
                let n = b.s.unsent().len().min(piece);
                out.extend_from_slice(&b.s.unsent()[..n]);
                b.s.sent(n);
            }
            out
        };
        let all = whole(usize::MAX);
        assert_eq!(all.len(), 3 * (48 + 960 + 160));
        for piece in [1, 7, 1167, 1168, 1169, 3000] {
            assert_eq!(whole(piece), all, "{piece}");
        }
    }

    /// Everything Windows 11 (26200) asked the device, in its order: when it
    /// was plugged in for the first time, while a program recorded, and when
    /// the microphone's mute and volume were changed in the settings. With
    /// what it sent along, and the answer: None is a refusal.
    #[test]
    fn what_windows_asks_has_an_answer() {
        /// "HushMic", as a string descriptor.
        const NAME: &str = "10 03 48 00 75 00 73 00 68 00 4D 00 69 00 63 00";
        const DEVICE: &str = "12 01 00 02 00 00 00 40 09 12 01 00 00 01 01 02 03 01";
        const ALL: &[(&str, &str, Option<&str>)] = &[
            ("80 06 00 01 00 00 40 00", "", Some(DEVICE)),
            ("80 06 00 01 00 00 12 00", "", Some(DEVICE)),
            (
                "80 06 00 02 00 00 FF 00",
                "",
                Some("09 02 6D 00 02 01 00 80 32 .."),
            ),
            // Microsoft's own descriptor, which few devices have.
            ("80 06 EE 03 00 00 12 00", "", None),
            ("80 06 03 03 09 04 FF 00", "", Some(NAME)),
            ("80 06 00 03 00 00 FF 00", "", Some("04 03 09 04")),
            ("80 06 02 03 09 04 FF 00", "", Some(NAME)),
            (
                "80 06 00 02 00 00 09 00",
                "",
                Some("09 02 6D 00 02 01 00 80 32"),
            ),
            (
                "80 06 00 02 00 00 6D 00",
                "",
                Some("09 02 6D 00 02 01 00 80 32 .."),
            ),
            ("00 09 01 00 00 00 00 00", "", Some("")),
            ("80 06 02 03 09 04 04 00", "", Some("10 03 48 00")),
            ("80 06 02 03 09 04 10 00", "", Some(NAME)),
            // Muted? How loud, from where to where, in what steps?
            ("A1 81 00 01 00 02 01 00", "", Some("00")),
            ("A1 81 00 02 00 02 02 00", "", Some("00 00")),
            ("A1 82 00 02 00 02 02 00", "", Some("00 D0")),
            ("A1 83 00 02 00 02 02 00", "", Some("00 00")),
            ("A1 84 00 02 00 02 02 00", "", Some("00 01")),
            ("01 0B 00 00 01 00 00 00", "", Some("")),
            // Muted, and a program records.
            ("21 01 00 01 00 02 01 00", "01", Some("")),
            ("01 0B 01 00 01 00 00 00", "", Some("")),
            ("02 01 00 00 81 00 00 00", "", Some("")),
            ("01 0B 00 00 01 00 00 00", "", Some("")),
            ("A1 81 00 01 00 02 01 00", "", Some("01")),
            ("21 01 00 01 00 02 01 00", "00", Some("")),
            // -6 dB.
            ("21 01 00 02 00 02 02 00", "00 FA", Some("")),
            ("A1 81 00 02 00 02 02 00", "", Some("00 FA")),
        ];
        let hex = |s: &str| -> Vec<u8> {
            let bytes = s.split_whitespace().take_while(|w| *w != "..");
            bytes.map(|w| u8::from_str_radix(w, 16).unwrap()).collect()
        };
        let mut b = Bench::new();
        // Its own serial number here, as the name's.
        b.s = Session::new(Device::new("HushMic", "HushMic", PRODUCT));
        for (setup, data, wanted) in ALL {
            let r = b.control(hex(setup).try_into().unwrap(), &hex(data));
            let Some(wanted) = wanted else {
                assert_eq!((r.status, r.length), (wire::STALL, 0), "{setup}");
                continue;
            };
            assert_eq!(r.status, 0, "{setup}");
            let start = hex(wanted);
            assert!(r.data.starts_with(&start), "{setup}: {:02X?}", r.data);
            match wanted.ends_with("..") {
                true => assert_eq!(r.data.len(), 109, "{setup}"),
                false => assert_eq!(r.data.len(), start.len(), "{setup}"),
            }
            if !data.is_empty() {
                assert_eq!(r.length as usize, hex(data).len(), "{setup}");
            }
        }
        assert_eq!(b.s.counts().asked, ALL.len() as u64);
        let questions = b.s.questions();
        assert_eq!(questions.iter().filter(|q| !q.1).count(), 1);
    }

    /// Numbers that look like chance and are the same every time.
    struct Dice(u64);

    impl Dice {
        fn next(&mut self, below: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 16) as usize % below
        }
    }

    /// Whatever comes out of the socket: the connection goes on or ends, and
    /// the program does not.
    #[test]
    fn nonsense_never_panics() {
        let mut dice = Dice(0x5EED);
        let mut broken = 0;
        for round in 0..3000 {
            let mut b = Bench::new();
            let packet = |offset, length| Packet { offset, length };
            let mut stream = submit(1, 0x80, [0x80, 6, 0, 1, 0, 0, 64, 0], 64, &[], &[]);
            stream.extend(submit(2, 0, ON, 0, &[], &[]));
            stream.extend(submit(
                3,
                SOUND,
                [0; 8],
                192,
                &[],
                &[packet(0, 96), packet(96, 96)],
            ));
            stream.extend(submit(4, 0, [0x21, 1, 0, 1, 0, 2, 1, 0], 1, &[1], &[]));
            stream.extend(unlink(5, 3));
            stream.extend(submit(6, SOUND, [0; 8], 96, &[], &[packet(0, 96)]));
            if round % 10 == 0 {
                stream = (0..dice.next(600)).map(|_| dice.next(256) as u8).collect();
            } else {
                for _ in 0..1 + dice.next(6) {
                    let at = dice.next(stream.len());
                    stream[at] = match dice.next(3) {
                        0 => 0,
                        1 => 0xFF,
                        _ => dice.next(256) as u8,
                    };
                }
                stream.truncate(1 + dice.next(stream.len()));
            }
            let mut rest = &stream[..];
            while !rest.is_empty() {
                let (piece, later) = rest.split_at(1 + dice.next(rest.len()));
                rest = later;
                b.now += dice.next(100) as u64 * MS;
                if b.s.received(b.now, piece).is_err() {
                    broken += 1;
                    break;
                }
                b.s.tick(b.now, &mut b.voice);
                b.s.sent(b.s.unsent().len());
            }
            b.s.tick(b.now + 10 * SECOND, &mut b.voice);
            b.s.tick(b.now + 20 * SECOND, &mut b.voice);
            assert_ne!(b.voice.told().last(), Some(&true), "round {round}");
            b.s.end(&mut b.voice);
        }
        assert!(broken > 300, "{broken}");
    }

    /// One end of a connection: what comes, and what was said.
    struct Line<'a>(&'a [u8], Vec<u8>);

    impl Read for Line<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            // In pieces, as a socket may do it.
            let n = buf.len().min(3);
            self.0.read(&mut buf[..n])
        }
    }

    impl Write for Line<'_> {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.1.write(buf)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn only_who_knows_the_bus_id_gets_the_device() {
        let device = *Device::new("HushMic", "HUSHMIC", PRODUCT).descriptor();
        let question = |code: u8, id: &str| {
            let mut q = vec![1, 0x11, 0x80, code, 0, 0, 0, 0];
            q.extend_from_slice(id.as_bytes());
            q.resize(wire::IMPORT, 0);
            q
        };
        let say = |q: &[u8]| {
            let mut line = Line(q, Vec::new());
            let r = admit(&mut line, "hushmic/HUSHMIC", &device);
            (r.map_err(|e| e.kind()), line.1)
        };
        let (r, said) = say(&question(3, "hushmic/HUSHMIC"));
        assert_eq!((r, said.len()), (Ok(true), wire::IMPORTED));
        assert_eq!(said[..8], [1, 0x11, 0, 3, 0, 0, 0, 0]);
        // Another device, a longer name, and "which ones are there?"
        for q in [
            question(3, "1-1"),
            question(3, "hushmic/HUSHMIC2"),
            question(5, ""),
        ] {
            assert_eq!(say(&q), (Ok(false), wire::refused().to_vec()));
        }
        // It hung up in the middle.
        let q = question(3, "hushmic/HUSHMIC");
        assert_eq!(say(&q[..20]).0, Err(io::ErrorKind::UnexpectedEof));
        assert_eq!(say(&[]).0, Err(io::ErrorKind::UnexpectedEof));
    }
}
