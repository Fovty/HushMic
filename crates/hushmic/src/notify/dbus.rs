// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Notifications on Linux: `org.freedesktop.Notifications` on the session
//! bus, or the portal ([`super::portal`]) from a Flatpak. The call goes
//! through zbus directly — no dependency on a `notify-send` binary being
//! installed. The connection carries a method timeout, so the queue that
//! sends cannot wedge forever.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use super::{clicked, portal, Slot, CLOSE_NOTICE_DELAY, CLOSE_NOTICE_WATCH, ON_ACTION, SLOTS};

/// A hung notification server (on GNOME it is the shell itself) must not
/// stall the queue worker indefinitely; real servers reply in milliseconds.
const METHOD_TIMEOUT: Duration = Duration::from_secs(5);

static LAST_ID: [AtomicU32; SLOTS.len()] = [const { AtomicU32::new(0) }; SLOTS.len()];

static USE_PORTAL: AtomicBool = AtomicBool::new(false);

/// How long a transient notification stays with the portal. Plasma shows
/// one for five seconds, and what is in its list then, nobody can take back.
static TRANSIENT_MS: AtomicU64 = AtomicU64::new(4_500);

/// Tests: through the portal, as from a Flatpak, and how long a transient
/// notification stays there.
#[doc(hidden)]
pub fn use_portal(transient_stays: Duration) {
    USE_PORTAL.store(true, Ordering::SeqCst);
    TRANSIENT_MS.store(transient_stays.as_millis() as u64, Ordering::SeqCst);
}

fn by_portal() -> bool {
    crate::sandbox::is_flatpak() || USE_PORTAL.load(Ordering::SeqCst)
}

fn system_bus() -> zbus::Result<zbus::blocking::Connection> {
    zbus::blocking::connection::Builder::system()?
        .method_timeout(METHOD_TIMEOUT)
        .build()
}

/// The logind session the window opens in: this process's, else (a daemon
/// outside any session: an app scope under the user manager, XDG
/// autostart, the systemd user unit) the user's display session. None
/// without logind or such a session.
pub fn display_session() -> Option<String> {
    fn ask() -> zbus::Result<Option<String>> {
        use zbus::zvariant::OwnedObjectPath;
        let conn = system_bus()?;
        let manager = zbus::blocking::Proxy::new(
            &conn,
            "org.freedesktop.login1",
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
        )?;
        let own: zbus::Result<OwnedObjectPath> =
            manager.call("GetSessionByPID", &(std::process::id()));
        if let Ok(path) = own {
            return Ok(Some(path.to_string()));
        }
        let uid = unsafe { libc::getuid() };
        let user: OwnedObjectPath = manager.call("GetUser", &(uid))?;
        let user = zbus::blocking::Proxy::new(
            &conn,
            "org.freedesktop.login1",
            user,
            "org.freedesktop.login1.User",
        )?;
        let (_, display): (String, OwnedObjectPath) = user.get_property("Display")?;
        Ok((display.as_str() != "/").then(|| display.to_string()))
    }
    ask().ok().flatten()
}

const WATCH_STEP: Duration = Duration::from_millis(500);

/// One look at a session: its State and whether it is Active; None once
/// logind no longer has it, or the desktop says it is ending.
type SessionLook = Option<(String, bool)>;

/// KDE's session manager, on the host's session bus (a sandbox cannot see
/// it): it says when it is logging out, which is when KWin closes the
/// windows, before logind hears of it.
pub struct Ksm {
    conn: zbus::blocking::Connection,
    bus: zbus::blocking::fdo::DBusProxy<'static>,
    /// It answered once: going quiet after that is part of a logout.
    answered: bool,
}

impl Ksm {
    pub fn connect() -> Option<Ksm> {
        let conn = zbus::blocking::connection::Builder::session()
            .ok()?
            .method_timeout(Duration::from_secs(2))
            .build()
            .ok()?;
        let bus = zbus::blocking::fdo::DBusProxy::new(&conn).ok()?;
        Some(Ksm {
            conn,
            bus,
            answered: false,
        })
    }

