// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! When to look at the sound devices, and when to tell what was seen: the
//! rules of `win::devices::Watch`, without its thread, its clock and
//! Windows.

use crate::ends::{Facts, Sound};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Looks nobody asked for. Windows may lose a notice, and it gives none at
/// all when something else removes a VB-CABLE that a program uses (which
/// works on until the next start of Windows).
const SLOW: Duration = Duration::from_secs(30);
/// While the sound service is away: the first pause, doubled up to the last.
const AWAY: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(10));
/// How long to wait for something that is just being set up or taken away
/// ([`Facts::moving`]) before that is how it is, and how often to look
/// meanwhile.
const MOVING: (Duration, Duration) = (Duration::from_secs(5), Duration::from_millis(500));

/// What the watch needs from the system, and from whoever listens.
pub trait Computer {
    /// The system's promise to tell about changes, for as long as it lives.
    type Notices;
    /// None: it promises nothing now.
    fn ask(&mut self) -> Option<Self::Notices>;
    /// Somebody wants to be told even when nothing changed. True once for
    /// each time.
    fn again(&mut self) -> bool;
    fn look(&mut self) -> Facts;
    fn now(&mut self) -> Instant;
    fn tell(&mut self, sound: Sound);
    /// Nobody listens any more.
    fn ended(&mut self) -> bool;
    /// Until something may have changed, or for that long. True: the sound
    /// service stopped or started.
    fn wait(&mut self, time: Duration) -> bool;
}

