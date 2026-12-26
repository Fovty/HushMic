// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Opening a web address in the desktop's browser: the OpenURI portal (it
//! works in the Flatpak too), else `xdg-open`.

/// Open `url`. Never blocks the caller.
pub fn open(url: &str) {
    let url = url.to_owned();
    std::thread::spawn(move || {
        if portal_open(&url).is_err() {
            let _ = std::process::Command::new("xdg-open")
                .arg(&url)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        }
    });
}

fn portal_open(url: &str) -> Result<(), zbus::Error> {
    use std::collections::HashMap;
    use zbus::zvariant::Value;
    let conn = zbus::blocking::Connection::session()?;
    let proxy = zbus::blocking::Proxy::new(
        &conn,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.OpenURI",
    )?;
    let options: HashMap<&str, Value<'_>> = HashMap::new();
    let _: zbus::zvariant::OwnedObjectPath = proxy.call("OpenURI", &("", url, options))?;
    Ok(())
}
