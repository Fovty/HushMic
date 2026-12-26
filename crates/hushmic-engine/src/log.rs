// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Contract log lines: one `write(2)` per line.
//!
//! The host's stderr is a pipe shared with PipeWire's own log output from
//! other threads (xrun warnings above all, which cluster exactly under the
//! overload these lines report). `eprintln!` issues several writes per
//! formatted line, so two writers can interleave mid-line; a single
//! `write_all` of a prebuilt line keeps the head `[dpdfnet-ladspa] engine:`
//! intact for the parsers in the app and in CI.
//!
//! The prefix is the same for every host, also where there is no LADSPA: the
//! app has one parser.

use std::io::Write;
use std::sync::OnceLock;

type Sink = Box<dyn Fn(&str) + Send + Sync>;

static SINK: OnceLock<Sink> = OnceLock::new();

/// Give every line, without its line end, to `sink` instead of stderr, from
/// now on and in the whole process. For a host that runs the engine on a
/// sound thread: writing to a pipe that nobody empties would stop the sound.
/// The first sink stays; false for a later one.
pub fn set_sink(sink: impl Fn(&str) + Send + Sync + 'static) -> bool {
    SINK.set(Box::new(sink)).is_ok()
}

/// Write `[dpdfnet-ladspa] {body}\n` to stderr in one call.
pub fn contract_line(body: &str) {
    let line = format!("[dpdfnet-ladspa] {body}\n");
    match SINK.get() {
        Some(sink) => sink(line.trim_end_matches('\n')),
        None => {
            let _ = std::io::stderr().lock().write_all(line.as_bytes());
        }
    }
}

/// What `f` logs on this thread. One sink for all unit tests of this crate:
/// the first one stays.
#[cfg(test)]
pub(crate) fn lines_of(f: impl FnOnce()) -> Vec<String> {
    use std::cell::RefCell;
    thread_local! {
        static LINES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }
    set_sink(|line| LINES.with_borrow_mut(|l| l.push(line.to_owned())));
    LINES.take();
    f();
    LINES.take()
}
