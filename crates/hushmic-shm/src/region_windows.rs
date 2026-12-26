// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The shared mapping on Windows: a named section backed by the page file,
//! so nothing of it is ever a file on a disk. Same rules as `region.rs`:
//! the bytes are only ever touched through atomics.
//!
//! The layouts name their regions by path. Here a path is only a name: it
//! stands for one section in this logon session's namespace, and no file or
//! folder of that path is made or needed. A section's name lives as long as
//! a handle to it is open anywhere, and the memory as long as anybody maps
//! it, so nothing is left behind by a process that dies.

use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, Ordering};

use windows_sys::Win32::Foundation::{
    CloseHandle, CompareObjectHandles, GetLastError, ERROR_ALREADY_EXISTS, HANDLE,
    INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, VirtualLock,
    VirtualQuery, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_BASIC_INFORMATION,
    MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};

/// Mapping granularity the layouts are built on (headers are one page).
pub const PAGE: usize = 4096;

pub struct Region {
    ptr: *mut u8,
    len: usize,
    writable: bool,
    /// Our handle to the section, null once [`Region::unlink_if_at`] let go
    /// of it. While any process has one, the name can be opened.
    handle: AtomicPtr<core::ffi::c_void>,
}

// SAFETY: the region is plain shared memory, accessed only through atomics
// (see the module docs); the pointer stays valid until Drop.
unsafe impl Send for Region {}
// SAFETY: as above: every access is an atomic operation.
unsafe impl Sync for Region {}

/// The section `path` stands for. `Local\` keeps it in this logon session;
/// the default security lets this user (and the system) open it, nobody else.
fn section_name(path: &Path) -> Vec<u16> {
    let whole = path.to_string_lossy().to_lowercase().replace('/', "\\");
    let hash = whole.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    let file = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    // An object's name must not hold a backslash and has 260 units at most;
    // the hash tells apart what the cut would make equal.
    let file: String = file.chars().filter(|c| *c != '\\').take(120).collect();
    format!("Local\\hushmic-{hash:016x}-{file}")
        .encode_utf16()
        .chain(Some(0))
        .collect()
}

