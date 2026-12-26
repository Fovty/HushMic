// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! `portal.rs` on Windows: there is no desktop portal. Only a sandbox asks
//! it, and Windows has none for HushMic.

pub fn request_background_blocking(_autostart: bool) -> Result<bool, String> {
    Err("no desktop portal on Windows".into())
}
