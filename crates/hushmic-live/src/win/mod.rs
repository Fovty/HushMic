// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What asks Windows.

pub mod cable;
pub mod com;
pub mod devices;
mod ears;
pub mod elevated;
mod log;
pub mod nodes;
mod notices;
pub mod play;
pub mod policy;
pub mod privacy;
pub mod process;
pub mod programs;
pub mod record;
pub mod services;
pub mod sessions;
mod streams;
pub mod trust;
pub mod wasapi;
pub mod worker;

use std::fmt;

/// A call Windows refused: which one, and its code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub call: &'static str,
    pub code: i32,
}

impl Error {
    pub fn new(call: &'static str, e: &windows::core::Error) -> Error {
        Error {
            call,
            code: e.code().0,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: 0x{:08x}", self.call, self.code as u32)
    }
}

impl std::error::Error for Error {}
