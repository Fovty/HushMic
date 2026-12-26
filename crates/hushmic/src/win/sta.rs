// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! COM as the desktop's own objects want it (file dialogs, folders,
//! programs' entries): each thread with an apartment of its own.
//! `hushmic_live::win::com::Com` is the other kind, the one sound uses.

use hushmic_live::win::com::At;
use hushmic_live::win::Error;
use std::marker::PhantomData;
use windows::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};

/// COM on this thread while the value lives. Make it before the thread's
/// first COM object, let it go after the last.
pub struct Sta(PhantomData<*const ()>);

impl Sta {
    /// Fails on a thread that shares its objects already.
    pub fn enter() -> Result<Sta, Error> {
        // SAFETY: `drop` takes it back, on the same thread.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
            .at("CoInitializeEx")?;
        Ok(Sta(PhantomData))
    }
}

impl Drop for Sta {
    fn drop(&mut self) {
        // SAFETY: balances the successful call in `enter`.
        unsafe { CoUninitialize() };
    }
}

/// Run `f` on a thread of its own that has COM, and wait for it. The
/// caller's own thread may have the wrong kind or none, and what `f` starts
/// may need messages the caller does not read.
pub fn on_a_thread<T: Send + 'static>(
    name: &str,
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let _com = Sta::enter().map_err(|e| e.to_string())?;
            f()
        })
        .map_err(|e| format!("no thread: {e}"))?
        .join()
        .unwrap_or_else(|_| Err("its thread ended early".into()))
}
