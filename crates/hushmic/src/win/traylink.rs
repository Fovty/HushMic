// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! `traylink.rs` on Windows: the icon next to the clock
//! ([`crate::win::taskbar`]).

use crate::tray::HushMicTray;
use crate::win::taskbar::Icon;

pub enum TrayLink {
    Icon(Icon),
    /// Wanted, and it could not even be started. Retried.
    Pending,
    /// Not wanted this run.
    Disabled,
}

impl TrayLink {
    pub fn update<R, F: FnOnce(&mut HushMicTray) -> R>(&self, f: F) -> Option<R> {
        match self {
            TrayLink::Icon(i) => Some(i.update(f)),
            TrayLink::Pending | TrayLink::Disabled => None,
        }
    }
    /// The taskbar has it.
    pub fn is_sni(&self) -> bool {
        matches!(self, TrayLink::Icon(i) if i.is_there())
    }
    /// Not for an icon no taskbar takes yet: that one tries again by itself.
    pub fn wants_retry(&self) -> bool {
        matches!(self, TrayLink::Pending)
    }
    /// An icon is wanted this run, whether it is there or not.
    pub fn is_wanted(&self) -> bool {
        !matches!(self, TrayLink::Disabled)
    }
}

pub fn try_spawn(tray: HushMicTray) -> Result<TrayLink, String> {
    Icon::show(tray).map(TrayLink::Icon)
}
