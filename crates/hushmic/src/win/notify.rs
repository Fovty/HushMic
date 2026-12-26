// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The delivery half of `notify.rs` on Windows: toasts, the notifications
//! in the corner of the screen and in the notification centre. Windows
//! decides whether one is shown (the user's settings, "Do not disturb").
//! A click is heard as long as HushMic runs; what it said goes from the
//! notification centre when it quits.

use super::{identity, toast};
use crate::notify::{clicked, Slot, CLOSE_NOTICE_DELAY, SLOTS};
use hushmic_live::win::com::At;
use hushmic_live::win::Error;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::core::{IInspectable, Interface, HSTRING};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::{DateTime, IReference, PropertyValue, TypedEventHandler};
use windows::UI::Notifications::{
    ToastActivatedEventArgs, ToastDismissedEventArgs, ToastFailedEventArgs, ToastNotification,
    ToastNotificationManager, ToastNotifier,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETMESSAGEDURATION};

/// All of HushMic's are one group, and the slot is the tag in it.
const GROUP: &str = "hushmic";

/// Within this a bubble that is taken away has gone, also one that was just
/// coming up. Windows loses the bubble of one that is said sooner now and
/// then; after this pause it was 1 of 184.
const GOES: Duration = Duration::from_millis(400);
/// How much longer than the user's setting a bubble is there: it comes and
/// goes slowly.
const COMING_AND_GOING: Duration = Duration::from_secs(3);
/// How much longer than its bubble one that has only its moment stays in
/// the notification centre.
const AFTER_ITS_BUBBLE: Duration = Duration::from_secs(5);
/// How long the word said while HushMic quits stays there.
const FAREWELL: Duration = Duration::from_secs(60);
/// Quitting waits no longer than this for Windows to clear them away. It
/// takes some 30 ms, and [`GOES`] if the last word has to follow.
const LEAVE_WITHIN: Duration = Duration::from_secs(2);

/// There is no session to ask about: the user's end of it is told to every
/// program ([`crate::session_end`]).
pub fn display_session() -> Option<String> {
    None
}

pub fn session_stays(_session: Option<String>) -> bool {
    std::thread::sleep(CLOSE_NOTICE_DELAY);
    !crate::session_end::ending()
}

/// Show a notification, with `actions` as (key, label) pairs. Windows draws
/// HushMic's own icon on all of them. Returns its number.
pub fn send_blocking_with(
    slot: Slot,
    _icon: &str,
    summary: &str,
    body: &str,
    transient: bool,
    actions: &[(&str, &str)],
) -> Result<u32, String> {
    let r = with_center(|c| c.show(slot, summary, body, transient, actions));
    if let Err(e) = &r {
        complain(e);
    }
    r.map(|()| slot as u32 + 1)
}

/// Take `slot`'s notification away again, from the screen and from the
/// notification centre.
pub fn close_blocking(slot: Slot) -> Result<(), String> {
    with_center(|c| c.close(slot))
}

/// The daemon is there and hears clicks: what one before it left in the
/// notification centre (it crashed, or was ended from outside) goes, as
/// nobody would hear a click on that. Does not wait for Windows.
pub fn hear() {
    let clear = |c: &mut Center| {
        let mut left = SLOTS.to_vec();
        left.retain(|slot| c.last[*slot as usize].is_none());
        c.take_away(&left)
    };
    if let Err(e) = in_a_while(Duration::ZERO, clear) {
        complain(&format!("no thread: {e}"));
    }
}

/// HushMic quits. Windows would keep its notifications, with buttons that
/// do nothing any more. The one it says as it quits stays for a minute.
pub fn leave() {
    let (done, left) = channel();
    let clear = move || {
        let mut center = center();
        if let Some(c) = &mut *center {
            let _ = c.leave();
        }
        LEFT.store(true, Ordering::Relaxed);
        let _ = done.send(());
    };
    let thread = std::thread::Builder::new().name("hushmic-toasts".into());
    if thread.spawn(clear).is_ok() {
        let _ = left.recv_timeout(LEAVE_WITHIN);
    }
}

