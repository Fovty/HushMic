// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Which devices Windows uses by default, and what a driver's setup moved.

use serde::{Deserialize, Serialize};

/// Windows keeps three defaults for each direction, in this order: what
/// programs open in general, what plays music and films, and what calls use.
pub const ROLES: usize = 3;

/// The default devices, by the ids WASAPI opens. None: there is no device
/// for that.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Defaults {
    pub play: [Option<String>; ROLES],
    pub record: [Option<String>; ROLES],
}

impl Defaults {
    fn all(&self) -> impl Iterator<Item = (usize, &Option<String>)> {
        self.play
            .iter()
            .enumerate()
            .chain(self.record.iter().enumerate())
    }

    /// What to choose again: each role that had a device before and has one
    /// of the `new` ones now. What the user changed meanwhile stays, and so
    /// does a new device where there was none: nobody can choose nothing.
    pub fn moved_to(&self, now: &Defaults, new: impl Fn(&str) -> bool) -> Vec<(usize, String)> {
        self.all()
            .zip(now.all())
            .filter_map(|((role, before), (_, now))| match (before, now) {
                (Some(b), Some(n)) if b != n && new(n) => Some((role, b.clone())),
                _ => None,
            })
            .collect()
    }

    /// The same without those that are one of `these`.
    pub fn without(mut self, these: impl Fn(&str) -> bool) -> Defaults {
        for id in self.play.iter_mut().chain(&mut self.record) {
            if id.as_deref().is_some_and(&these) {
                *id = None;
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(s: [&str; ROLES]) -> [Option<String>; ROLES] {
        s.map(|s| (!s.is_empty()).then(|| s.to_string()))
    }

    fn defaults(play: [&str; ROLES], record: [&str; ROLES]) -> Defaults {
        Defaults {
            play: ids(play),
            record: ids(record),
        }
    }

    fn cable(id: &str) -> bool {
        id.starts_with("cable")
    }

    #[test]
    fn what_the_setup_took_is_given_back_for_each_role() {
        let before = defaults(["box", "box", "headset"], ["mic", "mic", "headset-mic"]);
        let now = defaults(["cable-in", "cable-in", "headset"], ["cable-out"; 3]);
        assert_eq!(
            before.moved_to(&now, cable),
            [
                (0, "box".to_string()),
                (1, "box".into()),
                (0, "mic".into()),
                (1, "mic".into()),
                (2, "headset-mic".into())
            ]
        );
        assert_eq!(before.moved_to(&before, cable), []);
    }

    #[test]
    fn nothing_else_is_touched() {
        // The user picked other speakers while the setup ran; there was no
        // microphone before, and one is gone.
        let before = defaults(["box", "box", "box"], ["", "", "mic"]);
        let now = defaults(
            ["other", "cable-in", "other"],
            ["cable-out", "cable-out", ""],
        );
        assert_eq!(before.moved_to(&now, cable), [(1, "box".to_string())]);
        // The cable was the default before the setup ran again.
        let before = defaults(["cable-in"; 3], ["mic"; 3]);
        let now = defaults(["cable-in"; 3], ["mic"; 3]);
        assert_eq!(before.moved_to(&now, cable), []);
    }

    /// An older cable that is replaced.
    #[test]
    fn what_is_replaced_is_not_given_back() {
        let before = defaults(["cable-in", "box", ""], ["mic", "cable-out", "cable-out"]);
        let rest = before.without(cable);
        assert_eq!(rest, defaults(["", "box", ""], ["mic", "", ""]));
        let now = defaults(["new"; 3], ["new"; 3]);
        let back = [(1, "box".to_string()), (0, "mic".into())];
        assert_eq!(rest.moved_to(&now, |id| id == "new"), back);
    }

    #[test]
    fn they_can_be_kept_in_a_file() {
        let d = defaults(["a", "b", ""], ["", "c", "d"]);
        let s = serde_json::to_string(&d).unwrap();
        assert_eq!(serde_json::from_str::<Defaults>(&s).unwrap(), d);
        assert_eq!(
            serde_json::from_str::<Defaults>("{}").unwrap(),
            Defaults::default()
        );
    }
}