    /// It is logging out, or went quiet after it had answered. Asked only
    /// while it is there: a call must never start a session manager.
    pub fn ending(&mut self) -> bool {
        let there = zbus::names::BusName::try_from("org.kde.ksmserver")
            .ok()
            .and_then(|name| self.bus.name_has_owner(name).ok())
            .unwrap_or(false);
        if !there {
            return self.answered;
        }
        let reply = self
            .conn
            .call_method(
                Some("org.kde.ksmserver"),
                "/KSMServer",
                Some("org.kde.KSMServerInterface"),
                "isShuttingDown",
                &(),
            )
            .and_then(|m| m.body().deserialize::<bool>());
        match reply {
            Ok(shutting_down) => {
                self.answered = true;
                shutting_down
            }
            Err(_) => self.answered,
        }
    }
}

/// After the window's close, watch the session it was in for
/// [`CLOSE_NOTICE_WATCH`], and the desktop's own word: KDE's session
/// manager ([`Ksm`]) and the Inhibit portal's monitor
/// ([`crate::session_end`], which a Flatpak can reach). False as soon as
/// one says the session is closing, gone or ending (a logout), else whether
/// it is still active at the end. With none to watch, the portal's word
/// after [`CLOSE_NOTICE_DELAY`]. Blocks: run it off the loop.
pub fn session_stays(session: Option<String>) -> bool {
    let logind = session.and_then(|path| {
        let conn = system_bus().ok()?;
        let proxy = zbus::blocking::proxy::Builder::<zbus::blocking::Proxy>::new(&conn)
            .destination("org.freedesktop.login1")
            .ok()?
            .path(path)
            .ok()?
            .interface("org.freedesktop.login1.Session")
            .ok()?
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .ok()?;
        Some((conn, proxy))
    });
    let mut ksm = Ksm::connect();
    if ksm.as_mut().is_some_and(Ksm::ending) {
        return false;
    }
    let ksm_there = ksm.as_ref().is_some_and(|k| k.answered);
    if logind.is_none() && !crate::session_end::watching() && !ksm_there {
        std::thread::sleep(CLOSE_NOTICE_DELAY);
        return !crate::session_end::ending();
    }
    watch_session(
        || {
            if crate::session_end::ending() || ksm.as_mut().is_some_and(Ksm::ending) {
                return None;
            }
            let Some((_conn, proxy)) = &logind else {
                return Some(("active".to_string(), true));
            };
            let state: String = proxy.get_property("State").ok()?;
            let active: bool = proxy.get_property("Active").ok()?;
            Some((state, active))
        },
        std::thread::sleep,
    )
}

fn watch_session(mut look: impl FnMut() -> SessionLook, mut wait: impl FnMut(Duration)) -> bool {
    let mut waited = Duration::ZERO;
    loop {
        match look() {
            None => return false,
            Some((state, _)) if state == "closing" => return false,
            Some((_, active)) if waited >= CLOSE_NOTICE_WATCH => return active,
            Some(_) => {}
        }
        wait(WATCH_STEP);
        waited += WATCH_STEP;
    }
}

/// `CloseNotification` for the slot's last id; the next send starts a new
/// bubble.
pub(super) fn close_blocking(slot: Slot) -> zbus::Result<()> {
    let id = LAST_ID[slot as usize].swap(0, Ordering::Relaxed);
    if id == 0 {
        return Ok(());
    }
    if by_portal() {
        return portal::remove(&connection()?, slot).inspect_err(|_| forget_connection());
    }
    connection()?
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "CloseNotification",
            &(id,),
        )
        .inspect_err(|_| forget_connection())?;
    Ok(())
}

/// Synchronous `Notify` call; returns the server-assigned notification id
/// (the portal gives none: a number of ours).
/// Only the queue worker calls this in the app (which is what makes the
/// LAST_ID replace-chains race-free). Pub for the DBus round-trip
/// integration test.
pub fn send_blocking(
    slot: Slot,
    icon: &str,
    summary: &str,
    body: &str,
    transient: bool,
) -> zbus::Result<u32> {
    send_blocking_with(slot, icon, summary, body, transient, &[])
}

/// The one connection the notifications go out on: a server sends an
/// action's `ActionInvoked` to the connection that sent the notification
/// (GNOME does), so its one listener shares it. A failed call closes it
/// (which ends its listener); the next send connects again.
static CONN: Mutex<Option<Link>> = Mutex::new(None);

/// Which connection is the current one: a listener whose connection was
/// replaced hands nothing on (a server that broadcasts `ActionInvoked`
/// would reach it too).
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Listener threads alive.
static LISTENERS: AtomicUsize = AtomicUsize::new(0);

/// Listeners whose match rule is in place: a click sent from now on is
/// heard.
static SUBSCRIBED: AtomicUsize = AtomicUsize::new(0);

