// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The keys of a shortcut where HushMic keeps them itself (Windows): how
//! the settings file writes them ("Ctrl+Alt+M"), and which of them may be
//! taken away from every other program.
//!
//! Only thinks, on every system. A key is Windows' number for it (its
//! "virtual key"); what the user's keyboards print on it and type with it
//! is asked through [`Layout`].

use super::Action;
use std::collections::BTreeMap;
use std::fmt;

/// A key, and the modifiers held down with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Combo {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// As it arrives: with Ctrl some keys are others ([`with_ctrl`]).
    pub key: u16,
}

/// A keyboard layout of the user's.
pub trait Layout {
    /// What is printed on `key`: the character it types by itself, in either
    /// case.
    fn label(&self, key: u16) -> Option<char>;
    /// What `key` types with AltGr, which is Ctrl+Alt to every program.
    fn with_alt_gr(&self, key: u16, shift: bool) -> Option<char>;
}

/// Why keys can't be a shortcut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Only Ctrl, Alt, Shift or Win.
    NoKey,
    /// Not the name of a key, or none of the user's keyboards has it.
    Unknown(String),
    /// The key alone or with Shift only: no other program would get it.
    NeedsModifier,
    /// They type this character.
    Types(char),
    /// Shift and a digit of the number pad, of which Windows makes another
    /// key (End of 1).
    Shifted,
    /// Pause, or what Windows takes for it, for an action that lasts as long
    /// as its key is held.
    NoHold,
    /// Another shortcut has them.
    Twice(Action),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Refusal::NoKey => write!(f, "one more key is needed, as in Ctrl+Alt+M"),
            Refusal::Unknown(name) => write!(f, "no key is called \"{name}\""),
            Refusal::NeedsModifier => write!(
                f,
                "Ctrl, Alt or Win is needed: without it no other app would get this key"
            ),
            Refusal::Types(c) => write!(f, "these keys type \"{c}\" on your keyboard"),
            Refusal::Shifted => write!(f, "with Shift this key is another one: leave Shift out"),
            Refusal::NoHold => write!(f, "Pause can't be held: it ends as soon as it is pressed"),
            Refusal::Twice(a) => write!(f, "{} has these keys", a.id()),
        }
    }
}

/// Pause while Ctrl is held ("Break").
const BREAK: u16 = 0x03;
const PAUSE: u16 = 0x13;
const ESC: u16 = 0x1B;
/// The number pad's keys that are others with Shift (while Num Lock is on).
const NUM_0: u16 = 0x60;
const NUM_9: u16 = 0x69;
const NUM_DECIMAL: u16 = 0x6E;
const F1: u16 = 0x70;
const F13: u16 = 0x7C;
const F24: u16 = 0x87;
const NUM_LOCK: u16 = 0x90;
const SCROLL_LOCK: u16 = 0x91;

/// The keys with the same name and number on every keyboard, beside the
/// letters, the digits and F1 to F24.
pub(crate) const NAMED: [(u16, &str); 51] = [
    (0x08, "Backspace"),
    (0x09, "Tab"),
    (0x0D, "Enter"),
    (PAUSE, "Pause"),
    (ESC, "Esc"),
    (0x20, "Space"),
    (0x21, "PageUp"),
    (0x22, "PageDown"),
    (0x23, "End"),
    (0x24, "Home"),
    (0x25, "Left"),
    (0x26, "Up"),
    (0x27, "Right"),
    (0x28, "Down"),
    (0x2C, "PrintScreen"),
    (0x2D, "Insert"),
    (0x2E, "Delete"),
    (0x5D, "Menu"),
    (NUM_0, "Num0"),
    (0x61, "Num1"),
    (0x62, "Num2"),
    (0x63, "Num3"),
    (0x64, "Num4"),
    (0x65, "Num5"),
    (0x66, "Num6"),
    (0x67, "Num7"),
    (0x68, "Num8"),
    (NUM_9, "Num9"),
    (0x6A, "NumMultiply"),
    (0x6B, "NumPlus"),
    (0x6D, "NumMinus"),
    (NUM_DECIMAL, "NumDecimal"),
    (0x6F, "NumDivide"),
    (SCROLL_LOCK, "ScrollLock"),
    (0xA6, "BrowserBack"),
    (0xA7, "BrowserForward"),
    (0xA8, "BrowserRefresh"),
    (0xAA, "BrowserSearch"),
    (0xAC, "BrowserHome"),
    (0xAD, "VolumeMute"),
    (0xAE, "VolumeDown"),
    (0xAF, "VolumeUp"),
    (0xB0, "MediaNext"),
    (0xB1, "MediaPrevious"),
    (0xB2, "MediaStop"),
    (0xB3, "MediaPlay"),
    (0xB4, "LaunchMail"),
    (0xB5, "LaunchMedia"),
    (0xB6, "LaunchApp1"),
    (0xB7, "LaunchApp2"),
    (NUM_LOCK, "NumLock"),
];