impl Region {
    /// Map the section behind `handle` (owned from here on), as long as it
    /// is: that must be one of `lens`.
    fn map(handle: HANDLE, lens: &[usize], writable: bool) -> io::Result<Region> {
        let access = if writable {
            FILE_MAP_READ | FILE_MAP_WRITE
        } else {
            FILE_MAP_READ
        };
        // SAFETY: a valid section handle; the system picks the address and
        // maps the whole section.
        let view = unsafe { MapViewOfFile(handle, access, 0, 0, 0) };
        let close = |e: io::Error| {
            // SAFETY: the handle is ours and closed once.
            unsafe { CloseHandle(handle) };
            e
        };
        if view.Value.is_null() {
            return Err(close(io::Error::last_os_error()));
        }
        let mut region = Region {
            ptr: view.Value.cast(),
            len: 0,
            writable,
            handle: AtomicPtr::new(handle),
        };
        // SAFETY: a valid output structure of the size stated.
        let size = unsafe {
            let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
            VirtualQuery(
                view.Value,
                &mut info,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            );
            info.RegionSize
        };
        // Views come in whole pages, and every layout is made of them.
        let Some(&len) = lens
            .iter()
            .find(|&&l| l > 0 && l.next_multiple_of(PAGE) == size)
        else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{size} bytes, expected one of {lens:?}"),
            ));
        };
        region.len = len;
        Ok(region)
    }

    fn create(path: &Path, len: usize) -> io::Result<(HANDLE, bool)> {
        if len == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty mapping"));
        }
        let name = section_name(path);
        // SAFETY: a page-file section with a NUL-terminated name.
        let handle = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                (len as u64 >> 32) as u32,
                len as u32,
                name.as_ptr(),
            )
        };
        // SAFETY: reads this thread's error code.
        let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok((handle, existed))
    }

    /// Create the section `path` names at `len` bytes (zeroed) and map it
    /// read-write. Fails if there is one of that name.
    pub fn create_new(path: &Path, len: usize) -> io::Result<Region> {
        let (handle, existed) = Region::create(path, len)?;
        if existed {
            // SAFETY: the handle is ours and closed once.
            unsafe { CloseHandle(handle) };
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        Region::map(handle, &[len], true)
    }

    /// Open or create the section `path` names at exactly `len` bytes and
    /// map it read-write. (One of another size stays as it is: a section
    /// cannot be resized.)
    pub fn create_or_open(path: &Path, len: usize) -> io::Result<Region> {
        let (handle, _) = Region::create(path, len)?;
        Region::map(handle, &[len], true)
    }

    /// Map an existing section of exactly `len` bytes.
    pub fn open(path: &Path, len: usize, writable: bool) -> io::Result<Region> {
        Region::open_any(path, &[len], writable)
    }

    /// As [`Region::open`], for a section of any one of the sizes in `lens`
    /// (layouts of different versions); the mapping is the section's size.
    pub fn open_any(path: &Path, lens: &[usize], writable: bool) -> io::Result<Region> {
        let access = if writable {
            FILE_MAP_READ | FILE_MAP_WRITE
        } else {
            FILE_MAP_READ
        };
        // SAFETY: a NUL-terminated name.
        let handle = unsafe { OpenFileMappingW(access, 0, section_name(path).as_ptr()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Region::map(handle, lens, writable)
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn writable(&self) -> bool {
        self.writable
    }

    /// `path` still names the mapped section, and this side has not let go
    /// of its name.
    pub fn is_at(&self, path: &Path) -> bool {
        let mine = self.handle.load(Ordering::Acquire);
        if mine.is_null() {
            return false;
        }
        // SAFETY: a NUL-terminated name; the handle opened here is closed
        // here, and ours stays open while `self` is borrowed (only
        // `unlink_if_at` and Drop close it).
        unsafe {
            let other = OpenFileMappingW(FILE_MAP_READ, 0, section_name(path).as_ptr());
            if other.is_null() {
                return false;
            }
            let same = CompareObjectHandles(mine, other) != 0;
            CloseHandle(other);
            same
        }
    }

    /// Let go of the name if `path` still names the mapped section; the
    /// mapping itself stays valid. The name is gone once the other side has
    /// let go too (or ended).
    pub fn unlink_if_at(&self, path: &Path) -> bool {
        self.is_at(path) && self.close_handle()
    }

    fn close_handle(&self) -> bool {
        let h = self.handle.swap(std::ptr::null_mut(), Ordering::AcqRel);
        // SAFETY: the swap hands the handle to one caller.
        !h.is_null() && unsafe { CloseHandle(h) } != 0
    }

    pub(crate) fn u32(&self, off: usize) -> &AtomicU32 {
        assert!(off.is_multiple_of(4) && off + 4 <= self.len, "u32 at {off}");
        // SAFETY: in bounds and aligned (the mapping is page-aligned);
        // AtomicU32 has the layout of u32.
        unsafe { &*self.ptr.add(off).cast::<AtomicU32>() }
    }

    pub(crate) fn u64(&self, off: usize) -> &AtomicU64 {
        assert!(off.is_multiple_of(8) && off + 8 <= self.len, "u64 at {off}");
        // SAFETY: in bounds and aligned, as above.
        unsafe { &*self.ptr.add(off).cast::<AtomicU64>() }
    }

    pub(crate) fn u32s(&self, off: usize, n: usize) -> &[AtomicU32] {
        assert!(
            off.is_multiple_of(4) && off + 4 * n <= self.len,
            "{n} x u32 at {off}"
        );
        // SAFETY: in bounds and aligned, as above.
        unsafe { std::slice::from_raw_parts(self.ptr.add(off).cast::<AtomicU32>(), n) }
    }

    /// Fault every page in for writing without changing its contents, so
    /// the first real write never takes a page fault.
    pub fn prefault(&self) {
        assert!(self.writable, "prefault needs a writable mapping");
        for off in (0..self.len).step_by(PAGE) {
            self.u32(off).fetch_or(0, Ordering::Relaxed);
        }
    }

    /// Keep the pages in RAM where the process's working set allows it.
    /// Best effort: `false` when the system refused.
    pub fn lock(&self) -> bool {
        // SAFETY: the range is exactly this live mapping.
        unsafe { VirtualLock(self.ptr.cast(), self.len) != 0 }
    }
}

impl Drop for Region {
    fn drop(&mut self) {
        // SAFETY: unmapping exactly the view mapped in `map`; no reference
        // into it outlives `self` (all accessors borrow `self`).
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.ptr.cast(),
            });
        }
        self.close_handle();
    }
}

