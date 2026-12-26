// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The keyboard while the window waits for the keys of a shortcut: the
//! modifiers that are down, and the keys pressed with them.
//!
//! On Windows the keys themselves are looked at instead of the window's
//! messages: egui has no name for the Windows key or Pause, and no message
//! comes at all for keys another program has taken as its shortcut. Those
//! must be seen, to be told that they are taken.

use crate::shortcuts::keys::Combo;
use eframe::egui;

/// What the keyboard does.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    /// The modifiers that are down.
    pub held: Combo,
    /// The keys pressed since the last look.
    pub pressed: Option<Combo>,
    /// The key pressed last is not up yet: it repeats.
    pub down: bool,
}

/// What a list of the keys that are down says.
#[cfg(any(windows, test))]
mod keys {
    use super::Combo;

    pub const SHIFT: u16 = 0x10;
    pub const CTRL: u16 = 0x11;
    pub const ALT: u16 = 0x12;
    pub const WIN: [u16; 2] = [0x5B, 0x5C];

    fn is_modifier(key: u16) -> bool {
        // the last six are the left and right ones of the first three
        [SHIFT, CTRL, ALT].contains(&key) || WIN.contains(&key) || (0xA0..=0xA5).contains(&key)
    }

    /// The modifiers among the keys `now` down, and the key that was not
    /// down `before`, with them. Without a `before` nothing counts as
    /// pressed: what is down at the first look (the Enter that pressed the
    /// button) was not pressed for this.
    pub fn read(before: Option<&[u16]>, now: &[u16]) -> (Combo, Option<Combo>) {
        let is = |key: u16| now.contains(&key);
        let held = Combo {
            ctrl: is(CTRL),
            alt: is(ALT),
            shift: is(SHIFT),
            win: WIN.into_iter().any(is),
            key: 0,
        };
        let new = |key: &&u16| !is_modifier(**key) && before.is_some_and(|b| !b.contains(key));
        let pressed = now.iter().find(new).map(|key| Combo { key: *key, ..held });
        (held, pressed)
    }
}

#[cfg(all(windows, not(test)))]
mod system {
    use super::{egui, keys::read, Look};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

    /// The user's keyboards, for the names of their keys.
    pub use crate::win::layout::all as layouts;

    /// A key is down for 30 ms at least when a finger pressed it.
    const EVERY: Duration = Duration::from_millis(5);

    /// Looked at by a thread of its own, for as long as this lives: a frame
    /// can take longer than a key is down.
    pub struct Keyboard(Arc<Mutex<Look>>);

    impl Keyboard {
        pub fn watch(ctx: &egui::Context) -> Keyboard {
            let seen = Arc::new(Mutex::new(Look::default()));
            let (told, ctx) = (Arc::downgrade(&seen), ctx.clone());
            let watch = move || {
                let mut before = None;
                let mut last = None;
                while let Some(seen) = told.upgrade() {
                    let now = keys_down();
                    let (held, pressed) = read(before.as_deref(), &now);
                    last = pressed.map(|p| p.key).or(last);
                    let down = last.is_some_and(|key| now.contains(&key));
                    before = Some(now);
                    let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
                    let news = pressed.is_some() || (seen.held, seen.down) != (held, down);
                    (seen.held, seen.down) = (held, down);
                    // the first of several counts until the window has it
                    seen.pressed = seen.pressed.or(pressed);
                    drop(seen);
                    if news {
                        ctx.request_repaint();
                    }
                    std::thread::sleep(EVERY);
                }
            };
            let thread = std::thread::Builder::new().name("keyboard".into());
            if let Err(e) = thread.spawn(watch) {
                eprintln!("[hushmic] window: the keyboard can't be watched ({e})");
            }
            Keyboard(seen)
        }

        pub fn look(&self, _: &egui::Context) -> Look {
            let mut seen = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let pressed = seen.pressed.take();
            Look { pressed, ..*seen }
        }
    }

