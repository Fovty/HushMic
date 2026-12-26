// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What a sound thread needs from Windows: to run before everything that is
//! not sound. On Windows the thread asks for it itself and has the answer at
//! once, so none of the machinery of linux.rs has a counterpart here.

use std::marker::PhantomData;
use windows_sys::Win32::Foundation::{GetLastError, HANDLE};
use windows_sys::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, AvSetMmThreadPriority,
    AVRT_PRIORITY_HIGH,
};

/// The calling thread is under Windows' multimedia scheduler (MMCSS), task
/// "Pro Audio", at high priority, for as long as this lives. A thread can be
/// in one such task at a time.
pub struct ProAudio {
    task: HANDLE,
    /// The task belongs to the thread that asked: no `Send`.
    _thread: PhantomData<*const ()>,
}

impl ProAudio {
    /// The error names the call and Windows' code; the thread then runs as
    /// before.
    pub fn enter() -> Result<ProAudio, String> {
        let mut index = 0;
        // SAFETY: a NUL-terminated name and a place for the task's index.
        let task =
            unsafe { AvSetMmThreadCharacteristicsW(windows_sys::w!("Pro Audio"), &mut index) };
        if task.is_null() {
            return Err(failed("AvSetMmThreadCharacteristicsW"));
        }
        let entered = ProAudio {
            task,
            _thread: PhantomData,
        };
        // SAFETY: the task this thread has just entered.
        if unsafe { AvSetMmThreadPriority(task, AVRT_PRIORITY_HIGH) } == 0 {
            return Err(failed("AvSetMmThreadPriority"));
        }
        Ok(entered)
    }
}

impl Drop for ProAudio {
    fn drop(&mut self) {
        // SAFETY: this thread's own task, left once. Nothing to do if
        // Windows refuses: the task ends with the thread.
        unsafe { AvRevertMmThreadCharacteristics(self.task) };
    }
}

fn failed(call: &str) -> String {
    // SAFETY: no preconditions.
    format!("{call}: error {}", unsafe { GetLastError() })
}

/// The log contract line for an outcome, as linux.rs words its own.
pub fn contract(outcome: &Result<ProAudio, String>) -> String {
    match outcome {
        Ok(_) => "worker: realtime priority high (Pro Audio)".into(),
        Err(why) => format!("worker: realtime priority not available ({why})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority};

    #[test]
    fn a_thread_enters_once_and_leaves_with_the_guard() {
        std::thread::spawn(|| {
            // SAFETY: the pseudo handle of this thread.
            let priority = || unsafe { GetThreadPriority(GetCurrentThread()) };
            let before = priority();
            for _ in 0..3 {
                let first = ProAudio::enter();
                assert_eq!(
                    contract(&first),
                    "worker: realtime priority high (Pro Audio)"
                );
                assert!(priority() > before, "{before} -> {}", priority());
                let second = contract(&ProAudio::enter());
                assert!(
                    second.starts_with("worker: realtime priority not available (AvSet"),
                    "one task at a time: {second}"
                );
                drop(first);
                assert_eq!(priority(), before);
            }
        })
        .join()
        .unwrap();
    }
}
