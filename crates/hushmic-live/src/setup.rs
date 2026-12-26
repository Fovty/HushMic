// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Setting VB-CABLE up and taking it away: the order of things. What each
//! step does on Windows is in `win::cable`.

use crate::proto::{Installed, Job, SetupFault};
use std::time::Duration;

/// What VB-Audio's setup is started with. `-h`: without a window.
pub fn switches(job: Job) -> &'static str {
    match job {
        Job::Install => "-i -h",
        Job::Remove => "-u -h",
    }
}

/// What the order below needs from the system.
pub trait Computer {
    /// How the cable stands, and whether something is still on its way
    /// ([`crate::ends::Facts::moving`]).
    fn cable(&mut self) -> (Installed, bool);
    /// Checks VB-Audio's setup and starts it with administrator rights. Ends
    /// when the user has answered Windows' question.
    fn start(&mut self, job: Job) -> Result<(), SetupFault>;
    /// It has not ended yet.
    fn runs(&mut self) -> bool;
    /// Chooses the default devices again that went over to the cable.
    fn give_back(&mut self);
    /// The cable that is there now is one HushMic installed.
    fn remember(&mut self);
    fn forget(&mut self);
    fn is_ours(&mut self) -> bool;
    fn wait(&mut self, time: Duration);
}

const STEP: Duration = Duration::from_millis(250);
/// The setup takes some 10 s. One that is not done by then never will be.
const LONGEST: Duration = Duration::from_secs(300);
/// After its end the cable is there, or gone, within a second; a busy
/// computer may take longer. How long to wait while something moves, and
/// while nothing at all has happened.
const SETTLE: Duration = Duration::from_secs(10);
const NOTHING: Duration = Duration::from_secs(5);
/// Windows may choose a new device as the default one a moment after it came.
const AFTERWARDS: Duration = Duration::from_secs(3);

/// Ok: the cable is there, or will be after a restart of Windows; how it
/// stands ([`Installed`]) tells which.
pub fn install(c: &mut impl Computer) -> Result<(), SetupFault> {
    let there = c.cable().0;
    // One the user had before stays theirs, in whatever version.
    let ours = there == Installed::No || c.is_ours();
    match there {
        Installed::No => {}
        // The setup does not install over another version.
        Installed::Old { .. } | Installed::Broken { .. } => {
            run(c, Job::Remove)?;
            match settled(c, Job::Remove) {
                Installed::No => {}
                // A program used it. A new one would not start now.
                Installed::Restart => return Ok(()),
                _ => return Err(SetupFault::Failed),
            }
        }
        Installed::Unknown => return Err(SetupFault::Failed),
        // It is there, or a restart comes first.
        _ => return Ok(()),
    }
    run(c, Job::Install)?;
    match settled(c, Job::Install) {
        Installed::No | Installed::Broken { .. } | Installed::Unknown => {
            return Err(SetupFault::Failed)
        }
        _ if ours => c.remember(),
        _ => {}
    }
    let mut left = AFTERWARDS;
    while !left.is_zero() {
        c.give_back();
        c.wait(STEP);
        left = left.saturating_sub(STEP);
    }
    Ok(())
}

/// Takes away the cable HushMic installed, and no other.
pub fn remove(c: &mut impl Computer) -> Result<(), SetupFault> {
    if !c.is_ours() {
        return match c.cable().0 {
            // The user was faster.
            Installed::No | Installed::Restart => {
                c.forget();
                Ok(())
            }
            _ => Err(SetupFault::Failed),
        };
    }
    run(c, Job::Remove)?;
    match settled(c, Job::Remove) {
        Installed::No | Installed::Restart => {
            c.forget();
            Ok(())
        }
        _ => Err(SetupFault::Failed),
    }
}

fn run(c: &mut impl Computer, job: Job) -> Result<(), SetupFault> {
    c.start(job)?;
    let mut time = Duration::ZERO;
    while c.runs() {
        if time >= LONGEST {
            return Err(SetupFault::Failed);
        }
        c.wait(STEP);
        time += STEP;
        // The cable is there long before the setup is done with it.
        c.give_back();
    }
    Ok(())
}

