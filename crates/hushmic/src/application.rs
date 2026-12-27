// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What the desktop asks of HushMic as a Flatpak, by its app id on the
//! session bus (`org.freedesktop.Application`): what a click on one of its
//! notifications does (`notify/portal.rs`), and Quit in GNOME's list of
//! background apps, which would kill it otherwise.

use std::collections::HashMap;

use zbus::blocking::{connection::Builder, Connection};
use zbus::zvariant::OwnedValue;

use crate::notify::{self, portal};
use crate::tray::TrayCmd;

struct Application {
    ask: Box<dyn Fn(TrayCmd) + Send + Sync>,
}

#[zbus::interface(name = "org.freedesktop.Application")]
impl Application {
    fn activate(&self, _platform_data: HashMap<String, OwnedValue>) {
        (self.ask)(TrayCmd::Open);
    }

    fn activate_action(
        &self,
        name: &str,
        parameter: Vec<OwnedValue>,
        _platform_data: HashMap<String, OwnedValue>,
    ) -> zbus::fdo::Result<()> {
        match (name, portal::click_of(&parameter)) {
            ("quit", _) => (self.ask)(TrayCmd::AskQuit),
            (portal::ACTION, Some((slot, key))) => notify::clicked(slot, key),
            _ => {
                let e = format!("HushMic has no action {name:?} for {parameter:?}");
                return Err(zbus::fdo::Error::InvalidArgs(e));
            }
        }
        Ok(())
    }
}

/// Be `app_id` on the session bus while the connection is kept; `ask` hears
/// what is not a click on a notification.
pub fn serve(
    app_id: &str,
    ask: impl Fn(TrayCmd) + Send + Sync + 'static,
) -> zbus::Result<Connection> {
    let path = format!("/{}", app_id.replace('.', "/").replace('-', "_"));
    let application = Application { ask: Box::new(ask) };
    Builder::session()?
        .serve_at(path, application)?
        .name(app_id)?
        .build()
}
