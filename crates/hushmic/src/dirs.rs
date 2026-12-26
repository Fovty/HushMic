// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Where HushMic keeps its files: the settings, what it generates itself,
//! and the scratch copies of the files it cleans.
//!
//! Linux: the XDG folders (`~/.config/hushmic`, `~/.local/state/hushmic`,
//! `~/.cache/hushmic`). Windows: `%APPDATA%\HushMic` for the settings, and
//! `%LOCALAPPDATA%\HushMic` for all that stays on this PC. `HUSHMIC_HOME`
//! there puts everything into one folder instead (`config`, `state`,
//! `cache`, `run` in it): a copy on a stick, and the tests.

use std::path::PathBuf;

/// The settings (`config.toml`).
#[cfg(unix)]
pub fn config() -> PathBuf {
    project().config_dir().to_path_buf()
}

/// What HushMic generates and nobody edits: the log, the window's size, and
/// on Linux the chain's configuration.
#[cfg(unix)]
pub fn state() -> PathBuf {
    let d = project();
    d.state_dir()
        .unwrap_or_else(|| d.data_local_dir())
        .to_path_buf()
}

/// Scratch copies, to be deleted at any time. None without a home folder.
#[cfg(unix)]
pub fn cache() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|d| d.cache_dir().join("hushmic"))
}

#[cfg(unix)]
fn project() -> directories::ProjectDirs {
    directories::ProjectDirs::from("io", "hushmic", "hushmic").expect("home dir")
}

#[cfg(windows)]
pub use windows::*;

#[cfg(windows)]
mod windows {
    use super::PathBuf;

    /// The settings (`config.toml`): they follow the user to other PCs of a
    /// domain, so nothing that belongs to this PC goes here.
    pub fn config() -> PathBuf {
        match home() {
            Some(h) => h.join("config"),
            None => base().config_dir().join("HushMic"),
        }
    }

    /// The log and the window's size.
    pub fn state() -> PathBuf {
        match home() {
            Some(h) => h.join("state"),
            None => local(),
        }
    }

    /// Scratch copies, to be deleted at any time.
    pub fn cache() -> Option<PathBuf> {
        Some(home().unwrap_or_else(local).join("cache"))
    }

    /// What `$XDG_RUNTIME_DIR` is on Linux: the lock, the sockets, Mic
    /// check's takes. Nothing empties it at logout.
    pub fn run() -> PathBuf {
        let d = home().unwrap_or_else(local).join("run");
        let _ = std::fs::create_dir_all(&d);
        d
    }

    fn local() -> PathBuf {
        base().data_local_dir().join("HushMic")
    }

    fn base() -> directories::BaseDirs {
        directories::BaseDirs::new().expect("the user's folders")
    }

    /// `HUSHMIC_HOME`, when it is a folder one can write down as such.
    pub fn home() -> Option<PathBuf> {
        let h = PathBuf::from(std::env::var_os("HUSHMIC_HOME")?);
        h.is_absolute().then_some(h)
    }
}
