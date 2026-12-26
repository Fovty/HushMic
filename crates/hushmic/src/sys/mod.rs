// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What the program asks of the operating system: child processes that end
//! with it, locks, files, the user's own folders, local sockets. The same
//! names on every system; what a call means exactly is said at the Linux
//! one, and at the other where it differs.

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

/// How a child ends when this process is gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// It is asked to (SIGTERM).
    Asked,
    /// At once (SIGKILL), also one that is stopped.
    Killed,
}

/// The ways to lock a file ([`lock`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lock {
    /// Alone, waiting for it.
    Wait,
    /// Alone, or not at all.
    Try,
    /// With others, or not at all.
    Shared,
}