    /// The keys that are down, but for the mouse's buttons.
    fn keys_down() -> Vec<u16> {
        // SAFETY: a plain call; the sign says "down".
        let down = |key: &u16| unsafe { GetAsyncKeyState((*key).into()) } < 0;
        // 3 is what Ctrl+Pause becomes
        [3].into_iter().chain(8..=0xFE).filter(down).collect()
    }
}

/// The same from egui's events, where the keys can't be looked at: a mock
/// window on another system, and tests.
#[cfg(not(all(windows, not(test))))]
mod system {
    use super::{egui, Combo, Look};
    use crate::shortcuts::keys::Layout;
    use std::cell::Cell;

    #[derive(Default)]
    pub struct Keyboard {
        down: Cell<bool>,
    }

    impl Keyboard {
        pub fn watch(_: &egui::Context) -> Keyboard {
            Keyboard::default()
        }

        pub fn look(&self, ctx: &egui::Context) -> Look {
            let held = |m: egui::Modifiers| Combo {
                ctrl: m.ctrl,
                alt: m.alt,
                shift: m.shift,
                ..Combo::default()
            };
            let press = |e: &egui::Event| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } => {
                    // no key has the number 0: that one has no name
                    let named = Combo::parse(key.name(), &layouts());
                    let key = named.map_or(0, |c| c.key);
                    Some(Combo {
                        key,
                        ..held(*modifiers)
                    })
                }
                _ => None,
            };
            ctx.input(|i| {
                for e in &i.events {
                    if let egui::Event::Key { pressed, .. } = e {
                        self.down.set(*pressed);
                    }
                }
                Look {
                    held: held(i.modifiers),
                    pressed: i.events.iter().find_map(press),
                    down: self.down.get(),
                }
            })
        }
    }

    /// A keyboard with the signs of the American one, and the @ of the
    /// German one on AltGr+Q.
    pub struct Plain;

    impl Layout for Plain {
        fn label(&self, key: u16) -> Option<char> {
            let (first, signs) = match key {
                0x30..=0x39 | 0x41..=0x5A => return Some(char::from(key as u8)),
                0xBA..=0xC0 => (0xBA, ";=,-./`"),
                0xDB..=0xDE => (0xDB, "[\\]'"),
                _ => return None,
            };
            signs.chars().nth((key - first).into())
        }
        fn with_alt_gr(&self, key: u16, shift: bool) -> Option<char> {
            (key == u16::from(b'Q') && !shift).then_some('@')
        }
    }

    pub fn layouts() -> Vec<Plain> {
        vec![Plain]
    }
}

pub use system::{layouts, Keyboard};

#[cfg(test)]
mod tests {
    use super::keys::*;
    use super::layouts;

    const M: u16 = b'M' as u16;
    const ENTER: u16 = 0x0D;

    #[test]
    fn a_key_counts_when_it_goes_down() {
        // the Enter that pressed "Set key" is still down at the first look
        assert_eq!(read(None, &[ENTER]).1, None);
        assert_eq!(read(Some(&[ENTER]), &[ENTER]).1, None);
        // then the modifiers, the left ones under both of their numbers
        let (held, pressed) = read(Some(&[ENTER]), &[CTRL, ALT, 0xA2, 0xA4]);
        assert_eq!(held.held(), ["Ctrl", "Alt"]);
        assert_eq!(pressed, None);
        // the key itself, once
        let before = [CTRL, ALT, 0xA2, 0xA4];
        let now = [CTRL, ALT, M, 0xA2, 0xA4];
        let (_, pressed) = read(Some(&before), &now);
        let text = pressed.and_then(|c| c.text(&layouts()));
        assert_eq!(text.as_deref(), Some("Ctrl+Alt+M"));
        assert_eq!(read(Some(&now), &now).1, None, "held on");
        // all of them between two looks
        let (_, pressed) = read(Some(&[]), &now);
        assert_eq!(
            pressed.map(|c| (c.ctrl, c.alt, c.key)),
            Some((true, true, M))
        );
        // either Windows key
        for win in WIN {
            assert!(read(Some(&[]), &[win]).0.win);
            assert_eq!(read(Some(&[]), &[win]).1, None);
        }
    }
}
