// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Shared-memory layouts between the HushMic plugin and the app.
//!
//! - [`meter`]: the engine meter (per 10 ms hop, the level going into the
//!   engine and the level leaving it), a header page and a ring the
//!   plugin's DSP worker writes and the app maps read-only.
//! - [`tap`]: the Mic check tap (the raw and the clean audio of the same
//!   hops), a ring that exists only while the app listens.
//! - [`control`]: the mode, the strength and the noise gate the app wants,
//!   one page the app writes and the plugin reads every cycle, the first
//!   two in place of its ports.
//!
//! All are created only for HushMic's own chain (the app passes the paths
//! in `HUSHMIC_METER` and `HUSHMIC_CONTROL`); other hosts of the plugin
//! never get one. The writers never block, allocate or make a system call
//! per hop; readers never block the writer and detect torn reads instead.

pub mod control;
pub mod meter;
#[cfg_attr(windows, path = "region_windows.rs")]
mod region;
pub mod tap;

pub use region::{monotonic_ms, test_dir_base, Region, PAGE};

/// Environment variable naming the meter file of HushMic's own chain.
pub const METER_ENV: &str = "HUSHMIC_METER";

/// Environment variable naming the control file of HushMic's own chain.
pub const CONTROL_ENV: &str = "HUSHMIC_CONTROL";