/// Characters that are written out: they would be hard to see between plus
/// signs.
const SPELLED: [(char, &str); 4] = [
    ('+', "Plus"),
    ('-', "Minus"),
    (',', "Comma"),
    ('.', "Period"),
];

/// Other names people know a key by.
const ALSO: [(&str, &str); 21] = [
    ("Escape", "Esc"),
    ("Return", "Enter"),
    ("PgUp", "PageUp"),
    ("PgDn", "PageDown"),
    ("Del", "Delete"),
    ("Ins", "Insert"),
    ("Break", "Pause"),
    ("Scroll", "ScrollLock"),
    ("Print", "PrintScreen"),
    ("PrtSc", "PrintScreen"),
    ("ArrowLeft", "Left"),
    ("ArrowUp", "Up"),
    ("ArrowRight", "Right"),
    ("ArrowDown", "Down"),
    ("Dot", "."),
    ("Slash", "/"),
    ("Backslash", "\\"),
    ("Semicolon", ";"),
    ("Equals", "="),
    ("Quote", "'"),
    ("Backtick", "`"),
];

/// The keys that type a character, whose names are the layout's.
pub(crate) fn typing_keys() -> impl Iterator<Item = u16> {
    (0x30..=0x39)
        .chain(0x41..=0x5A)
        .chain(0xBA..=0xC2)
        .chain(0xDB..=0xDF)
        .chain([0xE2])
}

/// What arrives for `key` while Ctrl is held, `alone` or with Alt or Shift.
fn with_ctrl(key: u16, alone: bool) -> u16 {
    match key {
        PAUSE => BREAK,
        SCROLL_LOCK if alone => BREAK,
        NUM_LOCK if alone => PAUSE,
        _ => key,
    }
}

fn same_letter(a: char, b: char) -> bool {
    a.to_lowercase().eq(b.to_lowercase())
}

/// The first key of a layout with this character on it.
fn with_label(layout: &impl Layout, c: char) -> Option<u16> {
    typing_keys().find(|k| layout.label(*k).is_some_and(|label| same_letter(label, c)))
}

/// The character a key is called by: one that means this key on each of the
/// user's keyboards, whichever is in use. None: it has none. Many layouts
/// have the same character on two keys, as "\\" on the American one, whose
/// second key beside the left Shift not every keyboard has.
fn labelled(key: u16, layouts: &[impl Layout]) -> Option<char> {
    // The capital, unless that is two letters, or another letter's: that of
    // "µ" is the Greek one that looks like an M.
    let capital = |c: char| {
        let mut capital = c.to_uppercase();
        match (capital.next(), capital.next()) {
            (Some(one), None) if same_letter(one, c) => one,
            _ => c,
        }
    };
    // Those would be taken for the keys that go by them.
    let free = |c: &char| !c.is_ascii_alphanumeric() && !c.is_whitespace() && !c.is_control();
    let means_it = |c: &char| {
        let mut keys = layouts.iter().filter_map(|l| with_label(l, *c));
        keys.all(|k| k == key)
    };
    let labels = layouts.iter().filter_map(|l| l.label(key));
    labels.map(capital).filter(free).find(means_it)
}

/// What the key is called.
fn name(key: u16, layouts: &[impl Layout]) -> Option<String> {
    if let Some((_, name)) = NAMED.iter().find(|(k, _)| *k == key) {
        return Some(name.to_string());
    }
    match key {
        0x30..=0x39 | 0x41..=0x5A => Some(char::from(key as u8).into()),
        F1..=F24 => Some(format!("F{}", key - F1 + 1)),
        _ if typing_keys().any(|k| k == key) => {
            let Some(c) = labelled(key, layouts) else {
                return Some(format!("Vk{key:02X}"));
            };
            let spelled = SPELLED.iter().find(|(s, _)| *s == c);
            Some(spelled.map_or_else(|| c.into(), |(_, name)| name.to_string()))
        }
        _ => None,
    }
}

/// The key in "VkE2", as one without a character of its own is written: by
/// its number.
fn numbered(word: &str) -> Option<u16> {
    let (vk, number) = word.split_at_checked(2)?;
    let number = u16::from_str_radix(number, 16).ok()?;
    let is_it = |k: &u16| *k == number && vk.eq_ignore_ascii_case("vk");
    typing_keys().find(is_it)
}

