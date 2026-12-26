// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The sound process as the app holds it: one thread writes its orders, one
//! reads what it says, and its log goes the way the plugin's does on Linux
//! ([`diagnostics::spawn_stderr_tee`]). The main loop waits for none of it,
//! also not for a process that hangs.

use super::crash;
use crate::diagnostics::{self, Chain};
use hushmic_live::proto::{line, Event, Fault, Mode, Order, Output, Settings, Shared, Stats, User};
use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long it may take to end once it was told to. Then it is ended.
const GRACE: Duration = Duration::from_millis(700);
/// How long an ended process may take to be gone.
const GONE: Duration = Duration::from_secs(2);
/// The longest line taken from it.
const LINE_MAX: usize = 64 * 1024;
/// How many lines it may say in a second. One that says more waits at its
/// full pipe, and the app stays quick.
const LINES_A_SECOND: u32 = 200;
/// Its exit code after a panic, of which it left a note itself.
const PANICKED: i32 = 101;
/// How many lines of its log go into the note when it left none.
const LAST_WORDS: usize = 20;

/// What is started.
#[derive(Clone, Debug)]
pub struct Program {
    pub exe: PathBuf,
    pub args: Vec<String>,
}

impl Program {
    /// This program's own sound process.
    pub fn own() -> io::Result<Program> {
        #[cfg(any(debug_assertions, feature = "test-seams"))]
        if let Some(theirs) = Program::of_a_test() {
            return Ok(theirs);
        }
        Ok(Program {
            exe: std::env::current_exe()?,
            args: vec!["live-engine".into()],
        })
    }

    /// The tests of the whole app give it another one: `[program, words…]`
    /// as JSON. Never in a release build.
    #[cfg(any(debug_assertions, feature = "test-seams"))]
    fn of_a_test() -> Option<Program> {
        let line = std::env::var("HUSHMIC_TEST_LIVE_ENGINE").ok()?;
        let mut words: Vec<String> = serde_json::from_str(&line).ok()?;
        let args = words.split_off(1.min(words.len()));
        Some(Program {
            exe: words.pop()?.into(),
            args,
        })
    }
}

/// What the sound process said last.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heard {
    /// The name programs list HushMic's microphone by, once they can record
    /// it.
    pub microphone: Option<String>,
    pub using: Vec<User>,
    pub direct: Vec<User>,
    /// The microphone it has open.
    pub mic: Option<String>,
    /// Why it does not have VB-CABLE for itself.
    pub shared: Option<Shared>,
    pub fault: Option<Fault>,
    /// None while the microphone is closed.
    pub stats: Option<Stats>,
    /// It said anything at all.
    pub spoke: bool,
    /// The last question it answered ([`Order::Ping`]).
    pub answered: u64,
}

impl Heard {
    fn take(&mut self, e: Event) {
        self.spoke = true;
        match e {
            // What kept programs from recording HushMic is over with it.
            Event::Ready { microphone } => {
                self.microphone = Some(microphone);
                if self.fault.as_ref().is_some_and(Fault::is_of_the_way_out) {
                    self.fault = None;
                }
            }
            Event::Using { by } => self.using = by,
            Event::Direct { by } => self.direct = by,
            Event::Mic { open } => self.mic = open,
            Event::Shared { why } => self.shared = why,
            Event::Fault { fault } => self.fault = fault,
            Event::Stats(s) => self.stats = Some(s).filter(|s| !s.mic_format.is_empty()),
            Event::Pong { n } => self.answered = self.answered.max(n),
        }
    }
}

/// What the app hears of a sound process, on that process's own threads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// It said something: [`Child::heard`] has it.
    Said,
    /// It ended, by itself or not; how, in words for the log.
    Ended(String),
}

#[derive(Default)]
struct Mail {
    heard: Mutex<Heard>,
    /// The app was told of news it has not fetched yet.
    told: AtomicBool,
}

/// What the writer has to say next: the newest settings only, older ones
/// nobody needs any more. It goes out once the last order is answered, so
/// that a mute never stands in line behind the values of a dragged slider.
#[derive(Default)]
struct Outbox {
    set: Option<Box<Settings>>,
    retry: bool,
    ping: Option<u64>,
    quit: bool,
    /// The mode in `set` is another one: that waits for no answer. The sound
    /// process follows it on a thread of its own, also while its first one
    /// hangs.
    now: bool,
    /// The question that went out last, until it is answered.
    open: Option<u64>,
}