/// Looks, tells, and tells again whenever something changed.
pub fn watch(c: &mut impl Computer) {
    let mut notices = None;
    let mut told: Option<Sound> = None;
    let mut away = AWAY.0;
    // What moves, and since when.
    let mut moving: HashMap<String, Instant> = HashMap::new();
    loop {
        // First ask to be told, then look: so nothing falls in between.
        if notices.is_none() {
            notices = c.ask();
        }
        let again = c.again();
        let mut facts = c.look();
        let mut pause = SLOW;
        if facts.service {
            away = AWAY.0;
        } else {
            notices = None;
            pause = away;
            away = (away * 2).min(AWAY.1);
        }
        // Each has a time of its own. A cable that was removed while a
        // program used it stays on its way until the next start of Windows,
        // and a microphone that comes then is waited for all the same.
        let (now, all) = (c.now(), facts.moving());
        moving.retain(|what, _| all.contains(what));
        for what in all {
            moving.entry(what).or_insert(now);
        }
        let early = |since: &Instant| now.duration_since(*since) < MOVING.0;
        let mut wait_and_see = false;
        if moving.values().any(early) {
            wait_and_see = told.is_some() && facts.service && !again;
            pause = pause.min(MOVING.1);
            facts.ends.retain(|e| !moving.get(&e.id).is_some_and(early));
        }
        let sound = facts.sound();
        if c.ended() {
            return;
        }
        if !wait_and_see && (again || told.as_ref() != Some(&sound)) {
            c.tell(sound.clone());
            told = Some(sound);
        }
        if c.wait(pause) {
            // What was asked of the service before it went is not worth
            // anything after it came back.
            notices = None;
        }
        if c.ended() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ends::{End as Endpoint, State, Thing};
    use crate::proto::Installed;
    use std::rc::{Rc, Weak};

    /// A computer on which things happen at their time, in milliseconds.
    struct Fake {
        start: Instant,
        now: u64,
        coming: Vec<(u64, What)>,
        facts: Facts,
        /// Counts how often the sound service stopped or started. What it
        /// promised before that is not worth anything.
        life: u32,
        promised: Weak<u32>,
        woken: bool,
        /// It was the service.
        service: bool,
        again: bool,
        ended: bool,
        looks: Vec<u64>,
        told: Vec<(u64, Sound)>,
    }

    #[derive(Clone, Copy)]
    enum What {
        /// This changes, and Windows says so to whom it promised it.
        Is(fn(&mut Facts)),
        /// This changes without a word.
        Quietly(fn(&mut Facts)),
        /// The sound service stops, starts, or both before anybody looks.
        Service(&'static [bool]),
        Again,
        /// Nobody listens any more.
        End,
    }

    use What::*;

    impl Fake {
        fn pass(&mut self, time: u64) {
            self.now += time;
            let due = self.coming.iter().filter(|(t, _)| *t <= self.now).count();
            for (_, what) in self.coming.drain(..due).collect::<Vec<_>>() {
                match what {
                    Is(change) => {
                        change(&mut self.facts);
                        let promise = self.promised.upgrade();
                        self.woken |= promise.is_some_and(|life| *life == self.life);
                    }
                    Quietly(change) => change(&mut self.facts),
                    Service(states) => {
                        self.life += 1;
                        self.facts.service = states[states.len() - 1];
                        (self.woken, self.service) = (true, true);
                    }
                    Again => (self.woken, self.again) = (true, true),
                    End => (self.woken, self.ended) = (true, true),
                }
            }
        }

        /// When something was told, and the microphones there were.
        fn told(&self) -> Vec<String> {
            let line = |(at, sound): &(u64, Sound)| {
                let ids = sound.microphones.iter().map(|m| format!(" {}", m.id));
                format!("{at}{}", ids.collect::<String>())
            };
            self.told.iter().map(line).collect()
        }

        /// The same for the cable.
        fn cable(&self) -> Vec<(u64, Installed)> {
            let all = self.told.iter();
            all.map(|(at, sound)| (*at, sound.cable.clone())).collect()
        }

        fn looks(&self, from: u64, to: u64) -> Vec<u64> {
            let all = self.looks.iter().copied();
            all.filter(|at| (from..to).contains(at)).collect()
        }
    }

    impl Computer for Fake {
        type Notices = Rc<u32>;
        fn ask(&mut self) -> Option<Rc<u32>> {
            let promise = self.facts.service.then(|| Rc::new(self.life));
            self.promised = promise.as_ref().map(Rc::downgrade).unwrap_or_default();
            self.pass(1);
            promise
        }
        fn again(&mut self) -> bool {
            std::mem::take(&mut self.again)
        }
        /// What there is when it begins; it takes a moment.
        fn look(&mut self) -> Facts {
            self.looks.push(self.now);
            let facts = self.facts.clone();
            self.pass(9);
            facts
        }
        fn now(&mut self) -> Instant {
            self.start + Duration::from_millis(self.now)
        }
        fn tell(&mut self, sound: Sound) {
            assert!(!self.ended, "nobody listens");
            self.told.push((self.now, sound));
        }
        fn ended(&mut self) -> bool {
            self.ended
        }
        fn wait(&mut self, time: Duration) -> bool {
            let end = self.now + time.as_millis() as u64;
            while !std::mem::take(&mut self.woken) && self.now < end {
                let next = self.coming.first().map_or(end, |(at, _)| end.min(*at));
                self.pass(next - self.now);
            }
            std::mem::take(&mut self.service)
        }
    }

    /// Watches a computer with two microphones, on which that happens, until
    /// `end`.
    fn follow(change: fn(&mut Facts), happens: &[(u64, What)], end: u64) -> Fake {
        let mut facts = Facts {
            service: true,
            ends: vec![placed("one"), placed("two")],
            allowed: true,
            ..Default::default()
        };
        change(&mut facts);
        let mut fake = Fake {
            start: Instant::now(),
            now: 0,
            coming: happens.iter().copied().chain([(end, End)]).collect(),
            facts,
            life: 0,
            promised: Weak::new(),
            woken: false,
            service: false,
            again: false,
            ended: false,
            looks: Vec::new(),
            told: Vec::new(),
        };
        watch(&mut fake);
        assert!(fake.now >= end && fake.now < end + 10, "it ends at once");
        fake
    }

    fn placed(id: &str) -> Endpoint {
        Endpoint {
            id: id.into(),
            records: true,
            state: State::Active,
            line: vec![Thing {
                instance: r"PCI\VEN_1".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    /// Windows lists it, and does not know yet what it hangs on.
    fn unplaced(id: &str) -> Endpoint {
        Endpoint {
            line: vec![],
            ..placed(id)
        }
    }

    fn a_new_one(f: &mut Facts) {
        f.ends.push(unplaced("new"));
    }

    fn in_its_place(f: &mut Facts) {
        f.ends.pop();
        f.ends.push(placed("new"));
    }

    fn as_it_is(_: &mut Facts) {}

    #[test]
    fn it_tells_at_the_start_and_on_every_change() {
        let happens = [
            (1_000, Is(|f| f.ends.push(placed("new")))),
            // Something HushMic does not show.
            (2_000, Is(as_it_is)),
            (3_000, Again),
            (4_000, Is(|f| f.ends.truncate(1))),
            // The watch looks by itself now and then.
            (5_000, Quietly(|f| f.ends.clear())),
        ];
        let f = follow(as_it_is, &happens, 70_000);
        let told = ["10 one two", "1009 one two new", "3009 one two new"];
        assert_eq!(f.told(), [&told[..], &["4009 one", "34018"]].concat());
        assert_eq!(f.looks, [1, 1_000, 2_000, 3_000, 4_000, 34_009, 64_018]);
    }

    /// Both during a look, which does not see it any more.
    #[test]
    fn what_happens_during_a_look_is_not_lost() {
        let new: fn(&mut Facts) = |f| f.ends.push(placed("new"));
        let f = follow(as_it_is, &[(5, Is(new))], 10_000);
        assert_eq!(f.told(), ["10 one two", "19 one two new"]);
        // Who asks gets a look that begins after that.
        let happens = [(1_000, Is(as_it_is)), (1_005, Quietly(new)), (1_005, Again)];
        let f = follow(as_it_is, &happens, 10_000);
        assert_eq!(f.told(), ["10 one two", "1018 one two new"]);
    }

    /// As with a headset that is plugged in: Windows says that it is there
    /// some hundredths of a second before it knows what it is, and nothing
    /// afterwards.
    #[test]
    fn a_new_device_is_told_once_it_is_in_its_place() {
        let happens = [(1_000, Is(a_new_one)), (1_200, Quietly(in_its_place))];
        let f = follow(as_it_is, &happens, 40_000);
        assert_eq!(f.told(), ["10 one two", "1518 one two new"]);
        assert_eq!(f.looks, [1, 1_000, 1_509, 31_518]);
        // It never gets there: then that is how it is.
        let f = follow(as_it_is, &[(1_000, Is(a_new_one))], 40_000);
        assert_eq!(f.told(), ["10 one two", "6099 one two new"]);
        assert_eq!(f.looks(6_090, 40_000), [6_090, 36_099]);
    }

    #[test]
    fn who_asks_meanwhile_hears_what_is_certain() {
        let happens = [
            (1_000, Is(a_new_one)),
            (1_100, Again),
            (1_200, Quietly(in_its_place)),
        ];
        let f = follow(as_it_is, &happens, 5_000);
        let told = ["10 one two", "1109 one two", "1618 one two new"];
        assert_eq!(f.told(), told);
        // Nobody waits for it at the start either.
        let f = follow(a_new_one, &[(700, Quietly(in_its_place))], 5_000);
        assert_eq!(f.told(), ["10 one two", "1028 one two new"]);
    }

    /// Two that come one after the other, and the first one never gets to
    /// its place: that costs the second one nothing, and takes the first one
    /// from nobody.
    #[test]
    fn each_device_has_its_own_time() {
        let happens = [
            (1_000, Is(|f| f.ends.push(unplaced("odd")))),
            (20_000, Is(a_new_one)),
            (20_100, Again),
            (20_300, Quietly(in_its_place)),
        ];
        let f = follow(as_it_is, &happens, 40_000);
        let told = ["10 one two", "6099 one two odd", "20109 one two odd"];
        assert_eq!(f.told(), [&told[..], &["20618 one two odd new"]].concat());
    }

    #[test]
    fn a_cable_that_goes_is_told_once_it_is_gone() {
        let loaded: fn(&mut Facts) = |f| f.cable_driver = true;
        let gone: fn(&mut Facts) = |f| f.cable_driver = false;
        let f = follow(
            as_it_is,
            &[(1_000, Is(loaded)), (1_700, Quietly(gone))],
            9_000,
        );
        assert_eq!(f.cable(), [(10, Installed::No)]);
        // The watch begins, or somebody asks, while it goes.
        let f = follow(loaded, &[(1_700, Quietly(gone))], 9_000);
        assert_eq!(
            f.cable(),
            [(10, Installed::Restart), (2_046, Installed::No)]
        );
    }

    /// The driver of a cable that was removed while a program used it stays
    /// loaded until the next start of Windows, without a device.
    #[test]
    fn a_cable_that_waits_for_a_restart_holds_up_nobody() {
        let happens = [(60_000, Is(a_new_one)), (60_200, Quietly(in_its_place))];
        let f = follow(|f| f.cable_driver = true, &happens, 80_000);
        assert_eq!(f.told(), ["10 one two", "60518 one two new"]);
        assert_eq!(f.cable()[1].1, Installed::Restart);
        assert_eq!(f.looks(6_000, 80_000), [35_100, 60_000, 60_509]);
    }

    #[test]
    fn the_sound_service_goes_and_comes_back() {
        let happens = [
            (1_000, Service(&[false])),
            (40_000, Service(&[true])),
            (41_000, Is(|f| f.ends.truncate(1))),
            // Restarted at once: nothing looks different, and nothing that
            // was promised before is worth anything.
            (50_000, Service(&[false, true])),
            (51_000, Is(|f| f.ends.clear())),
            (60_000, Service(&[false])),
        ];
        let f = follow(as_it_is, &happens, 65_000);
        let told = ["10 one two", "1010", "40010 one two", "41009 one", "51009"];
        assert_eq!(f.told(), [&told[..], &["60010"]].concat());
        let longer = [1_001, 2_011, 4_021, 8_031, 16_041, 26_051, 36_061];
        assert_eq!(f.looks(1_000, 40_000), longer);
        assert_eq!(f.looks(60_000, 65_000), [60_001, 61_011, 63_021]);
        assert!(!f.told[1].1.service && f.told[2].1.service);
        // Nobody waits for a device then.
        let happens = [(1_000, Is(a_new_one)), (1_100, Service(&[false]))];
        let f = follow(as_it_is, &happens, 1_500);
        assert_eq!(f.told(), ["10 one two", "1110"]);
    }

    /// Should nobody say that the service went: the next look sees it.
    #[test]
    fn a_service_that_went_without_a_word_is_missed_soon() {
        let happens = [
            (1_000, Quietly(|f| f.service = false)),
            (31_000, Quietly(|f| f.service = true)),
        ];
        let f = follow(as_it_is, &happens, 40_000);
        assert_eq!(f.told(), ["10 one two", "30019", "31029 one two"]);
    }

    #[test]
    fn nothing_is_told_after_the_end() {
        let new: fn(&mut Facts) = |f| f.ends.push(placed("new"));
        // It ends during a look, and while nothing happens.
        let f = follow(as_it_is, &[(1_000, Is(new))], 1_005);
        assert_eq!(f.told(), ["10 one two"]);
        let f = follow(as_it_is, &[], 1_000);
        assert_eq!(f.looks, [1]);
    }
}