/// Whatever `app` has in the notification centre goes (it is uninstalled).
pub fn forget(app: &str) {
    let _ = ToastNotificationManager::History().and_then(|h| h.ClearWithId(&app.into()));
}

/// What a notification says.
struct Words {
    xml: String,
    stays: Stays,
}

/// How long one stays in the notification centre.
#[derive(Clone, Copy)]
enum Stays {
    WhileHushMicRuns,
    ForItsMoment,
    AfterQuitting,
}

/// The last one of a slot.
struct Said {
    toast: ToastNotification,
    words: Words,
    when: Instant,
    /// When its bubble went, or was clicked.
    over: Arc<OnceLock<Instant>>,
}

impl Said {
    /// When it was said, if its bubble is on the screen or waits for another
    /// one's to go: there is one at a time. (Windows tells nothing about one
    /// that it never showed.)
    fn up_since(&self) -> Option<Instant> {
        let is_up = self.over.get().is_none() && self.when.elapsed() < bubble() + AFTER_ITS_BUBBLE;
        is_up.then_some(self.when)
    }
}

/// Windows' notification centre, as HushMic uses it.
struct Center {
    app: HSTRING,
    notifier: ToastNotifier,
    /// A click is told only to one that is kept here.
    last: [Option<Said>; SLOTS.len()],
    /// The bubble that was taken away last has gone by then.
    gone_by: Instant,
    /// What is to be said then.
    next: Vec<(Slot, Words)>,
    /// The last one of [`Slot::Power`] was said while quitting.
    farewell: bool,
}

static CENTER: Mutex<Option<Center>> = Mutex::new(None);
/// HushMic has quit: whatever is still on its way is not shown any more.
static LEFT: AtomicBool = AtomicBool::new(false);

fn center() -> MutexGuard<'static, Option<Center>> {
    CENTER.lock().unwrap_or_else(PoisonError::into_inner)
}

fn with_center<T>(f: impl FnOnce(&mut Center) -> Result<T, Error>) -> Result<T, String> {
    let mut center = center();
    if LEFT.load(Ordering::Relaxed) {
        return Err("HushMic has quit".into());
    }
    let center = match &mut *center {
        Some(c) => c,
        none => none.insert(Center::open().map_err(|e| e.to_string())?),
    };
    f(center).map_err(|e| e.to_string())
}

/// Do something with the notification centre on a thread of its own, `after`
/// this.
fn in_a_while(
    after: Duration,
    f: impl FnOnce(&mut Center) -> Result<(), Error> + Send + 'static,
) -> std::io::Result<()> {
    let thread = std::thread::Builder::new().name("hushmic-toasts".into());
    let then = move || {
        std::thread::sleep(after);
        if let Err(e) = with_center(f) {
            complain(&e);
        }
    };
    thread.spawn(then).map(drop)
}

/// Say an error once: the next notification has the same one.
fn complain(e: &str) {
    if LEFT.load(Ordering::Relaxed) {
        return;
    }
    static LAST: Mutex<String> = Mutex::new(String::new());
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if *last != e {
        eprintln!("[hushmic] notifications: {e}");
        *last = e.into();
    }
}

impl Center {
    fn open() -> Result<Center, Error> {
        let app = HSTRING::from(&identity::names().app);
        if let Err(e) = identity::introduce_for_now() {
            complain(&e.to_string());
        }
        Ok(Center {
            notifier: ToastNotificationManager::CreateToastNotifierWithId(&app)
                .at("ToastNotificationManager::CreateToastNotifier")?,
            app,
            last: Default::default(),
            gone_by: Instant::now(),
            next: Vec::new(),
            farewell: false,
        })
    }

