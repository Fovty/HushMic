// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

// Its `eprintln!`, which nobody has to read.
#[cfg(windows)]
#[macro_use(eprintln)]
extern crate hushmic_live;

pub mod apps;
pub mod appstate;
pub mod autostart;
pub mod branding;
pub mod cli_help;
pub mod config;
pub mod config_cli;
pub mod control;
pub mod controller;
#[cfg_attr(windows, path = "win/desktop.rs")]
pub mod desktop;
pub mod diagnostics;
pub mod dirs;
pub mod files;
pub mod fsutil;
pub mod i18n;
pub mod link;
#[cfg_attr(windows, path = "win/links.rs")]
pub mod links;
pub mod lock;
pub mod meter;
pub mod miccheck;
pub mod mictest;
pub mod notify;
pub mod pages;
pub mod pipewire;
#[cfg_attr(windows, path = "win/portal.rs")]
pub mod portal;
pub mod portwriter;
pub mod sandbox;
pub mod selfexe;
pub mod service;
#[cfg_attr(windows, path = "win/session_end.rs")]
pub mod session_end;
pub mod shortcuts;
pub mod snapshot;
#[cfg(feature = "speakers")]
pub mod speakers;
pub mod sys;
pub mod takeover;
pub mod tray;
#[cfg_attr(windows, path = "win/traylink.rs")]
pub mod traylink;
pub mod ui;
pub mod usemark;
pub mod watch;
pub mod watchdog;
#[cfg(any(windows, test))]
pub mod win;
pub mod window;
pub mod windowstate;
