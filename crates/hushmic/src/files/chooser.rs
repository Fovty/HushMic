// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The file chooser of the Files page: recordings to clean (one or several)
//! and a folder (where cleaned files go). Each system has its own dialog:
//! the FileChooser portal (`chooser/portal.rs`) and Windows' common one
//! (`win/dialogs.rs`), behind the same [`choose`]. Blocking: call it off
//! the window's frame.

use std::time::Duration;

#[cfg(unix)]
mod portal;
#[cfg(windows)]
pub use crate::win::dialogs::choose;
#[cfg(unix)]
pub use portal::{choose, uri_path};

/// What to pick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Recordings: audio and video files, several at once.
    Recordings,
    /// One recording ("Choose it again…").
    Recording,
    /// One folder.
    Folder,
}

/// A dialog the user leaves open is waited for this long, then given up.
pub const WAIT: Duration = Duration::from_secs(3600);
