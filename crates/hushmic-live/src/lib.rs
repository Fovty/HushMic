// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! HushMic's live sound on Windows. PipeWire has none of this: there the
//! plugin sits in a filter chain, and PipeWire opens the devices, moves the
//! sound and knows who listens.
//!
//! The app (the daemon) decides; the sound process does. The app starts
//! `hushmic live-engine`, tells it on its standard input what it wants, and
//! hears on its standard output how it goes ([`proto`]). A crash in a sound
//! driver or in the engine ends that process alone, and the app starts the
//! next one.
//!
//! What only thinks (when to run, how to match two clocks) is plain code
//! that is tested on every system; what asks Windows is under [`win`].

// `#[interface]` and `#[implement]` name what they need by the path
// `::windows_core`. This makes it `windows::core`, which is that crate.
#[cfg(all(windows, feature = "engine"))]
extern crate self as windows_core;
#[cfg(all(windows, feature = "engine"))]
pub(crate) use windows::core::*;

// First: the others print with it.
#[cfg(windows)]
#[macro_use]
pub mod print;

#[cfg(feature = "engine")]
pub mod defaults;
#[cfg(feature = "engine")]
pub mod drift;
#[cfg(feature = "engine")]
pub mod ends;
#[cfg(feature = "engine")]
pub mod flow;
#[cfg(feature = "engine")]
pub mod package;
#[cfg(feature = "engine")]
pub mod programs;
pub mod proto;
#[cfg(feature = "engine")]
pub mod setup;
#[cfg(feature = "engine")]
pub mod tape;
#[cfg(feature = "engine")]
pub mod users;
#[cfg(feature = "engine")]
pub mod voice;
#[cfg(feature = "engine")]
pub mod watch;
#[cfg(all(windows, feature = "engine"))]
pub mod win;