    fn show(
        &mut self,
        slot: Slot,
        summary: &str,
        body: &str,
        transient: bool,
        actions: &[(&str, &str)],
    ) -> Result<(), Error> {
        // "HushMic is off" has a button to turn it on; without one it is the
        // last word before the process ends.
        let farewell = slot == Slot::Power && actions.is_empty();
        let words = Words {
            xml: toast::xml(summary, body, actions),
            stays: match (farewell, transient) {
                (true, _) => Stays::AfterQuitting,
                (_, true) => Stays::ForItsMoment,
                _ => Stays::WhileHushMicRuns,
            },
        };
        if slot == Slot::Power {
            self.farewell = farewell;
        }
        self.change(slot, Some(words))
    }

    fn close(&mut self, slot: Slot) -> Result<(), Error> {
        self.change(slot, None)
    }

    /// Say `words` instead of what was said last in `slot`, or nothing.
    fn change(&mut self, slot: Slot, words: Option<Words>) -> Result<(), Error> {
        self.next.retain(|(s, _)| *s != slot);
        self.next.extend(words.map(|w| (slot, w)));
        let done = self.take_away(&[slot]);
        done.and(self.go_on())
    }

    /// Say what is next, or do so once the bubble before it has gone.
    fn go_on(&mut self) -> Result<(), Error> {
        let goes = self.gone_by.saturating_duration_since(Instant::now());
        if !goes.is_zero() && !self.next.is_empty() {
            let started = in_a_while(goes, Center::go_on);
            return started.map_err(|e| e.into()).at("CreateThread");
        }
        self.say_next()
    }

    fn say_next(&mut self) -> Result<(), Error> {
        let mut done = Ok(());
        for (slot, words) in std::mem::take(&mut self.next) {
            done = done.and(self.say(slot, words));
        }
        done
    }

    /// Close everything but the last word, which may still have to be said.
    fn leave(&mut self) -> Result<(), Error> {
        let farewell = self.farewell;
        let stays = |slot: Slot| farewell && slot == Slot::Power;
        self.next.retain(|(slot, _)| stays(*slot));
        let go: Vec<Slot> = SLOTS.into_iter().filter(|slot| !stays(*slot)).collect();
        let done = self.take_away(&go);
        // At the session's end nobody sees it, and there is no time.
        if !self.next.is_empty() && !crate::session_end::ending() {
            std::thread::sleep(self.gone_by.saturating_duration_since(Instant::now()));
        }
        done.and(self.say_next())
    }

    /// Take away what was said last in `slots`. With the bubble on the screen
    /// Windows forgets those that wait behind it, so they are said again.
    /// (It can put a toast in the place of the one with the same tag by
    /// itself, but then that has no bubble while the other's is there.)
    fn take_away(&mut self, slots: &[Slot]) -> Result<(), Error> {
        // What fails keeps none of the others back.
        let mut done = Ok(());
        let up = self.up();
        if up.first().is_some_and(|slot| slots.contains(slot)) {
            self.gone_by = Instant::now() + GOES;
            for slot in up.into_iter().filter(|slot| !slots.contains(slot)) {
                if let Some(said) = self.last[slot as usize].take() {
                    done = done.and(self.remove(slot));
                    self.next.push((slot, said.words));
                }
            }
        }
        for slot in slots {
            if let Some(said) = self.last[*slot as usize].take() {
                // Its bubble. It may be gone long since, which is an error.
                let _ = self.notifier.Hide(&said.toast);
            }
            done = done.and(self.remove(*slot));
        }
        done
    }

    /// The slots whose bubble is on the screen, which is the first, or waits
    /// for its turn.
    fn up(&self) -> Vec<Slot> {
        let since = |slot: Slot| Some((self.last[slot as usize].as_ref()?.up_since()?, slot));
        let mut up: Vec<_> = SLOTS.into_iter().filter_map(since).collect();
        up.sort_by_key(|(since, _)| *since);
        up.into_iter().map(|(_, slot)| slot).collect()
    }