/// How the cable stands once nothing moves any more.
fn settled(c: &mut impl Computer, after: Job) -> Installed {
    let mut time = Duration::ZERO;
    loop {
        let (there, moves) = c.cable();
        let done = match after {
            Job::Install => there != Installed::No,
            Job::Remove => matches!(there, Installed::No | Installed::Restart),
        };
        let patience = match (moves, done) {
            (true, _) => SETTLE,
            (false, false) => NOTHING,
            (false, true) => Duration::ZERO,
        };
        if time >= patience {
            return there;
        }
        c.wait(STEP);
        time += STEP;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yes() -> Installed {
        Installed::Yes {
            version: "3.5.2.0".into(),
        }
    }

    fn old() -> Installed {
        Installed::Old {
            version: "3.3.1.7".into(),
        }
    }

    /// A computer on which things happen at their time, in seconds.
    #[derive(Default)]
    struct Fake {
        now: f32,
        there: Installed,
        moves: bool,
        ours: bool,
        /// How each start of the setup goes, in this order.
        starts: Vec<Start>,
        coming: Vec<(f32, What)>,
        ends: f32,
        /// The cable is a default device.
        moved: bool,
        log: Vec<String>,
    }

    struct Start {
        answer: Result<(), SetupFault>,
        runs: f32,
        /// What comes when after the start.
        coming: Vec<(f32, What)>,
    }

    #[derive(Clone)]
    enum What {
        Moving,
        Is(Installed),
        /// Windows takes the cable as a default device.
        Chosen,
    }

    impl Fake {
        fn with(there: Installed) -> Fake {
            Fake {
                there,
                ..Default::default()
            }
        }

        fn setup(mut self, runs: f32, coming: &[(f32, What)]) -> Fake {
            self.starts.push(Start {
                answer: Ok(()),
                runs,
                coming: coming.to_vec(),
            });
            self
        }

        fn declined(mut self) -> Fake {
            self.starts.push(Start {
                answer: Err(SetupFault::Declined),
                runs: 0.0,
                coming: vec![],
            });
            self
        }

        fn log(&self) -> Vec<&str> {
            self.log.iter().map(String::as_str).collect()
        }
    }

    impl Computer for Fake {
        fn cable(&mut self) -> (Installed, bool) {
            (self.there.clone(), self.moves)
        }
        fn start(&mut self, job: Job) -> Result<(), SetupFault> {
            self.log.push(format!("{job:?}"));
            assert!(!self.starts.is_empty(), "started once too often");
            let start = self.starts.remove(0);
            let at = self.now;
            self.ends = at + start.runs;
            self.coming = start.coming.into_iter().map(|(t, w)| (at + t, w)).collect();
            start.answer
        }
        fn runs(&mut self) -> bool {
            self.now < self.ends
        }
        fn give_back(&mut self) {
            if std::mem::take(&mut self.moved) {
                let early = if self.runs() { " at once" } else { "" };
                self.log.push(format!("give back{early}"));
            }
        }
        fn remember(&mut self) {
            self.ours = true;
        }
        fn forget(&mut self) {
            self.ours = false;
            self.log.push("forget".into());
        }
        fn is_ours(&mut self) -> bool {
            self.ours && self.there != Installed::No
        }
        fn wait(&mut self, time: Duration) {
            self.now += time.as_secs_f32();
            let now = self.now;
            let (due, later) = std::mem::take(&mut self.coming)
                .into_iter()
                .partition(|(t, _)| *t <= now);
            self.coming = later;
            let due: Vec<(f32, What)> = due;
            for (_, what) in due {
                match what {
                    What::Moving => self.moves = true,
                    What::Is(there) => {
                        self.ours &= there != Installed::No;
                        (self.there, self.moves) = (there, false);
                    }
                    What::Chosen => self.moved = true,
                }
            }
        }
    }

    use What::*;

    /// By VB-Audio's words for them.
    #[test]
    fn the_setup_is_told_what_to_do() {
        assert_eq!(switches(Job::Install), "-i -h");
        assert_eq!(switches(Job::Remove), "-u -h");
    }

    #[test]
    fn a_new_cable_is_remembered_and_the_defaults_go_back() {
        // As measured: the ends come after 2 s, the setup ends after 10.
        let steps = [
            (1.0, Moving),
            (2.0, Is(yes())),
            (3.0, Chosen),
            (11.0, Chosen),
        ];
        let mut c = Fake::with(Installed::No).setup(10.0, &steps);
        assert_eq!(install(&mut c), Ok(()));
        assert_eq!(c.log(), ["Install", "give back at once", "give back"]);
        assert!(c.ours && !c.moved);
        assert!(c.now < 14.0, "{}", c.now);
    }

    #[test]
    fn a_cable_that_is_there_is_left_alone() {
        let version = || "3.5.2.0".to_string();
        let off = Installed::Off { version: version() };
        for there in [yes(), off, Installed::Restart] {
            let mut c = Fake::with(there);
            assert_eq!(install(&mut c), Ok(()));
            assert!(c.log.is_empty() && !c.ours);
        }
        let mut c = Fake::with(Installed::Unknown);
        assert_eq!(install(&mut c), Err(SetupFault::Failed));
        assert!(c.log.is_empty());
    }

    #[test]
    fn a_no_is_a_no() {
        let mut c = Fake::with(Installed::No).declined();
        assert_eq!(install(&mut c), Err(SetupFault::Declined));
        assert!(!c.ours);
        let mut c = Fake::with(yes()).declined();
        c.ours = true;
        assert_eq!(remove(&mut c), Err(SetupFault::Declined));
        assert!(c.ours, "it can be removed another time");
    }

    #[test]
    fn an_old_cable_goes_first() {
        let broken = Installed::Broken {
            version: "3.5.2.0".into(),
            problem: 10,
        };
        for (there, ours) in [(old(), false), (broken.clone(), false), (broken, true)] {
            let mut c = Fake::with(there)
                .setup(1.0, &[(0.3, Moving), (0.6, Is(Installed::No))])
                .setup(10.0, &[(2.0, Is(yes()))]);
            c.ours = ours;
            assert_eq!(install(&mut c), Ok(()));
            assert_eq!(c.log(), ["Remove", "Install"]);
            assert_eq!(c.ours, ours, "whose it was before");
        }
    }

    #[test]
    fn nothing_is_installed_over_a_cable_that_waits_for_a_restart() {
        let steps = [(0.3, Is(Installed::Restart))];
        let mut c = Fake::with(old()).setup(1.0, &steps);
        assert_eq!(install(&mut c), Ok(()));
        assert_eq!(c.log(), ["Remove"]);
        // The setup ends and nothing happens.
        let mut c = Fake::with(old()).setup(1.0, &[]);
        assert_eq!(install(&mut c), Err(SetupFault::Failed));
        assert_eq!(c.log(), ["Remove"]);
    }

    #[test]
    fn a_setup_that_leads_nowhere_has_failed() {
        let mut c = Fake::with(Installed::No).setup(1.0, &[]);
        assert_eq!(install(&mut c), Err(SetupFault::Failed));
        assert!(!c.ours && c.now < 7.0, "{}", c.now);
        // Its window waits for somebody who never comes.
        let mut c = Fake::with(Installed::No).setup(f32::MAX, &[]);
        assert_eq!(install(&mut c), Err(SetupFault::Failed));
        assert!(c.now < 302.0, "{}", c.now);
        // The driver came, its ends did not.
        let mut c = Fake::with(Installed::No).setup(1.0, &[(0.5, Moving)]);
        assert_eq!(install(&mut c), Err(SetupFault::Failed));
        assert!(c.now > 10.0 && c.now < 12.0, "{}", c.now);
    }

    #[test]
    fn a_slow_computer_is_waited_for() {
        let steps = [(3.0, Moving), (9.0, Is(yes()))];
        let mut c = Fake::with(Installed::No).setup(1.0, &steps);
        assert_eq!(install(&mut c), Ok(()));
        assert!(c.ours);
        let steps = [(1.5, Moving), (4.0, Is(Installed::Restart))];
        let mut c = Fake::with(Installed::No).setup(2.0, &steps);
        assert_eq!(install(&mut c), Ok(()), "the restart is wanted");
        assert!(c.ours);
        // Nor any longer than it takes.
        assert!(c.now < 7.5, "{}", c.now);
    }

    #[test]
    fn only_hushmics_own_cable_is_removed() {
        let mut c = Fake::with(yes());
        assert_eq!(remove(&mut c), Err(SetupFault::Failed));
        assert!(c.log.is_empty());
        for after in [Installed::No, Installed::Restart] {
            let mut c = Fake::with(yes()).setup(0.5, &[(0.4, Is(after))]);
            c.ours = true;
            assert_eq!(remove(&mut c), Ok(()));
            assert_eq!(c.log(), ["Remove", "forget"]);
            assert!(c.now < 1.0, "{}", c.now);
        }
        // Still there after the setup's end.
        let mut c = Fake::with(yes()).setup(0.5, &[]);
        c.ours = true;
        assert_eq!(remove(&mut c), Err(SetupFault::Failed));
        assert!(c.ours);
        // The user did it.
        for there in [Installed::No, Installed::Restart] {
            let mut c = Fake::with(there);
            assert_eq!(remove(&mut c), Ok(()));
            assert_eq!(c.log(), ["forget"]);
        }
    }
}
