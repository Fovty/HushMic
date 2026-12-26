// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Who uses a sound device: which of its sessions count, when to look and
//! when to tell. The rules of `win::sessions::Sessions`, without its thread,
//! its clock and Windows.

use crate::programs::{tidy, Who};
use crate::proto::User;
use std::time::Duration;

/// Looks nobody asked for, should Windows lose a notice.
const SLOW: Duration = Duration::from_secs(3);
/// While the device or the sound service is away: the first pause, doubled
/// up to the last.
const AWAY: (Duration, Duration) = (Duration::from_millis(500), Duration::from_secs(10));

/// The programs whose sound runs. No users are: programs that opened the
/// device and wait, Windows' own system sounds, and "Listen to this device".
/// Programs that record what an output plays (loopback) count as its users:
/// Windows does not tell them apart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Users {
    pub others: Vec<User>,
    /// One of HushMic's own processes uses it too.
    pub ours: bool,
}

impl Users {
    pub fn of(all: impl IntoIterator<Item = Who>) -> Users {
        let mut users = Users::default();
        for who in all {
            match who {
                Who::Ours => users.ours = true,
                Who::Other(user) => users.others.push(user),
            }
        }
        users.others = tidy(users.others);
        users
    }
}

/// Whose a sound session is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose {
    /// Windows' own: its system sounds, and what its sound service does with
    /// a device ("Listen to this device").
    Windows,
    /// This very process'.
    Mine,
    AProgram,
}

impl Whose {
    /// `windows` is the process the sound service runs in, `me` this one.
    pub fn of(system_sounds: bool, pid: u32, windows: Option<u32>, me: u32) -> Whose {
        match pid {
            _ if system_sounds || Some(pid) == windows => Whose::Windows,
            _ if pid == me => Whose::Mine,
            _ => Whose::AProgram,
        }
    }
}

/// What the watch needs from the system, and from whoever listens.
pub trait Computer {
    /// Who uses the device now. None: it is away, or the sound service is.
    fn look(&mut self) -> Option<Users>;
    fn tell(&mut self, users: Users);
    /// Nobody listens any more.
    fn ended(&mut self) -> bool;
    /// Until something may have changed, or for that long.
    fn wait(&mut self, time: Duration);
}

/// Looks, tells, and tells again on every change.
pub fn watch(c: &mut impl Computer) {
    let mut told: Option<Users> = None;
    let mut away = AWAY.0;
    loop {
        let (users, pause) = match c.look() {
            Some(users) => {
                away = AWAY.0;
                (users, SLOW)
            }
            // Nobody uses what is not there.
            None => {
                let pause = away;
                away = (away * 2).min(AWAY.1);
                (Users::default(), pause)
            }
        };
        if c.ended() {
            return;
        }
        if told.as_ref() != Some(&users) {
            c.tell(users.clone());
            told = Some(users);
        }
        c.wait(pause);
        if c.ended() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(pid: u32, id: &str) -> User {
        User {
            pid,
            id: id.into(),
            name: None,
        }
    }

    #[test]
    fn a_program_is_one_user_and_hushmic_is_none_of_them() {
        let all = [
            Who::Other(user(9, "zoom")),
            Who::Other(user(7, "chrome")),
            Who::Ours,
            Who::Other(user(3, "chrome")),
        ];
        let users = Users::of(all.clone());
        assert_eq!(users.others, [user(3, "chrome"), user(9, "zoom")]);
        assert!(users.ours);
        assert!(!Users::of(all.into_iter().take(2)).ours);
        assert_eq!(Users::of([]), Users::default());
    }

    #[test]
    fn what_windows_does_itself_is_nobodys() {
        let whose = |system, pid| Whose::of(system, pid, Some(4), 8);
        assert_eq!(whose(false, 5), Whose::AProgram);
        assert_eq!(whose(true, 5), Whose::Windows);
        assert_eq!(whose(true, 0), Whose::Windows);
        assert_eq!(whose(false, 4), Whose::Windows, "Listen to this device");
        assert_eq!(whose(false, 8), Whose::Mine);
        // Nobody knows which process the sound service has.
        assert_eq!(Whose::of(false, 4, None, 8), Whose::AProgram);
    }

    /// A device by what each look finds: its users, or that it is away.
    struct Fake {
        /// The next one is the last here.
        looks: Vec<Option<&'static str>>,
        /// It ends during the last look, not in the pause after it.
        early: bool,
        ended: bool,
        told: Vec<String>,
        /// In milliseconds.
        pauses: Vec<u128>,
    }

    fn follow(looks: &[Option<&'static str>], early: bool) -> Fake {
        let mut fake = Fake {
            looks: looks.iter().rev().copied().collect(),
            early,
            ended: false,
            told: Vec::new(),
            pauses: Vec::new(),
        };
        watch(&mut fake);
        assert!(fake.looks.is_empty());
        fake
    }

    impl Computer for Fake {
        fn look(&mut self) -> Option<Users> {
            let seen = self.looks.pop().expect("nobody listens");
            self.ended = self.early && self.looks.is_empty();
            let ids = seen?.split_whitespace();
            Some(Users::of(ids.map(|id| Who::Other(user(1, id)))))
        }
        fn tell(&mut self, users: Users) {
            assert!(!self.ended, "nobody listens");
            let ids: Vec<String> = users.others.into_iter().map(|u| u.id).collect();
            self.told.push(ids.join(" "));
        }
        fn ended(&mut self) -> bool {
            self.ended
        }
        fn wait(&mut self, time: Duration) {
            self.pauses.push(time.as_millis());
            self.ended = self.looks.is_empty();
        }
    }

    #[test]
    fn it_tells_at_the_start_and_on_every_change() {
        let looks = ["", "zoom", "zoom", "discord", "discord", ""];
        let f = follow(&looks.map(Some), false);
        assert_eq!(f.told, ["", "zoom", "discord", ""]);
        assert_eq!(f.pauses, [3_000; 6]);
    }

    #[test]
    fn a_device_that_is_away_has_no_users() {
        let zoom = Some("zoom");
        let looks = [zoom, None, None, None, None, None, None, None, zoom, None];
        let f = follow(&looks, false);
        assert_eq!(f.told, ["zoom", "", "zoom", ""]);
        let longer = [500, 1_000, 2_000, 4_000, 8_000, 10_000, 10_000];
        assert_eq!(f.pauses, [&[3_000], &longer[..], &[3_000, 500]].concat());
        // Nor has one that was never there.
        assert_eq!(follow(&[None], false).told, [""]);
    }

    #[test]
    fn nothing_is_told_after_the_end() {
        let looks = [Some("zoom"), Some("discord")];
        assert_eq!(follow(&looks, true).told, ["zoom"]);
        assert_eq!(follow(&looks, false).told, ["zoom", "discord"]);
    }
}