/// The key called `word`.
fn key_called(word: &str, layouts: &[impl Layout]) -> Option<u16> {
    let is = |name: &str| name.eq_ignore_ascii_case(word);
    if let Some((_, usual)) = ALSO.iter().find(|(other, _)| is(other)) {
        return key_called(usual, layouts);
    }
    if let Some((key, _)) = NAMED.iter().find(|(_, name)| is(name)) {
        return Some(*key);
    }
    let one = |word: &str| {
        let mut chars = word.chars();
        chars.next().filter(|_| chars.next().is_none())
    };
    let c = match SPELLED.iter().find(|(_, name)| is(name)) {
        Some((c, _)) => Some(*c),
        None => one(word),
    };
    match c {
        Some(c) if c.is_ascii_alphanumeric() => Some(c.to_ascii_uppercase() as u16),
        Some(c) => layouts.iter().find_map(|l| with_label(l, c)),
        None => numbered(word).or_else(|| {
            let n: u16 = word.strip_prefix(['F', 'f'])?.parse().ok()?;
            (1..=24).contains(&n).then(|| F1 + n - 1)
        }),
    }
}

/// Characters people write with AltGr. The others there ("µ", "²") nobody
/// misses, and one of them is on the key of Ctrl+Alt+M on many keyboards.
fn is_written(c: char) -> bool {
    c.is_ascii_graphic() || c == '€' || (c.is_alphabetic() && c != 'µ' && c != 'μ')
}

impl Combo {
    /// The keys in `text`, as [`Combo::text`] writes them or a person would
    /// ("ctrl + alt + m").
    pub fn parse(text: &str, layouts: &[impl Layout]) -> Result<Combo, Refusal> {
        let text = text.trim();
        let (held, key) = match text.strip_suffix('+') {
            // "Ctrl++": the plus itself
            Some(held) if held.is_empty() || held.trim_end().ends_with('+') => (held, "+"),
            _ => text.rsplit_once('+').unwrap_or(("", text)),
        };
        let mut combo = Combo::default();
        for word in held.split('+').map(str::trim).filter(|w| !w.is_empty()) {
            if !combo.hold(word) {
                return Err(Refusal::Unknown(word.into()));
            }
        }
        let key = key.trim();
        if key.is_empty() || Combo::default().hold(key) {
            return Err(Refusal::NoKey);
        }
        combo.key = key_called(key, layouts).ok_or_else(|| Refusal::Unknown(key.into()))?;
        if combo.ctrl {
            combo.key = with_ctrl(combo.key, !combo.alt && !combo.shift);
        }
        Ok(combo)
    }

    /// Add the modifier called `word`; false: there is none.
    fn hold(&mut self, word: &str) -> bool {
        match word.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => self.ctrl = true,
            "alt" => self.alt = true,
            "altgr" => (self.ctrl, self.alt) = (true, true),
            "shift" => self.shift = true,
            "win" | "windows" | "super" | "meta" => self.win = true,
            _ => return false,
        }
        true
    }

    /// The names of the modifiers, in the order Windows writes them.
    pub(crate) fn held(&self) -> Vec<&'static str> {
        [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
            (self.win, "Win"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect()
    }

    /// As the settings file and the window write it, without spaces. None:
    /// the key has no name.
    pub fn text(&self, layouts: &[impl Layout]) -> Option<String> {
        let key = match self.key {
            BREAK => PAUSE,
            PAUSE if self.ctrl => NUM_LOCK,
            key => key,
        };
        let key = name(key, layouts)?;
        let mut words: Vec<&str> = self.held();
        words.push(&key);
        Some(words.join("+"))
    }

    /// Whether every other program can do without these keys: once they are
    /// a shortcut, no program gets them.
    pub fn allowed(&self, layouts: &[impl Layout]) -> Result<(), Refusal> {
        // Keys no program is typed in with.
        let spare = matches!(self.key, F13..=F24 | PAUSE | SCROLL_LOCK);
        if !(self.ctrl || self.alt || self.win || spare) {
            return Err(Refusal::NeedsModifier);
        }
        if self.shift && matches!(self.key, NUM_0..=NUM_9 | NUM_DECIMAL) {
            return Err(Refusal::Shifted);
        }
        if self.ctrl && self.alt && !self.win {
            let written = layouts
                .iter()
                .filter_map(|l| l.with_alt_gr(self.key, self.shift))
                .find(|c| is_written(*c));
            if let Some(c) = written {
                return Err(Refusal::Types(c));
            }
        }
        Ok(())
    }

    /// The same for what `action` does with them. Keyboards send the release
    /// of Pause along with its press. What Ctrl made of Scroll Lock and Num
    /// Lock is never released if Ctrl is let go first.
    pub fn allowed_for(&self, action: Action, layouts: &[impl Layout]) -> Result<(), Refusal> {
        self.allowed(layouts)?;
        let hold = matches!(action, Action::PushToTalk | Action::PushToMute);
        if hold && matches!(self.key, PAUSE | BREAK) {
            return Err(Refusal::NoHold);
        }
        Ok(())
    }
}

