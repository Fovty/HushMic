// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Where the engine's shared memory is on Windows: nowhere on the disk.
//! Windows shares memory by name (`hushmic_shm::Region`), and it is gone
//! with the last process that uses it.

use std::path::PathBuf;

/// The folder the names of the meter's memory and its siblings are made
/// from. No file of theirs is ever in it.
pub fn dir() -> Option<PathBuf> {
    Some(crate::dirs::run())
}

/// Nothing stays behind.
pub fn leave() {}
