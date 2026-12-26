// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! `eprintln!` for a program without a console. Rust's own ends the thread
//! when its line can't be written, and that happens: whoever started HushMic
//! and read its output through a pipe (a script, a terminal window of Git)
//! ends one day, and HushMic goes on. This one lets the line go.

use std::fmt::Arguments;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

static LOST: AtomicBool = AtomicBool::new(false);

/// In the place of Rust's own. A crate takes it with
/// `#[macro_use(eprintln)] extern crate hushmic_live;`.
#[macro_export]
macro_rules! eprintln {
    ($($line:tt)*) => {
        $crate::print::line(::std::format_args!($($line)*))
    };
}

pub fn line(text: Arguments) {
    if writeln!(std::io::stderr(), "{text}").is_err() {
        LOST.store(true, Ordering::Relaxed);
    }
}

/// A line was lost since this was asked last: nobody reads them any more.
pub fn lost() -> bool {
    LOST.swap(false, Ordering::Relaxed)
}