/// `text` as HushMic writes it ("ctrl+alt+m" is "Ctrl+Alt+M"), if it can be
/// the shortcut for `action`.
pub fn spelled(text: &str, action: Action, layouts: &[impl Layout]) -> Result<String, Refusal> {
    let combo = Combo::parse(text, layouts)?;
    combo.allowed_for(action, layouts)?;
    combo
        .text(layouts)
        .ok_or_else(|| Refusal::Unknown(text.into()))
}

/// What the settings' table (`Config::shortcut_keys`) asks for. Anything may
/// be written there by hand: the first of two equal ones has the keys, and
/// what can't be keys says why.
pub fn wanted(
    table: &BTreeMap<String, String>,
    layouts: &[impl Layout],
) -> Vec<(Action, Result<Combo, Refusal>)> {
    let mut all: Vec<(Action, Result<Combo, Refusal>)> = Vec::new();
    for a in Action::ALL {
        let Some(text) = table.get(a.id()).filter(|t| !t.trim().is_empty()) else {
            continue;
        };
        let mut combo = Combo::parse(text, layouts);
        if let Ok(c) = combo {
            if let Err(why) = c.allowed_for(a, layouts) {
                combo = Err(why);
            } else if let Some((first, _)) = all.iter().find(|(_, other)| *other == Ok(c)) {
                combo = Err(Refusal::Twice(*first));
            }
        }
        all.push((a, combo));
    }
    all
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A layout, by what its keys type.
    pub(crate) struct Table {
        pub plain: &'static [(u16, char)],
        pub alt_gr: &'static [(u16, char)],
        pub alt_gr_shift: &'static [(u16, char)],
    }

    impl Layout for Table {
        fn label(&self, key: u16) -> Option<char> {
            let own = self.plain.iter().find(|(k, _)| *k == key);
            own.map(|(_, c)| *c).or(match key {
                0x30..=0x39 | 0x41..=0x5A => Some(char::from(key as u8)),
                _ => None,
            })
        }
        fn with_alt_gr(&self, key: u16, shift: bool) -> Option<char> {
            let table = if shift {
                self.alt_gr_shift
            } else {
                self.alt_gr
            };
            table.iter().find(|(k, _)| *k == key).map(|(_, c)| *c)
        }
    }

    pub(crate) const US: Table = Table {
        plain: &[
            (0xBA, ';'),
            (0xBB, '='),
            (0xBC, ','),
            (0xBD, '-'),
            (0xBE, '.'),
            (0xBF, '/'),
            (0xC0, '`'),
            (0xDB, '['),
            (0xDC, '\\'),
            (0xDD, ']'),
            (0xDE, '\''),
        ],
        alt_gr: &[],
        alt_gr_shift: &[],
    };
    pub(crate) const GERMAN: Table = Table {
        plain: &[
            (0xBA, 'ü'),
            (0xBB, '+'),
            (0xBC, ','),
            (0xBD, '-'),
            (0xBE, '.'),
            (0xBF, '#'),
            (0xC0, 'ö'),
            (0xDB, 'ß'),
            (0xDC, '^'),
            (0xDD, '´'),
            (0xDE, 'ä'),
            (0xE2, '<'),
        ],
        alt_gr: &[
            (0x51, '@'),
            (0x45, '€'),
            (0x4D, 'µ'),
            (0x32, '²'),
            (0x37, '{'),
        ],
        alt_gr_shift: &[],
    };
    const POLISH: Table = Table {
        plain: US.plain,
        alt_gr: &[(0x41, 'ą')],
        alt_gr_shift: &[(0x41, 'Ą')],
    };
    const FRENCH: Table = Table {
        plain: &[(0x31, '&'), (0x30, 'à'), (0xBF, ':'), (0xBC, ',')],
        alt_gr: &[],
        alt_gr_shift: &[],
    };
    const RUSSIAN: Table = Table {
        plain: &[(0x41, 'Ф'), (0x4D, 'Ь'), (0xC0, 'Ё')],
        alt_gr: &[],
        alt_gr_shift: &[],
    };

    fn parsed(text: &str, layout: &Table) -> Result<Combo, Refusal> {
        Combo::parse(text, std::slice::from_ref(layout))
    }

    impl Layout for &Table {
        fn label(&self, key: u16) -> Option<char> {
            (*self).label(key)
        }
        fn with_alt_gr(&self, key: u16, shift: bool) -> Option<char> {
            (*self).with_alt_gr(key, shift)
        }
    }

    const CTRL_ALT_M: Combo = Combo {
        ctrl: true,
        alt: true,
        shift: false,
        win: false,
        key: 0x4D,
    };

    #[test]
    fn people_write_keys_in_many_ways() {
        for text in [
            "Ctrl+Alt+M",
            "ctrl+alt+m",
            " Ctrl + Alt + M ",
            "Alt+Control+M",
            "AltGr+M",
        ] {
            assert_eq!(parsed(text, &US), Ok(CTRL_ALT_M), "{text}");
        }
        for (text, key) in [
            ("Win+F5", 0x74),
            ("Win+f24", 0x87),
            ("Win+Pause", 0x13),
            ("Win+Break", 0x13),
            ("Win+Return", 0x0D),
            ("Win+pgdn", 0x22),
            ("Win+Num7", 0x67),
            ("Win+7", 0x37),
            ("Win+Period", 0xBE),
            ("Win+.", 0xBE),
            ("Win+Slash", 0xBF),
            ("Super+/", 0xBF),
        ] {
            assert_eq!(parsed(text, &US).map(|c| (c.win, c.key)), Ok((true, key)));
        }
        // the plus is a key too
        for text in ["Ctrl+Plus", "Ctrl++", "Ctrl + +"] {
            assert_eq!(parsed(text, &GERMAN).map(|c| c.key), Ok(0xBB), "{text}");
        }
        assert_eq!(parsed("+", &GERMAN).map(|c| c.key), Ok(0xBB));
    }

    #[test]
    fn what_is_no_key_says_so() {
        let unknown = |w: &str| Err(Refusal::Unknown(w.into()));
        assert_eq!(parsed("Ctrl+Hyper+M", &US), unknown("Hyper"));
        assert_eq!(parsed("Ctrl+Mouse4", &US), unknown("Mouse4"));
        assert_eq!(parsed("Ctrl+F25", &US), unknown("F25"));
        assert_eq!(parsed("Ctrl+F0", &US), unknown("F0"));
        // a number goes with "Vk", and is one of a key that types
        for word in ["XxE2", "VkE", "Vk1E2", "Vk70", "VkÖ"] {
            assert_eq!(parsed(&format!("Ctrl+{word}"), &US), unknown(word));
        }
        assert_eq!(parsed("Ctrl+Ö", &US), unknown("Ö"));
        for text in ["", "Ctrl", "Ctrl+", "Ctrl+Alt", "Shift+Win"] {
            assert_eq!(parsed(text, &US), Err(Refusal::NoKey), "{text}");
        }
    }

    #[test]
    fn every_name_is_read_back_as_its_key() {
        let layouts = [&GERMAN, &US];
        let keys = NAMED
            .iter()
            .map(|(k, _)| *k)
            .chain(F1..=F24)
            .chain(typing_keys());
        let mut names = Vec::new();
        for key in keys {
            let combo = Combo {
                alt: true,
                key,
                ..Combo::default()
            };
            let text = combo.text(&layouts).unwrap();
            assert!(!text.contains(' '), "{text}");
            assert_eq!(Combo::parse(&text, &layouts), Ok(combo), "{text}");
            names.push(text);
        }
        let all = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), all, "two keys with one name");
    }

    /// What is written with one keyboard in use is read with another one.
    #[test]
    fn a_name_means_its_key_whichever_keyboard_is_in_use() {
        // Windows' own for the United States and France, with all keys.
        let us = Table {
            plain: &[
                (0xBA, ';'),
                (0xBB, '='),
                (0xBC, ','),
                (0xBD, '-'),
                (0xBE, '.'),
                (0xBF, '/'),
                (0xC0, '`'),
                (0xDB, '['),
                (0xDC, '\\'),
                (0xDD, ']'),
                (0xDE, '\''),
                (0xE2, '\\'),
            ],
            alt_gr: &[],
            alt_gr_shift: &[],
        };
        let french = Table {
            plain: &[
                (0xBA, '$'),
                (0xBB, '='),
                (0xBC, ','),
                (0xBE, ';'),
                (0xBF, ':'),
                (0xC0, 'ù'),
                (0xDB, ')'),
                (0xDC, '*'),
                (0xDD, '^'),
                (0xDE, '²'),
                (0xDF, '!'),
                (0xE2, '<'),
            ],
            alt_gr: &[],
            alt_gr_shift: &[],
        };
        let all = [&us, &french, &GERMAN];
        for (a, b) in [(0, 1), (1, 0), (0, 2), (2, 0), (1, 2), (2, 1), (0, 0)] {
            let (written, read) = ([all[a], all[b]], [all[b], all[a]]);
            for key in typing_keys() {
                let combo = Combo {
                    alt: true,
                    key,
                    ..Combo::default()
                };
                let text = combo.text(&written).unwrap();
                assert_eq!(Combo::parse(&text, &read), Ok(combo), "{text} {a} {b}");
            }
        }
        let called = |key, layouts: &[&Table]| name(key, layouts).unwrap();
        assert_eq!(called(0xDC, &[&us]), "\\");
        assert_eq!(called(0xE2, &[&us]), "VkE2", "the other one with this");
        assert_eq!(called(0xE2, &[&us, &GERMAN]), "<");
        assert_eq!(called(0xBE, &[&french, &us]), "Period", "\";\" is another");
        assert_eq!(called(0xBE, &[&french]), ";");
        assert_eq!(called(0xC0, &[&GERMAN, &us]), "Ö");
    }

    #[test]
    fn a_key_is_called_by_what_is_printed_on_it() {
        let text = |key, layout: &Table| {
            let c = Combo {
                ctrl: true,
                shift: true,
                key,
                ..Combo::default()
            };
            c.text(std::slice::from_ref(layout))
        };
        let is = |s: &str| Some(format!("Ctrl+Shift+{s}"));
        assert_eq!(text(0xC0, &GERMAN), is("Ö"));
        assert_eq!(text(0xC0, &US), is("`"));
        assert_eq!(text(0xDB, &GERMAN), is("ß"), "no capital of one letter");
        let belgian = Table {
            plain: &[(0xDC, 'µ')],
            alt_gr: &[],
            alt_gr_shift: &[],
        };
        assert_eq!(text(0xDC, &belgian), is("µ"), "its capital is not its own");
        assert_eq!(parsed("Ctrl+µ", &belgian).map(|c| c.key), Ok(0xDC));
        assert_eq!(text(0xBB, &GERMAN), is("Plus"));
        // letters and digits everywhere by themselves, whatever they type
        assert_eq!(text(0x31, &FRENCH), is("1"));
        assert_eq!(text(0x41, &RUSSIAN), is("A"));
        assert_eq!(parsed("Ctrl+&", &FRENCH).map(|c| c.key), Ok(0x31));
        assert_eq!(parsed("Ctrl+ф", &RUSSIAN).map(|c| c.key), Ok(0x41));
        // set with one layout, read with the other one in use
        let both = [&US, &GERMAN];
        assert_eq!(Combo::parse("Ctrl+Ö", &both).map(|c| c.key), Ok(0xC0));
    }

    #[test]
    fn keys_that_programs_need_are_not_taken_from_them() {
        let check = |text: &str, layout: &Table| {
            let layout = std::slice::from_ref(layout);
            Combo::parse(text, layout).unwrap().allowed(layout)
        };
        for text in [
            "M",
            "Shift+M",
            "F12",
            "Shift+F1",
            "Enter",
            "Num0",
            "MediaPlay",
        ] {
            assert_eq!(check(text, &US), Err(Refusal::NeedsModifier), "{text}");
        }
        for text in [
            "F13",
            "F24",
            "Pause",
            "ScrollLock",
            "Shift+F13",
            "Win+M",
            "Alt+M",
            "Ctrl+M",
        ] {
            assert_eq!(check(text, &US), Ok(()), "{text}");
        }
        // no press of these ever arrives
        for text in ["Ctrl+Shift+Num1", "Alt+Shift+NumDecimal"] {
            assert_eq!(check(text, &US), Err(Refusal::Shifted), "{text}");
        }
        for text in ["Ctrl+Num1", "Ctrl+Shift+NumPlus", "Ctrl+Shift+1"] {
            assert_eq!(check(text, &US), Ok(()), "{text}");
        }
        // what AltGr types
        assert_eq!(check("Ctrl+Alt+Q", &GERMAN), Err(Refusal::Types('@')));
        assert_eq!(check("Ctrl+Alt+E", &GERMAN), Err(Refusal::Types('€')));
        assert_eq!(check("Ctrl+Alt+A", &POLISH), Err(Refusal::Types('ą')));
        assert_eq!(check("Ctrl+Alt+Shift+A", &POLISH), Err(Refusal::Types('Ą')));
        assert_eq!(check("Ctrl+Alt+Q", &US), Ok(()));
        assert_eq!(check("Ctrl+Alt+Win+Q", &GERMAN), Ok(()));
        assert_eq!(check("Ctrl+Alt+Shift+Q", &GERMAN), Ok(()));
        // nobody misses those
        assert_eq!(check("Ctrl+Alt+M", &GERMAN), Ok(()));
        assert_eq!(check("Ctrl+Alt+2", &GERMAN), Ok(()));
        // any of the user's keyboards counts
        let both = [&US, &GERMAN];
        let q = Combo::parse("Ctrl+Alt+Q", &both).unwrap();
        assert_eq!(q.allowed(&both), Err(Refusal::Types('@')));
    }

    #[test]
    fn there_is_one_way_to_write_each() {
        let us = [&US];
        let (mute, talk) = (Action::ToggleMute, Action::PushToTalk);
        for (text, action, is) in [
            ("alt+ctrl+m", mute, Ok("Ctrl+Alt+M")),
            ("win + shift + return", talk, Ok("Shift+Win+Enter")),
            ("f13", talk, Ok("F13")),
            ("k", mute, Err(Refusal::NeedsModifier)),
            ("ctrl+fn", mute, Err(Refusal::Unknown("fn".into()))),
            ("pause", mute, Ok("Pause")),
            ("pause", talk, Err(Refusal::NoHold)),
        ] {
            assert_eq!(spelled(text, action, &us), is.map(String::from), "{text}");
        }
    }

    #[test]
    fn a_table_written_by_hand_gives_what_can_be_given() {
        let table: BTreeMap<String, String> = [
            ("toggle-mute", "ctrl+alt+m"),
            ("toggle-bypass", "Ctrl+Alt+Mouse5"),
            ("push-to-talk", "Control+Alt+M"),
            ("push-to-mute", " "),
            ("make-coffee", "Ctrl+Alt+C"),
        ]
        .map(|(a, k)| (a.to_string(), k.to_string()))
        .into();
        assert_eq!(
            wanted(&table, &[&US]),
            [
                (Action::ToggleMute, Ok(CTRL_ALT_M)),
                (Action::ToggleBypass, Err(Refusal::Unknown("Mouse5".into()))),
                (Action::PushToTalk, Err(Refusal::Twice(Action::ToggleMute))),
            ]
        );
        assert_eq!(wanted(&BTreeMap::new(), &[&US]), []);
    }

    #[test]
    fn with_ctrl_some_keys_are_others() {
        let layouts = [&US];
        for (text, key, is) in [
            ("Pause", PAUSE, "Pause"),
            ("Alt+Pause", PAUSE, "Alt+Pause"),
            ("Ctrl+Pause", BREAK, "Ctrl+Pause"),
            ("Ctrl+Alt+Pause", BREAK, "Ctrl+Alt+Pause"),
            // the same to Windows
            ("Ctrl+ScrollLock", BREAK, "Ctrl+Pause"),
            ("Ctrl+NumLock", PAUSE, "Ctrl+NumLock"),
            ("Ctrl+Alt+ScrollLock", SCROLL_LOCK, "Ctrl+Alt+ScrollLock"),
            ("Ctrl+Shift+NumLock", NUM_LOCK, "Ctrl+Shift+NumLock"),
            ("Alt+NumLock", NUM_LOCK, "Alt+NumLock"),
        ] {
            let combo = Combo::parse(text, &layouts).unwrap();
            assert_eq!(combo.key, key, "{text}");
            assert_eq!(combo.text(&layouts).as_deref(), Some(is), "{text}");
            assert_eq!(Combo::parse(is, &layouts), Ok(combo), "{text}");
        }
    }

    #[test]
    fn pause_toggles_but_holds_nothing() {
        let layouts = [&US];
        for text in ["Pause", "Ctrl+Pause", "Ctrl+ScrollLock", "Ctrl+NumLock"] {
            let combo = Combo::parse(text, &layouts).unwrap();
            for (action, is) in [
                (Action::ToggleMute, Ok(())),
                (Action::ToggleBypass, Ok(())),
                (Action::PushToTalk, Err(Refusal::NoHold)),
                (Action::PushToMute, Err(Refusal::NoHold)),
            ] {
                assert_eq!(combo.allowed_for(action, &layouts), is, "{text}");
            }
        }
        // the other rules come first
        let m = Combo::parse("M", &layouts).unwrap();
        let talk = Action::PushToTalk;
        assert_eq!(m.allowed_for(talk, &layouts), Err(Refusal::NeedsModifier));
        let table = [("push-to-talk".to_string(), "Pause".to_string())].into();
        assert_eq!(wanted(&table, &layouts), [(talk, Err(Refusal::NoHold))]);
    }

    #[test]
    fn a_refusal_says_what_to_do_in_a_line() {
        for (r, says) in [
            (Refusal::NoKey, "one more key is needed, as in Ctrl+Alt+M"),
            (Refusal::Unknown("Fn".into()), "no key is called \"Fn\""),
            (
                Refusal::Types('@'),
                "these keys type \"@\" on your keyboard",
            ),
            (
                Refusal::Shifted,
                "with Shift this key is another one: leave Shift out",
            ),
            (
                Refusal::Twice(Action::ToggleMute),
                "toggle-mute has these keys",
            ),
            (
                Refusal::NoHold,
                "Pause can't be held: it ends as soon as it is pressed",
            ),
        ] {
            assert_eq!(r.to_string(), says);
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_numbers_are_windows_own() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse as w;
        for (name, number) in [
            ("Backspace", w::VK_BACK),
            ("Tab", w::VK_TAB),
            ("Enter", w::VK_RETURN),
            ("Pause", w::VK_PAUSE),
            ("Esc", w::VK_ESCAPE),
            ("Space", w::VK_SPACE),
            ("PageUp", w::VK_PRIOR),
            ("PageDown", w::VK_NEXT),
            ("End", w::VK_END),
            ("Home", w::VK_HOME),
            ("Left", w::VK_LEFT),
            ("Up", w::VK_UP),
            ("Right", w::VK_RIGHT),
            ("Down", w::VK_DOWN),
            ("PrintScreen", w::VK_SNAPSHOT),
            ("Insert", w::VK_INSERT),
            ("Delete", w::VK_DELETE),
            ("Menu", w::VK_APPS),
            ("Num0", w::VK_NUMPAD0),
            ("Num1", w::VK_NUMPAD1),
            ("Num2", w::VK_NUMPAD2),
            ("Num3", w::VK_NUMPAD3),
            ("Num4", w::VK_NUMPAD4),
            ("Num5", w::VK_NUMPAD5),
            ("Num6", w::VK_NUMPAD6),
            ("Num7", w::VK_NUMPAD7),
            ("Num8", w::VK_NUMPAD8),
            ("Num9", w::VK_NUMPAD9),
            ("NumMultiply", w::VK_MULTIPLY),
            ("NumPlus", w::VK_ADD),
            ("NumMinus", w::VK_SUBTRACT),
            ("NumDecimal", w::VK_DECIMAL),
            ("NumDivide", w::VK_DIVIDE),
            ("ScrollLock", w::VK_SCROLL),
            ("BrowserBack", w::VK_BROWSER_BACK),
            ("BrowserForward", w::VK_BROWSER_FORWARD),
            ("BrowserRefresh", w::VK_BROWSER_REFRESH),
            ("BrowserSearch", w::VK_BROWSER_SEARCH),
            ("BrowserHome", w::VK_BROWSER_HOME),
            ("VolumeMute", w::VK_VOLUME_MUTE),
            ("VolumeDown", w::VK_VOLUME_DOWN),
            ("VolumeUp", w::VK_VOLUME_UP),
            ("MediaNext", w::VK_MEDIA_NEXT_TRACK),
            ("MediaPrevious", w::VK_MEDIA_PREV_TRACK),
            ("MediaStop", w::VK_MEDIA_STOP),
            ("MediaPlay", w::VK_MEDIA_PLAY_PAUSE),
            ("LaunchMail", w::VK_LAUNCH_MAIL),
            ("LaunchMedia", w::VK_LAUNCH_MEDIA_SELECT),
            ("LaunchApp1", w::VK_LAUNCH_APP1),
            ("LaunchApp2", w::VK_LAUNCH_APP2),
            ("NumLock", w::VK_NUMLOCK),
        ] {
            assert!(NAMED.contains(&(number, name)), "{name} is {number:#x}");
        }
        assert_eq!((F1, F13, F24), (w::VK_F1, w::VK_F13, w::VK_F24));
        assert_eq!(BREAK, w::VK_CANCEL);
    }
}
