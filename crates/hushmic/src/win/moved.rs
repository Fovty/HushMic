// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Windows may choose a sound device as the default one when it sees it for
//! the first time. After the setup of VB-CABLE everything the computer plays
//! would go into the call, and nobody at the computer would hear it. So what
//! was the default before HushMic's devices came is chosen again.

use super::live::Sound;
use hushmic_live::defaults::Defaults;
use hushmic_live::proto::Installed;

/// Waits for HushMic's devices to come for the first time, and holds what
/// was the default until then.
pub struct Moved {
    before: Option<Defaults>,
    /// There was no VB-CABLE at the last look. (One that is switched off
    /// and on again was there.)
    no_cable: bool,
    /// The USB microphone goes and comes with HushMic. Once Windows knows
    /// it, a default it becomes is what the user chose.
    usb_seen: bool,
}

impl Moved {
    pub fn new(usb_seen: bool) -> Moved {
        Moved {
            before: None,
            no_cable: false,
            usb_seen,
        }
    }

    /// After every look: one of ours has just come, and these are the
    /// defaults from before it. `defaults` asks Windows for the present
    /// ones.
    pub fn look(
        &mut self,
        sound: &Sound,
        defaults: impl FnOnce() -> Option<Defaults>,
    ) -> Option<Defaults> {
        if !sound.service {
            return None;
        }
        let cable = matches!(sound.cable, Installed::Yes { .. });
        let usb = sound.usb_microphone.is_some();
        let came = (cable && self.no_cable) || (usb && !self.usb_seen);
        self.no_cable = matches!(sound.cable, Installed::No | Installed::Restart);
        self.usb_seen |= usb;
        if came {
            return self.before.take();
        }
        if !cable || !self.usb_seen {
            self.before = defaults();
        }
        None
    }
}

/// Chooses the default devices from `before` again, should Windows make
/// HushMic's new ones the default within the next seconds. Returns at once.
#[cfg(windows)]
pub fn give_back(before: Defaults) {
    use hushmic_live::ends::{kind, Kind};
    use hushmic_live::win::{devices, policy};
    use std::time::{Duration, Instant};
    /// It takes Windows a moment, for each of the default's three roles.
    const FOR: Duration = Duration::from_secs(10);
    const EVERY: Duration = Duration::from_millis(500);
    /// After that a change is the user's.
    const ONCE_DONE: Duration = Duration::from_secs(2);

    let watch = move || {
        let mut end = Instant::now() + FOR;
        while Instant::now() < end {
            std::thread::sleep(EVERY);
            let ours: Vec<String> = (devices::facts().ends.into_iter())
                .filter(|e| matches!(kind(e), Kind::Own(_)))
                .map(|e| e.id)
                .collect();
            match policy::give_back(&before, |id| ours.iter().any(|o| o == id)) {
                Ok(0) => {}
                Ok(_) => {
                    eprintln!(
                        "[hushmic] Windows had made HushMic's new device a default one; the \
                         device from before is chosen again"
                    );
                    end = end.min(Instant::now() + ONCE_DONE);
                }
                Err(e) => {
                    eprintln!("[hushmic] the default sound device stays as Windows set it: {e}");
                    return;
                }
            }
        }
    };
    let name = "hushmic-defaults".to_string();
    if let Err(e) = std::thread::Builder::new().name(name).spawn(watch) {
        eprintln!("hushmic: cannot start the thread that looks after the default devices: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults(play: &str) -> Defaults {
        Defaults {
            play: [Some(play.into()), None, None],
            ..Defaults::default()
        }
    }

    fn sound(cable: Installed, usb: bool) -> Sound {
        Sound {
            service: true,
            cable,
            usb_microphone: usb.then(|| "Microphone (HushMic)".into()),
            ..Sound::default()
        }
    }

    fn yes() -> Installed {
        Installed::Yes {
            version: "3.5.2.0".into(),
        }
    }

    #[test]
    fn a_cable_that_is_set_up_while_hushmic_runs() {
        let mut m = Moved::new(true);
        let now = |d: &str| Some(defaults(d));
        assert_eq!(m.look(&sound(Installed::No, false), || now("box")), None);
        // The user takes another one, and then runs the setup.
        assert_eq!(
            m.look(&sound(Installed::No, false), || now("headset")),
            None
        );
        // The service is restarted by it: nothing is known then.
        assert_eq!(
            m.look(&Sound::default(), || panic!("asked for nothing")),
            None
        );
        let came = m.look(&sound(yes(), false), || panic!("too late"));
        assert_eq!(came, now("headset"));
        // What the user does from now on is his business.
        let later = m.look(&sound(yes(), false), || panic!("asked for nothing"));
        assert_eq!(later, None);
    }

    #[test]
    fn a_cable_that_was_there_already_took_nothing() {
        let mut m = Moved::new(true);
        let now = || Some(defaults("box"));
        assert_eq!(m.look(&sound(yes(), false), now), None);
        // Switched off and on again by the user.
        let off = Installed::Off {
            version: "3.5.2.0".into(),
        };
        assert_eq!(m.look(&sound(off, false), now), None);
        assert_eq!(m.look(&sound(yes(), false), now), None);
    }

    #[test]
    fn the_usb_microphone_counts_only_the_first_time() {
        let mut m = Moved::new(false);
        let now = || Some(defaults("box"));
        assert_eq!(m.look(&sound(yes(), false), now), None);
        assert_eq!(m.look(&sound(yes(), true), now), now());
        for usb in [false, true, false, true] {
            assert_eq!(m.look(&sound(yes(), usb), || panic!("known")), None);
        }
        let mut m = Moved::new(true);
        assert_eq!(m.look(&sound(yes(), true), || panic!("known")), None);
    }
}
