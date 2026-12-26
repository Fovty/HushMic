// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The sound process's log: lines on stderr, which the app reads. One
//! thread writes them. So nobody else waits for the app, least of all a
//! sound thread, for whom Windows' pipe would be a wall when it is full.

use std::fmt::Display;
use std::io::Write;
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::OnceLock;
use std::time::Duration;

enum Line {
    Text(String),
    /// Everything before it is out.
    Mark(SyncSender<()>),
}

static TO: OnceLock<SyncSender<Line>> = OnceLock::new();

/// From here on; the engine's lines go the same way. If there can be no
/// thread, each line is written by whoever has it.
pub fn begin() {
    let (to, lines) = sync_channel(256);
    let write = move || {
        for line in lines {
            match line {
                Line::Text(text) => {
                    let _ = std::io::stderr().write_all(text.as_bytes());
                }
                Line::Mark(done) => {
                    let _ = done.send(());
                }
            }
        }
    };
    let thread = std::thread::Builder::new().name("hushmic-log".into());
    if thread.spawn(write).is_ok() && TO.set(to).is_ok() {
        hushmic_engine::log::set_sink(put);
    }
}

pub fn say(text: impl Display) {
    put(&format!("hushmic: {text}"));
}

fn put(line: &str) {
    match TO.get() {
        // When there is no more room, nobody reads them.
        Some(to) => {
            let _ = to.try_send(Line::Text(format!("{line}\n")));
        }
        None => eprintln!("{line}"),
    }
}

/// Waits until everything said so far is out, at most so long.
pub fn flush(within: Duration) {
    let (done, wait) = sync_channel(1);
    if let Some(to) = TO.get() {
        if to.try_send(Line::Mark(done)).is_ok() {
            let _ = wait.recv_timeout(within);
        }
    }
}