struct Link {
    conn: zbus::blocking::Connection,
    generation: u64,
    listening: bool,
    /// The server parses bodies as markup (asked once per connection).
    markup: Option<bool>,
}

/// There is a handler now ([`super::on_action`]): a connection made before
/// (a notification sent earlier) is heard too.
pub(super) fn hear() {
    if let Some(link) = CONN.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        link.hear();
    }
}

impl Link {
    /// Start its listener, once, when there is a handler. (With the portal
    /// clicks come another way: [`portal::ACTION`].)
    fn hear(&mut self) {
        if !self.listening && !by_portal() && ON_ACTION.get().is_some() {
            self.listening = listen(self.conn.clone(), self.generation);
        }
    }
}

/// Tests: the action listeners running.
#[doc(hidden)]
pub fn action_listeners() -> usize {
    LISTENERS.load(Ordering::SeqCst)
}

/// The id of `slot`'s last notification, once this side has it (a click on
/// it is heard from then on); 0 before, and once it is closed.
#[doc(hidden)]
pub fn last_id(slot: Slot) -> u32 {
    LAST_ID[slot as usize].load(Ordering::Relaxed)
}

/// Tests: the action listeners that hear clicks now (their match rule is
/// on the bus); a click sent before that is lost, as on a real desktop.
#[doc(hidden)]
pub fn action_listeners_subscribed() -> usize {
    SUBSCRIBED.load(Ordering::SeqCst)
}

fn connection() -> zbus::Result<zbus::blocking::Connection> {
    let mut c = CONN.lock().unwrap_or_else(|e| e.into_inner());
    if c.is_none() {
        let conn = zbus::blocking::connection::Builder::session()?
            .method_timeout(METHOD_TIMEOUT)
            .build()?;
        let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        *c = Some(Link {
            conn,
            generation,
            listening: false,
            markup: None,
        });
    }
    let link = c.as_mut().expect("just made");
    link.hear();
    Ok(link.conn.clone())
}

/// Drop the connection after a failed call, and close it: its listener
/// holds a clone and would otherwise wait on it for good.
fn forget_connection() {
    let link = CONN.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(link) = link {
        GENERATION.fetch_add(1, Ordering::SeqCst);
        let _ = link.conn.close();
    }
}

/// Hear `ActionInvoked` on `conn` (until it closes) and hand the clicks on
/// our own notifications to the handler, while `conn` is the current one.
/// False when its thread could not start (the next send tries again).
fn listen(conn: zbus::blocking::Connection, generation: u64) -> bool {
    let run = move || {
        LISTENERS.fetch_add(1, Ordering::SeqCst);
        hear_clicks(&conn, generation);
        LISTENERS.fetch_sub(1, Ordering::SeqCst);
    };
    std::thread::Builder::new()
        .name("hushmic-notify-actions".into())
        .spawn(run)
        .is_ok()
}

fn hear_clicks(conn: &zbus::blocking::Connection, generation: u64) {
    let Ok(proxy) = zbus::blocking::Proxy::new(
        conn,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    ) else {
        return;
    };
    let Ok(clicks) = proxy.receive_signal("ActionInvoked") else {
        return;
    };
    // Replaced while subscribing: the connection may be closed already,
    // and a stream zbus adds after its reader has stopped (the bus's
    // AddMatch answered, then the end of the socket) never ends. A close
    // comes after the replacement, so this sees it.
    if GENERATION.load(Ordering::SeqCst) != generation {
        return;
    }
    SUBSCRIBED.fetch_add(1, Ordering::SeqCst);
    hand_on(clicks, generation);
    SUBSCRIBED.fetch_sub(1, Ordering::SeqCst);
}

fn hand_on(clicks: zbus::blocking::proxy::SignalIterator<'_>, generation: u64) {
    for msg in clicks {
        let Ok((id, key)) = msg.body().deserialize::<(u32, String)>() else {
            continue;
        };
        if GENERATION.load(Ordering::SeqCst) != generation {
            return; // replaced: the current connection's listener hears it
        }
        let slot = SLOTS
            .iter()
            .find(|s| id != 0 && LAST_ID[**s as usize].load(Ordering::Relaxed) == id);
        if let Some(slot) = slot {
            clicked(*slot, key);
        }
    }
}

