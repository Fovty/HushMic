// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What Mic check, the level and the Files page stand on here instead of
//! PipeWire's tools: how sound gets to Windows' sound threads and back, and
//! what keeps the engine running while somebody looks. It only thinks, with
//! an output, a microphone and a daemon handed to it, so the tests run it on
//! every system. The modules beside it are the ones Windows swaps in; the
//! tests of other systems find those that only think here.

#[cfg(test)]
pub mod fake;
#[cfg(all(test, not(windows)))]
pub mod fallback;
pub mod feeder;
pub mod hear;
pub mod listen;
#[cfg(all(test, not(windows)))]
pub mod player;
pub mod queue;
#[cfg(windows)]
pub mod speakers;
pub mod takes;
