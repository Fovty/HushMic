// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Notifications from a Flatpak: through the desktop's notification
//! portal, which a sandbox may always talk to. A slot is one notification
//! there, known by its name.

use std::collections::HashMap;

use zbus::blocking::Connection;
use zbus::zvariant::{OwnedValue, Value};

use super::{Slot, SLOTS};

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.portal.Notification";

/// What the portal knows `slot`'s notification by.
fn id_of(slot: Slot) -> String {
    format!("{slot:?}").to_lowercase()
}

/// The action of every click; its parameter says which one ([`click_of`]):
/// GTK's backend crashes over a microphone's name in an action.
/// For an action that starts with `app.` the desktop asks HushMic itself
/// ([`crate::application`]). Of others the portal tells, and newer ones
/// (1.21) forget whom to tell once any connection of the app ends.
pub(crate) const ACTION: &str = "clicked";

fn click(slot: Slot, key: &str) -> (Value<'static>, Value<'static>) {
    let which = format!("{} {key}", id_of(slot));
    (format!("app.{ACTION}").into(), which.into())
}

/// The slot and the action's key, from the parameter of [`ACTION`].
pub(crate) fn click_of(parameter: &[OwnedValue]) -> Option<(Slot, String)> {
    let mut which: &Value = parameter.first()?;
    while let Value::Value(inner) = which {
        which = inner;
    }
    let Value::Str(which) = which else {
        return None;
    };
    let (id, key) = which.split_once(' ')?;
    let slot = SLOTS.iter().find(|s| id_of(**s) == id)?;
    Some((*slot, key.to_string()))
}

/// `slot`'s notification, in place of the one it had (`replaces`). It stays
/// in the desktop's list until it is removed: the portal's hint for a
/// transient one gets lost on the way to many desktops, and the portal's
/// first version refuses it.
pub(super) fn send(
    conn: &Connection,
    slot: Slot,
    icon: &str,
    summary: &str,
    body: &str,
    replaces: bool,
    actions: &[(&str, &str)],
) -> zbus::Result<()> {
    if replaces {
        // KDE puts the new one beside the old one of the same id
        remove(conn, slot)?;
    }
    let note = notification(slot, icon, summary, body, actions);
    call(conn, "AddNotification", &(id_of(slot), note))
}

pub(super) fn remove(conn: &Connection, slot: Slot) -> zbus::Result<()> {
    call(conn, "RemoveNotification", &(id_of(slot),))
}

fn call<B>(conn: &Connection, method: &str, body: &B) -> zbus::Result<()>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    conn.call_method(Some(SERVICE), PATH, Some(INTERFACE), method, body)?;
    Ok(())
}

fn notification<'a>(
    slot: Slot,
    icon: &'a str,
    summary: &'a str,
    body: &'a str,
    actions: &[(&'a str, &'a str)],
) -> HashMap<&'static str, Value<'a>> {
    let mut note = HashMap::from([
        ("title", Value::from(summary)),
        ("body", Value::from(body)),
        // a serialized GIcon
        ("icon", Value::from(("themed", Value::from(vec![icon])))),
    ]);
    let mut buttons = Vec::new();
    for (key, label) in actions {
        let (action, target) = click(slot, key);
        if *key == "default" {
            note.insert("default-action", action);
            note.insert("default-action-target", target);
        } else {
            buttons.push(HashMap::from([
                ("label", Value::from(*label)),
                ("action", action),
                ("target", target),
            ]));
        }
    }
    if !buttons.is_empty() {
        note.insert("buttons", buttons.into());
    }
    note
}
