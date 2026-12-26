// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What a sound thread asks of the operating system.
#[cfg(unix)]
pub mod linux;
#[cfg(windows)]
pub mod windows;
