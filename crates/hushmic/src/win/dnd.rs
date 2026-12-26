// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! `window/dnd.rs` on Windows: nothing to do. winit takes the drops, and
//! egui hands them to the pages as it does on X11.

use eframe::egui;

pub struct Drops;

impl Drops {
    pub fn start(_ctx: &egui::Context) -> Drops {
        Drops
    }

    pub fn feed(&self, _raw: &mut egui::RawInput) {}
}