/// Milliseconds since the start of Windows without the time asleep: one
/// clock for every process on the machine, as CLOCK_MONOTONIC is on Linux.
pub fn monotonic_ms() -> u64 {
    let mut t = 0u64;
    // SAFETY: a valid output pointer.
    unsafe {
        windows_sys::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTimePrecise(&mut t)
    };
    t / 10_000
}

/// Where tests keep the files they name regions after.
#[doc(hidden)]
pub fn test_dir_base() -> std::path::PathBuf {
    std::env::temp_dir()
}

#[cfg(test)]
pub(crate) mod testdir {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A fresh directory per call, removed by the caller.
    pub fn new(tag: &str) -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let d = super::test_dir_base().join(format!(
            "hushmic-shm-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_taken_once_and_sizes_must_match() {
        let d = testdir::new("region");
        let p = d.join("real");
        let r = Region::create_new(&p, PAGE).unwrap();
        r.u32(0).store(7, Ordering::Relaxed);
        assert!(Region::create_new(&p, PAGE).is_err(), "exclusive");
        let ro = Region::open(&p, PAGE, false).unwrap();
        assert_eq!(ro.u32(0).load(Ordering::Relaxed), 7);
        assert!(!ro.writable());
        assert!(Region::open(&p, 2 * PAGE, false).is_err(), "wrong size");
        assert!(Region::create_or_open(&p, 2 * PAGE).is_err(), "wrong size");
        assert_eq!(
            Region::open_any(&p, &[3 * PAGE, PAGE], false)
                .unwrap()
                .len(),
            PAGE
        );
        assert!(!p.exists(), "a path is only a name");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_name_goes_with_the_last_handle_and_the_memory_with_the_last_view() {
        let d = testdir::new("names");
        let p = d.join("f");
        let a = Region::create_new(&p, PAGE).unwrap();
        let b = Region::open(&p, PAGE, true).unwrap();
        assert!(a.is_at(&p) && b.is_at(&p));
        assert!(!a.is_at(&d.join("other")));
        assert!(b.unlink_if_at(&p));
        assert!(!b.is_at(&p), "b let go of the name");
        assert!(a.is_at(&p), "a still has it");
        assert!(a.unlink_if_at(&p));
        assert!(Region::open(&p, PAGE, false).is_err(), "no name left");
        a.u32(8).store(5, Ordering::Relaxed);
        assert_eq!(b.u32(8).load(Ordering::Relaxed), 5, "still one memory");
        // The name is free for a new section, which is another memory.
        let c = Region::create_new(&p, PAGE).unwrap();
        assert_eq!(c.u32(8).load(Ordering::Relaxed), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_name_ends_with_its_owner() {
        let d = testdir::new("owner");
        let p = d.join("m");
        drop(Region::create_new(&p, PAGE).unwrap());
        assert!(Region::open(&p, PAGE, false).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn prefaults_and_locks() {
        let d = testdir::new("resize");
        let p = d.join("m");
        let r = Region::create_or_open(&p, 2 * PAGE).unwrap();
        r.prefault();
        assert!(r.lock());
        r.u64(PAGE).store(u64::MAX, Ordering::Relaxed);
        let again = Region::create_or_open(&p, 2 * PAGE).unwrap();
        assert_eq!(again.u64(PAGE).load(Ordering::Relaxed), u64::MAX);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn monotonic_clock_moves_forward() {
        let a = monotonic_ms();
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert!(monotonic_ms() >= a + 4);
    }
}