impl Outbox {
    fn next(&mut self) -> Option<Outbox> {
        let any = self.set.is_some() || self.retry || self.ping.is_some();
        let waits = self.open.is_some() && !self.now;
        if !self.quit && (waits || !any) {
            return None;
        }
        let next = std::mem::take(self);
        self.open = next.ping;
        Some(next)
    }
}

#[derive(Default)]
struct Orders {
    out: Mutex<Outbox>,
    more: Condvar,
}

impl Orders {
    fn answered(&self, n: u64) {
        let mut out = lock(&self.out);
        if out.open.is_some_and(|open| open <= n) {
            out.open = None;
            self.more.notify_one();
        }
    }
}

/// The questions asked ([`Order::Ping`]). An answer is one to all before it.
#[derive(Default)]
struct Asked {
    last: u64,
    /// The unanswered ones and when they were asked, the oldest first. No
    /// more than [`Asked::MAX`]: only the oldest counts.
    open: VecDeque<(u64, Instant)>,
}

impl Asked {
    const MAX: usize = 256;

    fn next(&mut self) -> u64 {
        self.last += 1;
        if self.open.len() < Self::MAX {
            self.open.push_back((self.last, Instant::now()));
        }
        self.last
    }

    fn answered(&mut self, n: u64) {
        while self.open.front().is_some_and(|(asked, _)| *asked <= n) {
            self.open.pop_front();
        }
    }
}

struct Process {
    child: Mutex<std::process::Child>,
    /// We ended it: its exit code says nothing then.
    killed: AtomicBool,
}

impl Process {
    fn kill(&self) {
        self.killed.store(true, Ordering::Release);
        let _ = lock(&self.child).kill();
    }

