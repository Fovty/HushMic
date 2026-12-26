// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The usbip-win2 driver on this computer.

use crate::layout;
use crate::win::host::{self, Host, Speaks};
use crate::win::setup::{self, Filter};
use crate::win::tree::Node;
use std::io;
use std::path::Path;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_PROB_DISABLED, CM_PROB_FAILED_INSTALL, CM_PROB_NOT_CONFIGURED,
};
use windows::Win32::Devices::Properties::{DEVPKEY_Device_DriverVersion, DEVPKEY_Device_Service};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    No,
    /// Another program's, too old for us. We never replace it.
    Old(String),
    /// Newer than the versions we know how to speak to.
    New(String),
    /// Windows wants a restart before it works.
    Restart,
    Yes(String),
}

/// The version to show of the controller at `path`: the release where it is
/// known, else the driver's.
fn version(path: &[u16]) -> String {
    let driver = host::node(path).and_then(|n| n.string(&DEVPKEY_Device_DriverVersion));
    match driver.as_deref() {
        Some("12.1.30.403") => layout::RELEASE.into(),
        Some("21.14.27.907") => "0.9.7.7".into(),
        Some("8.49.53.229") => "0.9.7.5".into(),
        Some(v) => v.into(),
        None => "?".into(),
    }
}

/// How it is with the driver, and the controller to speak to if there is one.
pub(crate) fn look() -> (State, Option<Host>) {
    let mut filter = None;
    let mut other = None;
    let mut silent = false;
    for path in host::controllers() {
        match Host::open(&path).and_then(|h| Ok((h.speaks()?, h))) {
            Ok((Speaks::Ours, host)) => match host::node(&path).map(setup::filter_of) {
                Some(Filter::Runs) => return (State::Yes(layout::RELEASE.into()), Some(host)),
                f => filter = filter.max(f),
            },
            Ok((Speaks::Older, _)) => other = Some(State::Old(version(&path))),
            Ok((Speaks::Newer, _)) => other = Some(State::New(version(&path))),
            Err(_) => silent = true,
        }
    }
    match (filter, other) {
        (Some(Filter::Listed), _) => return (State::Restart, None),
        // A setup that was cut short: the next one finishes it.
        (Some(_), _) => return (State::No, None),
        (None, Some(state)) => return (state, None),
        (None, None) => {}
    }
    // One without a driver is what a setup leaves that was cut short, too.
    // Windows sees nothing wrong with it before its next start.
    let installed = |n: &Node| {
        let not = [
            CM_PROB_NOT_CONFIGURED,
            CM_PROB_FAILED_INSTALL,
            CM_PROB_DISABLED,
        ];
        let has_driver = n.string(&DEVPKEY_Device_Service).is_some();
        has_driver && !n.runs().is_err_and(|p| not.contains(&p))
    };
    match silent || setup::controllers().iter().any(installed) {
        true => (State::Restart, None),
        false => (State::No, None),
    }
}

/// Is it there, and does it work? Takes a few milliseconds.
pub fn state() -> State {
    look().0
}

/// Installs it from the folder `files` (what we ship: the signed driver
/// files, checked here against what we know of them; `InvalidData` if they
/// are others). Needs administrator rights: run it in a process that has
/// them. Changes nothing where the driver is already.
pub fn install(files: &Path) -> io::Result<State> {
    let _alone = setup::Alone::new()?;
    let state = state();
    // What waits for a restart may be HushMic's own from a setup that was
    // cut short: going on finishes it, or says again that it waits.
    let ours = || setup::controllers().iter().any(setup::is_ours);
    if state != State::No && !(state == State::Restart && ours()) {
        return Ok(state);
    }
    let files = setup::Files::check(files)?;
    match setup::install(&files) {
        Ok(true) => Ok(State::Restart),
        Ok(false) => Ok(self::state()),
        Err(e) => {
            let _ = setup::remove();
            Err(e)
        }
    }
}

/// Something is there that [`install`] put there, so [`remove`] has something
/// to take away. It need not work any more: the uninstaller of usbip-win2's
/// own setup takes away every controller, HushMic's too, and leaves its
/// filter.
pub fn is_ours() -> bool {
    setup::controllers().iter().any(setup::is_ours) || setup::has_filter()
}

/// Takes away again what [`install`] installed, unless another program's
/// devices hang on it (`ResourceBusy`). Needs administrator rights.
/// [`State::Restart`]: gone after the next start of Windows.
pub fn remove() -> io::Result<State> {
    let _alone = setup::Alone::new()?;
    match setup::remove()? {
        true => Ok(State::Restart),
        false => Ok(state()),
    }
}