    /// Out of the notification centre.
    fn remove(&self, slot: Slot) -> Result<(), Error> {
        ToastNotificationManager::History()
            .and_then(|h| h.RemoveGroupedTagWithId(&tag(slot), &GROUP.into(), &self.app))
            .at("ToastNotificationHistory::Remove")
    }

    fn say(&mut self, slot: Slot, words: Words) -> Result<(), Error> {
        let xml = XmlDocument::new().at("XmlDocument")?;
        xml.LoadXml(&HSTRING::from(&words.xml))
            .at("XmlDocument::LoadXml")?;
        let toast =
            ToastNotification::CreateToastNotification(&xml).at("CreateToastNotification")?;
        toast.SetTag(&tag(slot)).at("ToastNotification::SetTag")?;
        toast
            .SetGroup(&GROUP.into())
            .at("ToastNotification::SetGroup")?;
        toast
            .SetExpiresOnReboot(true)
            .at("ToastNotification::SetExpiresOnReboot")?;
        let stays = match words.stays {
            Stays::WhileHushMicRuns => None,
            Stays::AfterQuitting => Some(FAREWELL),
            // Its turn comes after those that are up.
            Stays::ForItsMoment => {
                let turns = 1 + self.up().len() as u32;
                Some((bubble() + COMING_AND_GOING) * turns + AFTER_ITS_BUBBLE)
            }
        };
        if let Some(stays) = stays {
            toast
                .SetExpirationTime(&in_time(stays)?)
                .at("ToastNotification::SetExpirationTime")?;
        }
        let over = Arc::new(OnceLock::new());
        // Also on one without a button: people click it to get to the
        // program, and Windows takes it away in any case.
        let gone = over.clone();
        toast
            .Activated(&TypedEventHandler::new(
                move |_, args: windows::core::Ref<IInspectable>| {
                    let _ = gone.set(Instant::now());
                    let args: ToastActivatedEventArgs = args.ok()?.cast()?;
                    clicked(slot, args.Arguments()?.to_string_lossy());
                    Ok(())
                },
            ))
            .at("ToastNotification::Activated")?;
        let gone = over.clone();
        toast
            .Dismissed(&TypedEventHandler::new(
                move |_, _: windows::core::Ref<ToastDismissedEventArgs>| {
                    let _ = gone.set(Instant::now());
                    Ok(())
                },
            ))
            .at("ToastNotification::Dismissed")?;
        toast
            .Failed(&TypedEventHandler::new(
                |_, args: windows::core::Ref<ToastFailedEventArgs>| {
                    let code = args.ok()?.ErrorCode()?;
                    complain(&format!("Windows did not show one: 0x{:08x}", code.0));
                    Ok(())
                },
            ))
            .at("ToastNotification::Failed")?;
        self.notifier.Show(&toast).at("ToastNotifier::Show")?;
        self.last[slot as usize] = Some(Said {
            toast,
            words,
            when: Instant::now(),
            over,
        });
        Ok(())
    }
}

fn tag(slot: Slot) -> HSTRING {
    (slot as u32).to_string().into()
}

/// How long a bubble stays on the screen (Settings › Accessibility › Visual
/// effects).
fn bubble() -> Duration {
    let mut seconds = 5u32;
    // SAFETY: this question writes one number.
    unsafe { SystemParametersInfoW(SPI_GETMESSAGEDURATION, 0, (&raw mut seconds).cast(), 0) };
    Duration::from_secs(seconds.into())
}

/// The time `after` from now, as Windows Runtime writes one: in 100 ns since
/// 1601.
fn in_time(after: Duration) -> Result<IReference<DateTime>, Error> {
    const TO_1970: Duration = Duration::from_secs(11_644_473_600);
    let since_1970 = SystemTime::now().duration_since(UNIX_EPOCH);
    let then = since_1970.unwrap_or_default() + TO_1970 + after;
    let time = DateTime {
        UniversalTime: (then.as_nanos() / 100) as i64,
    };
    PropertyValue::CreateDateTime(time)
        .and_then(|t| t.cast())
        .at("PropertyValue::CreateDateTime")
}