    /// Waits until it is gone; ends it after `grace`.
    fn gone(&self, grace: Duration) -> Gone {
        let asked = Instant::now();
        loop {
            // Never waited for with the lock held: the loop asks whether it
            // runs.
            match lock(&self.child).try_wait() {
                Ok(Some(status)) => return self.how(&status),
                Ok(None) => {}
                Err(e) => return Gone::well(format!("nobody knows how: {e}")),
            }
            let waited = asked.elapsed();
            if waited >= grace + GONE {
                return Gone::well("it does not go away".into());
            }
            if waited >= grace && !self.killed.load(Ordering::Acquire) {
                self.kill();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn how(&self, status: &std::process::ExitStatus) -> Gone {
        if self.killed.load(Ordering::Acquire) {
            return Gone::well("ended by HushMic".into());
        }
        let code = status.code();
        let how = match code {
            // Windows' own codes (0xc0000005) are only readable like this.
            Some(c) if !(0..=0xffff).contains(&c) => format!("exit code {:#x}", c as u32),
            Some(c) => format!("exit code {c}"),
            None => status.to_string(),
        };
        Gone {
            how,
            broke: broke(code, crate::session_end::ending()),
        }
    }
}

/// It broke, and left no note itself. At the session's end it did not:
/// Windows ends it before it tells the app.
fn broke(code: Option<i32>, session_ends: bool) -> bool {
    !session_ends && !matches!(code, Some(0 | PANICKED))
}

/// How a process ended.
struct Gone {
    how: String,
    /// It broke, and could not leave a note of it.
    broke: bool,
}

impl Gone {
    fn well(how: String) -> Gone {
        Gone { how, broke: false }
    }

    /// Leaves the note beside its log.
    fn note(&self, log: &Path) {
        let Some(logs) = log.parent().filter(|_| self.broke) else {
            return;
        };
        let said = std::fs::read(log).unwrap_or_default();
        let said = diagnostics::tail(&String::from_utf8_lossy(&said), LAST_WORDS);
        let text = format!("how: {}\nwhat it said last:\n{said}", self.how);
        if let Err(e) = crash::note(logs, "the sound process ended unexpectedly", &text) {
            eprintln!("[hushmic] no crash note: {e}");
        }
    }
}

/// A running sound process. Dropping it ends it, and waits until it is gone.
pub struct Child {
    process: Arc<Process>,
    pub generation: u64,
    started: Instant,
    /// The computer slept until then; its start, if it did not.
    woke: Instant,
    orders: Arc<Orders>,
    mail: Arc<Mail>,
    asked: Asked,
    /// The way out and the mode it was told last.
    output: Option<Output>,
    mode: Option<Mode>,
    ending: bool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Child {
    /// Starts it. What it writes to its log goes into the file `log`; `news`
    /// is called on its reader's thread.
    pub fn start(
        program: &Program,
        log: PathBuf,
        generation: u64,
        news: impl Fn(News) + Send + 'static,
    ) -> io::Result<Child> {
        let mut c = Command::new(&program.exe);
        c.args(&program.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        let process = crate::sys::spawn_bound_without_console(&mut c);
        #[cfg(unix)]
        let process = crate::sys::spawn_bound(&mut c, crate::sys::End::Asked);
        let mut process = process?;
        let missing = || io::Error::other("the sound process came without its pipes");
        let (stdin, stdout, stderr) = (
            process.stdin.take().ok_or_else(missing)?,
            process.stdout.take().ok_or_else(missing)?,
            process.stderr.take().ok_or_else(missing)?,
        );
        let words = log.clone();
        let log = diagnostics::spawn_stderr_tee(stderr, log, Chain::Mic, generation);
        let process = Arc::new(Process {
            child: Mutex::new(process),
            killed: AtomicBool::new(false),
        });
        let (orders, mail) = (Arc::new(Orders::default()), Arc::new(Mail::default()));
        let failed = |e: io::Error| {
            process.gone(Duration::ZERO);
            e
        };
        let theirs = orders.clone();
        std::thread::Builder::new()
            .name("hushmic-orders".into())
            .spawn(move || write_orders(stdin, &theirs))
            .map_err(failed)?;
        let (theirs, asked, ended) = (mail.clone(), orders.clone(), process.clone());
        std::thread::Builder::new()
            .name("hushmic-heard".into())
            .spawn(move || {
                read_events(BufReader::new(stdout), &theirs, &asked, &news);
                let gone = ended.gone(Duration::from_secs(1));
                // Its last words are in the log before anybody hears that it
                // ended. (Its pipe stays open where something else got hold
                // of it: not waited for.)
                let end = Instant::now() + GONE;
                while !log.is_finished() && Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(5));
                }
                gone.note(&words);
                news(News::Ended(gone.how));
            })
            .map_err(failed)?;
        let started = Instant::now();
        Ok(Child {
            process,
            generation,
            started,
            woke: started,
            orders,
            mail,
            asked: Asked::default(),
            output: None,
            mode: None,
            ending: false,
        })
    }

    pub fn is_running(&self) -> bool {
        matches!(lock(&self.process.child).try_wait(), Ok(None))
    }

    pub fn started(&self) -> Instant {
        self.started
    }

    /// The computer slept: it owes no answer from before now.
    pub fn woke(&mut self) {
        self.woke = Instant::now();
    }

    /// Be like this from now on.
    pub fn set(&mut self, s: Settings) {
        if self.output.replace(s.output).is_some_and(|o| o != s.output) {
            // The name programs knew was the other way's.
            lock(&self.mail.heard).microphone = None;
        }
        let other_mode = self.mode.replace(s.mode) != Some(s.mode);
        self.say(|o| {
            o.now |= other_mode;
            o.set = Some(Box::new(s));
        });
    }

    /// Does it still listen? To be asked now and then: while there is no
    /// order for it, nobody else would notice that it hangs.
    pub fn ask(&mut self) {
        if self.asked.open.is_empty() {
            self.say(|_| {});
        }
    }

    /// Try again now what waits for its next try.
    pub fn retry(&mut self) {
        self.say(|o| o.retry = true);
    }

    /// Every order comes with a question, so that a process that no longer
    /// listens is found out: it may be the one that should be silent now.
    fn say(&mut self, change: impl FnOnce(&mut Outbox)) {
        let n = self.asked.next();
        let mut out = lock(&self.orders.out);
        change(&mut out);
        out.ping = Some(n);
        drop(out);
        self.orders.more.notify_one();
    }

    /// What it said last. Fetching it makes room for the next news.
    pub fn heard(&mut self) -> Heard {
        self.mail.told.store(false, Ordering::Release);
        let heard = lock(&self.mail.heard).clone();
        self.asked.answered(heard.answered);
        heard
    }

    /// Since when it owes an answer: since the oldest order it has not
    /// answered, or since its start while it never spoke.
    pub fn owes_since(&self) -> Option<Instant> {
        let heard = lock(&self.mail.heard);
        let owed = |(n, _): &&(u64, Instant)| *n > heard.answered;
        let since = match heard.spoke {
            false => self.started,
            true => self.asked.open.iter().find(owed)?.1,
        };
        Some(since.max(self.woke))
    }

    /// Tells it to end. A thread of its own sees to it that it does; what it
    /// says from now on is nobody's.
    pub fn end(mut self) -> Ending {
        self.ending = true;
        lock(&self.orders.out).quit = true;
        self.orders.more.notify_one();
        let process = self.process.clone();
        let spawned = std::thread::Builder::new()
            .name("hushmic-ending".into())
            .spawn(move || {
                process.gone(GRACE);
            });
        match spawned {
            Ok(t) => Ending(Some(t)),
            Err(_) => {
                self.process.gone(GRACE);
                Ending(None)
            }
        }
    }

    /// Ends it at once: it hangs.
    pub fn kill(mut self) {
        self.ending = true;
        self.process.gone(Duration::ZERO);
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        // The writer ends, whatever else happens.
        lock(&self.orders.out).quit = true;
        self.orders.more.notify_one();
        if !self.ending {
            self.process.gone(GRACE);
        }
    }
}

/// A sound process that was told to end.
pub struct Ending(Option<std::thread::JoinHandle<()>>);

impl Ending {
    /// Until it is gone: a moment, however it behaves.
    pub fn wait(mut self) {
        self.join();
    }

    fn join(&mut self) {
        if let Some(t) = self.0.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Ending {
    fn drop(&mut self) {
        self.join();
    }
}

fn write_orders(mut to: impl Write, orders: &Orders) {
    loop {
        let next = {
            let mut out = lock(&orders.out);
            loop {
                if let Some(next) = out.next() {
                    break next;
                }
                out = orders.more.wait(out).unwrap_or_else(|e| e.into_inner());
            }
        };
        if next.quit {
            let _ = to.write_all(line(&Order::Quit).as_bytes());
            return;
        }
        let said = [
            next.set.map(|s| Order::Set(*s)),
            next.retry.then_some(Order::Retry),
            next.ping.map(|n| Order::Ping { n }),
        ];
        for o in said.iter().flatten() {
            // A pipe nobody reads any more: the reader says so.
            if to.write_all(line(o).as_bytes()).is_err() {
                return;
            }
        }
    }
}

fn read_events(mut from: impl BufRead, mail: &Mail, asked: &Orders, news: &impl Fn(News)) {
    let mut buf = Vec::new();
    let mut unread = 0u32;
    let (mut second, mut lines) = (Instant::now(), 0);
    while next_line(&mut from, &mut buf) {
        match serde_json::from_slice::<Event>(&buf) {
            Ok(e) => {
                if let Event::Pong { n } = e {
                    asked.answered(n);
                }
                lock(&mail.heard).take(e);
                if !mail.told.swap(true, Ordering::AcqRel) {
                    news(News::Said);
                }
            }
            Err(e) => {
                // Said a few times, then it is known.
                unread += 1;
                if unread <= 3 {
                    eprintln!(
                        "[hushmic] the sound process said something unreadable ({e}): {}",
                        String::from_utf8_lossy(&buf[..buf.len().min(200)])
                    );
                }
            }
        }
        lines += 1;
        if lines >= LINES_A_SECOND {
            std::thread::sleep(Duration::from_secs(1).saturating_sub(second.elapsed()));
        }
        if second.elapsed() >= Duration::from_secs(1) {
            (second, lines) = (Instant::now(), 0);
        }
    }
}

/// The next line that is not empty, without its end, into `buf`. One that is
/// too long comes cut (and is then unreadable). False at the end.
fn next_line(from: &mut impl BufRead, buf: &mut Vec<u8>) -> bool {
    loop {
        buf.clear();
        let room = LINE_MAX as u64;
        match from.by_ref().take(room).read_until(b'\n', buf) {
            Ok(0) | Err(_) => return false,
            Ok(_) => {}
        }
        if buf.last() != Some(&b'\n') && buf.len() == LINE_MAX {
            // The rest of it, unseen.
            loop {
                let (used, done) = match from.fill_buf() {
                    Ok([]) | Err(_) => return false,
                    Ok(b) => match b.iter().position(|c| *c == b'\n') {
                        Some(i) => (i + 1, true),
                        None => (b.len(), false),
                    },
                };
                from.consume(used);
                if done {
                    break;
                }
            }
        }
        while buf.last().is_some_and(|c| matches!(c, b'\n' | b'\r')) {
            buf.pop();
        }
        if !buf.is_empty() {
            return true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fake::{until, Fake};
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc::{channel, Receiver};

    fn program(fake: &Fake, how: &str) -> Program {
        Program {
            exe: std::env::current_exe().unwrap(),
            args: fake.args(how),
        }
    }

    fn start(fake: &Fake, how: &str) -> (Child, Receiver<News>) {
        let (tx, news) = channel();
        let log = fake.dir().join("log");
        let child = Child::start(&program(fake, how), log, 1, move |n| {
            let _ = tx.send(n);
        });
        (child.unwrap(), news)
    }

    fn strength(attn_db: f32) -> Settings {
        Settings {
            attn_db,
            output: Output::VbCable,
            ..Settings::default()
        }
    }

    /// Waits until it has said its name.
    fn ready(c: &mut Child) {
        until("it is ready", || c.heard().microphone.is_some());
    }

    fn ended(news: &Receiver<News>) -> String {
        loop {
            match news.recv_timeout(Duration::from_secs(20)).unwrap() {
                News::Said => {}
                News::Ended(how) => return how,
            }
        }
    }

    /// Ends it. Before that its files can't be deleted.
    fn gone(c: Child, news: Receiver<News>) {
        c.kill();
        ended(&news);
    }

    #[test]
    fn it_does_what_it_is_told_and_ends_when_it_is_told_to() {
        let fake = Fake::new("good");
        let (mut c, news) = start(&fake, "good");
        assert!(c.is_running());
        c.set(strength(12.0));
        ready(&mut c);
        assert_eq!(fake.last().attn_db, 12.0);
        until("it answers", || {
            c.heard();
            c.owes_since().is_none()
        });
        // Another way out has another name, and until it is said there is
        // none.
        c.set(Settings {
            output: Output::UsbMic,
            ..strength(12.0)
        });
        until("the other name", || {
            c.heard().microphone.as_deref() == Some("Microphone (HushMic)")
        });
        let begun = Instant::now();
        c.end().wait();
        assert!(begun.elapsed() < GRACE + GONE, "{:?}", begun.elapsed());
        assert_eq!(ended(&news), "exit code 0");
        let log = std::fs::read_to_string(fake.dir().join("log")).unwrap();
        assert!(log.contains("[fake] good"), "{log}");
    }

    /// What keeps programs from recording HushMic is over once they can;
    /// what is wrong with the microphone is not.
    #[test]
    fn a_fault_stays_until_it_is_taken_back_or_out_of_date() {
        let fake = Fake::new("fault");
        let (mut c, _news) = start(&fake, "good");
        c.set(strength(1.0));
        ready(&mut c);
        let mut says = |e: Event, fault: Option<&Fault>| {
            fake.say(&e);
            until(&format!("{e:?}"), || c.heard().fault.as_ref() == fault);
        };
        let fault = |f: &Fault| Event::Fault {
            fault: Some(f.clone()),
        };
        let ready = || Event::Ready {
            microphone: "CABLE Output".into(),
        };
        let cable = Fault::CableBusy { by: None };
        says(fault(&cable), Some(&cable));
        says(ready(), None);
        let mic = Fault::MicBusy { by: None };
        says(fault(&mic), Some(&mic));
        fake.say(&ready());
        says(Event::Stats(Stats::default()), Some(&mic));
        says(Event::Fault { fault: None }, None);
    }

    /// One that answers nothing any more is still told to be silent, and
    /// nothing else: the values of a dragged slider would pile up.
    #[test]
    fn a_change_of_mode_waits_for_no_answer() {
        let fake = Fake::new("mute");
        let (mut c, news) = start(&fake, "mum");
        let at = |mode, attn_db| Settings {
            mode,
            ..strength(attn_db)
        };
        c.set(at(Mode::Suppress, 1.0));
        ready(&mut c);
        c.set(at(Mode::Suppress, 2.0));
        c.set(at(Mode::Suppress, 3.0));
        c.set(at(Mode::Mute, 4.0));
        until("it is mute", || fake.last().mode == Mode::Mute);
        // From here on the mode is the same.
        c.set(at(Mode::Mute, 5.0));
        std::thread::sleep(Duration::from_millis(100));
        let told: Vec<f32> = fake.told().iter().map(|s| s.attn_db).collect();
        assert_eq!(told, [1.0, 4.0]);
        gone(c, news);
    }

    #[test]
    fn it_is_asked_again_only_once_it_has_answered() {
        let fake = Fake::new("asked");
        let (mut c, news) = start(&fake, "good");
        for n in 1..=3 {
            c.ask();
            assert_eq!(c.asked.last, n);
            until("it answers", || {
                c.heard();
                c.owes_since().is_none()
            });
        }
        gone(c, news);
        let (mut c, news) = start(&fake, "mum");
        for _ in 0..3 {
            c.ask();
            assert_eq!(c.asked.last, 1);
        }
        gone(c, news);
    }

    /// The name programs knew was the other way's, though nobody has said
    /// the new one yet.
    #[test]
    fn another_way_out_has_no_name_until_it_is_said() {
        let fake = Fake::new("name");
        // It says one name, and then nothing any more.
        let (mut c, news) = start(&fake, "deaf");
        c.set(strength(1.0));
        ready(&mut c);
        c.set(strength(2.0));
        assert!(c.heard().microphone.is_some());
        c.set(Settings {
            output: Output::UsbMic,
            ..strength(2.0)
        });
        assert_eq!(c.heard().microphone, None);
        gone(c, news);
    }

    /// A slider that is dragged: only the last word counts.
    #[test]
    fn the_newest_settings_win() {
        let fake = Fake::new("newest");
        let (mut c, _news) = start(&fake, "late");
        for i in 0..5000 {
            c.set(strength(i as f32 / 100.0));
        }
        until("the last one", || fake.last().attn_db == 49.99);
        assert!(fake.told().len() < 10, "{}", fake.told().len());
        until("the last answer", || {
            c.heard();
            c.owes_since().is_none()
        });
    }

    #[test]
    fn one_that_crashes_says_how_it_ended() {
        let fake = Fake::new("crash");
        let (mut c, news) = start(&fake, "crash");
        c.set(strength(1.0));
        ready(&mut c);
        c.retry();
        assert_eq!(ended(&news), "exit code 101");
        assert!(!c.is_running());
        // (The real one has written a note itself.)
        assert_eq!(crash::newest(fake.dir()), None);
        // What it wrote last is in the log by then.
        let log = std::fs::read_to_string(fake.dir().join("log")).unwrap();
        assert!(log.contains("as the test wanted"), "{log}");
        // Orders to nobody are lost and hurt nobody.
        c.set(strength(2.0));
        c.end().wait();
    }

    /// One that breaks without a word: a bug in a driver's part of it.
    #[test]
    fn one_that_just_ends_gets_a_note_from_the_app() {
        let fake = Fake::new("dead");
        let (_c, news) = start(&fake, "dead");
        assert_eq!(ended(&news), "exit code 3");
        let note = crash::newest(fake.dir()).expect("no note");
        let note = std::fs::read_to_string(note).unwrap();
        assert!(note.contains(": the sound process ended"), "{note}");
        assert!(note.contains("\nhow: exit code 3\n"), "{note}");
        assert!(note.contains("[fake] dead"), "{note}");
    }

    #[test]
    fn one_that_windows_ends_with_the_session_did_not_break() {
        // What a restart of Windows leaves as its exit code.
        let ended = Some(0x4001_0004);
        assert!(!broke(ended, true));
        assert!(broke(ended, false));
        assert!(broke(None, false));
        assert!(!broke(Some(0), false));
        assert!(!broke(Some(PANICKED), false));
    }

    #[test]
    fn one_that_hangs_is_found_out_and_ended() {
        let fake = Fake::new("deaf");
        let (mut c, news) = start(&fake, "deaf");
        let asked = Instant::now();
        c.set(strength(1.0));
        ready(&mut c);
        let owes = c.owes_since().expect("no answer");
        assert!(owes >= asked);
        // Since the first one it did not answer, whatever comes after.
        c.set(strength(2.0));
        assert_eq!(c.owes_since(), Some(owes));
        // It slept with the computer, and still owes them.
        let slept = Instant::now();
        c.woke();
        assert!(c.owes_since().is_some_and(|t| t >= slept));
        let begun = Instant::now();
        c.kill();
        assert!(begun.elapsed() < GONE, "{:?}", begun.elapsed());
        assert_eq!(ended(&news), "ended by HushMic");
        assert_eq!(crash::newest(fake.dir()), None);
    }

    #[test]
    fn one_that_never_speaks_owes_its_first_word() {
        let fake = Fake::new("silent");
        let (mut c, news) = start(&fake, "silent");
        c.set(strength(1.0));
        until("it was told", || !fake.told().is_empty());
        assert_eq!(c.owes_since(), Some(c.started()));
        assert!(!c.heard().spoke);
        drop(c);
        assert_eq!(ended(&news), "exit code 0");
    }

    #[test]
    fn one_that_does_not_end_is_ended() {
        let fake = Fake::new("stubborn");
        let (mut c, news) = start(&fake, "stubborn");
        c.set(strength(1.0));
        ready(&mut c);
        let begun = Instant::now();
        let ending = c.end();
        assert!(begun.elapsed() < GRACE / 2, "nobody waits for it");
        ending.wait();
        assert!(begun.elapsed() < GRACE + GONE, "{:?}", begun.elapsed());
        assert_eq!(ended(&news), "ended by HushMic");
    }

    #[test]
    fn what_nobody_understands_is_read_over() {
        let fake = Fake::new("garbage");
        let (mut c, news) = start(&fake, "garbage");
        c.set(strength(1.0));
        ready(&mut c);
        c.end().wait();
        assert_eq!(ended(&news), "exit code 0");
    }

    /// The app hears of news once until it fetches them, and stays able to
    /// give orders and to end it.
    #[test]
    fn one_that_never_stops_talking_does_not_drown_the_app() {
        let fake = Fake::new("flood");
        let said = Arc::new(AtomicUsize::new(0));
        let count = said.clone();
        let log = fake.dir().join("log");
        let mut c = Child::start(&program(&fake, "flood"), log, 1, move |n| {
            if n == News::Said {
                count.fetch_add(1, Ordering::Relaxed);
            }
        })
        .unwrap();
        until("the first word", || said.load(Ordering::Relaxed) > 0);
        c.set(strength(3.0));
        until("the order arrives", || fake.last().attn_db == 3.0);
        assert_eq!(said.load(Ordering::Relaxed), 1);
        assert!(c.heard().spoke);
        let begun = Instant::now();
        c.end().wait();
        assert!(begun.elapsed() < GRACE + GONE, "{:?}", begun.elapsed());
    }

    #[test]
    fn lines_end_and_are_cut() {
        let long = "y".repeat(LINE_MAX + 10);
        let text = format!("one\r\n\n{long}\ntwo\nlast");
        let mut from = BufReader::with_capacity(7, text.as_bytes());
        let mut buf = Vec::new();
        let mut lines = Vec::new();
        while next_line(&mut from, &mut buf) {
            lines.push(String::from_utf8(buf.clone()).unwrap());
        }
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert_eq!((&*lines[0], &*lines[2], &*lines[3]), ("one", "two", "last"));
        assert_eq!(lines[1].len(), LINE_MAX);
    }
}