/// [`send_blocking`] with actions, (key, label) pairs.
pub fn send_blocking_with(
    slot: Slot,
    icon: &str,
    summary: &str,
    body: &str,
    transient: bool,
    actions: &[(&str, &str)],
) -> zbus::Result<u32> {
    let idx = slot as usize;
    let replaces = LAST_ID[idx].load(Ordering::Relaxed);
    if by_portal() {
        portal::send(
            &connection()?,
            slot,
            icon,
            summary,
            body,
            replaces != 0,
            actions,
        )
        .inspect_err(|_| forget_connection())?;
        // the portal gives none
        static NEXT_ID: AtomicU32 = AtomicU32::new(1);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        LAST_ID[idx].store(id, Ordering::Relaxed);
        if transient {
            let after = Duration::from_millis(TRANSIENT_MS.load(Ordering::SeqCst));
            super::withdraw_later(slot, id, after);
        }
        return Ok(id);
    }
    let mut hints: HashMap<&str, zbus::zvariant::Value> = HashMap::new();
    // Lets the desktop associate the bubble with the app's .desktop file
    // (app name + icon in notification centers). In a Flatpak the exported
    // entry is named after the app ID, not "hushmic".
    hints.insert(
        "desktop-entry",
        crate::sandbox::flatpak_app_id().unwrap_or("hushmic").into(),
    );
    if transient {
        hints.insert("transient", true.into());
    }
    // The spec's flat list: key, label, key, label…
    let flat: Vec<&str> = actions.iter().flat_map(|(k, l)| [*k, *l]).collect();
    let conn = connection()?;
    // a body can carry a name (a folder, a microphone) with & or < in it
    let body = plain_body(body, body_markup(&conn));
    let reply = conn
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &(
                "HushMic", replaces, icon, summary, &*body, flat, hints,
                -1i32, // expire: server default
            ),
        )
        .inspect_err(|_| forget_connection())?;
    let id: u32 = reply.body().deserialize()?;
    LAST_ID[idx].store(id, Ordering::Relaxed);
    Ok(id)
}

/// Whether the server parses bodies as markup ("body-markup" in its
/// capabilities): asked once per connection, without holding it locked.
fn body_markup(conn: &zbus::blocking::Connection) -> bool {
    let known = CONN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|l| l.markup);
    if let Some(m) = known {
        return m;
    }
    let caps: Vec<String> = conn
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "GetCapabilities",
            &(),
        )
        .ok()
        .and_then(|r| r.body().deserialize().ok())
        .unwrap_or_default();
    let m = caps.iter().any(|c| c == "body-markup");
    if let Some(l) = CONN.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        l.markup = Some(m);
    }
    m
}

/// `body` as plain text to a server that reads markup (& < > escaped);
/// as it is to one that does not (it would show "&amp;").
fn plain_body(body: &str, markup: bool) -> std::borrow::Cow<'_, str> {
    if !markup || !body.contains(['&', '<', '>']) {
        return body.into();
    }
    body.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_that_closes_or_goes_within_the_watch_is_a_logout() {
        let run = |looks: &[SessionLook]| -> (bool, usize) {
            let mut seen = 0;
            let mut waits = 0;
            let stays = watch_session(
                || {
                    seen += 1;
                    looks
                        .get(seen - 1)
                        .cloned()
                        .unwrap_or_else(|| looks.last().cloned().flatten())
                },
                |_| waits += 1,
            );
            (stays, waits)
        };
        let active = Some(("active".to_string(), true));
        let full = (CLOSE_NOTICE_WATCH.as_millis() / WATCH_STEP.as_millis()) as usize;
        // active throughout: stays, after the whole watch
        assert_eq!(run(std::slice::from_ref(&active)), (true, full));
        // closing after a second: a logout, told at once
        let closing = Some(("closing".to_string(), true));
        assert_eq!(run(&[active.clone(), active.clone(), closing]), (false, 2));
        // gone
        assert_eq!(run(&[active.clone(), None]), (false, 1));
        // still there but no longer active at the end (another user's
        // session in front): not now
        let inactive = Some(("online".to_string(), false));
        assert_eq!(run(&[inactive]), (false, full));
    }

    #[test]
    fn a_body_is_plain_text_whether_or_not_the_server_reads_markup() {
        let b = "Saved in you/A & <B>.";
        assert_eq!(plain_body(b, true), "Saved in you/A &amp; &lt;B&gt;.");
        assert_eq!(plain_body(b, false), b);
        assert_eq!(
            plain_body("Saved in Recordings/Cleaned.", true),
            "Saved in Recordings/Cleaned."
        );
    }
}
