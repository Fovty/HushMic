// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What everything here shares that asks Windows: COM on the thread that
//! uses it, strings, property values, owners for what the system hands out,
//! and errors that name the call.

use super::Error;
use std::ffi::OsStr;
use std::marker::PhantomData;
use std::ops::Deref;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::NonNull;
use std::time::Duration;
use windows::core::{HRESULT, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HANDLE, PROPERTYKEY, RPC_E_CHANGED_MODE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CoCreateInstance, CoIncrementMTAUsage, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::System::Threading::{
    CreateEventW, SetEvent, WaitForMultipleObjects, WaitForSingleObject, INFINITE,
};
use windows::Win32::System::Variant::{VT_BLOB, VT_BOOL, VT_LPWSTR, VT_UI4};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;

// --- errors ---------------------------------------------------------------------

/// Names the call a result came from: `unsafe { c.Start() }.at("IAudioClient::Start")?`
pub trait At<T> {
    fn at(self, call: &'static str) -> Result<T, Error>;
}

impl<T> At<T> for windows::core::Result<T> {
    fn at(self, call: &'static str) -> Result<T, Error> {
        self.map_err(|e| Error::new(call, &e))
    }
}

/// Every success counts, `S_FALSE` too.
impl At<()> for HRESULT {
    fn at(self, call: &'static str) -> Result<(), Error> {
        self.ok().at(call)
    }
}

// --- COM ------------------------------------------------------------------------

/// COM on this thread while the value lives, in the apartment that all
/// threads of a process share: what is made on one of them may be used on
/// every other, nobody needs a message loop, and Windows' notifications
/// about sound come at all.
///
/// Make it before the thread's first COM object and let it go after the
/// last one. Locals are dropped in the reverse order, but what the last
/// expression of a function made and gave no name goes after all of them.
/// With the last guard of the process COM itself goes, and with it what its
/// objects stand on.
pub struct Com {
    ours: bool,
    /// Bound to the thread it was made on.
    here: PhantomData<*const ()>,
}

impl Com {
    pub fn enter() -> Result<Com, Error> {
        // SAFETY: `drop` takes it back, on the same thread.
        let r = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        // A window's thread has an apartment of its own. The sound
        // interfaces work there too; it is not ours to end.
        if r == RPC_E_CHANGED_MODE {
            return Ok(Com {
                ours: false,
                here: PhantomData,
            });
        }
        r.at("CoInitializeEx")?;
        Ok(Com {
            ours: true,
            here: PhantomData,
        })
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.ours {
            // SAFETY: balances the successful call in `enter`.
            unsafe { CoUninitialize() };
        }
    }
}

/// COM stays until the process ends, also without a guard: for objects that
/// are never let go of.
pub fn stay() -> Result<(), Error> {
    // SAFETY: a plain call. What it returns could take it back.
    unsafe { CoIncrementMTAUsage() }
        .map(drop)
        .at("CoIncrementMTAUsage")
}

/// Windows' list of sound devices. One made before the sound service went
/// away stays useless after it came back: make a new one then.
pub fn enumerator() -> Result<IMMDeviceEnumerator, Error> {
    // SAFETY: a plain call; without COM on this thread it fails.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .at("CoCreateInstance(MMDeviceEnumerator)")
}

// --- strings and memory -----------------------------------------------------------

/// `s` as the NUL-terminated UTF-16 the system's calls take.
pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

/// The text in a buffer the system filled: up to its first NUL.
pub fn from_wide(s: &[u16]) -> String {
    let end = s.iter().position(|c| *c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..end])
}

/// A copy of a string that stays the system's.
///
/// # Safety
/// `p` is null or points to NUL-terminated UTF-16.
pub unsafe fn text(p: PCWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: as the caller says.
    String::from_utf16_lossy(unsafe { p.as_wide() })
}

/// Memory the system allocated for us, given back at the end.
pub struct Given<T>(NonNull<T>);

// SAFETY: the allocator behind it takes memory back on any thread, and
// nobody else has the pointer.
unsafe impl<T: Send> Send for Given<T> {}

impl<T> Given<T> {
    /// None for null.
    ///
    /// # Safety
    /// `p` comes from a call that leaves it to its caller to free it with
    /// `CoTaskMemFree`, and holds a `T`.
    pub unsafe fn new(p: *mut T) -> Option<Given<T>> {
        NonNull::new(p).map(Given)
    }
}

impl<T> Deref for Given<T> {
    type Target = T;
    fn deref(&self) -> &T {
        // SAFETY: `new` got a valid pointer that is ours alone.
        unsafe { self.0.as_ref() }
    }
}

impl<T> Drop for Given<T> {
    fn drop(&mut self) {
        // SAFETY: allocated there, freed once.
        unsafe { CoTaskMemFree(Some(self.0.as_ptr().cast())) };
    }
}

/// A string the system leaves to us: copied, and freed.
///
/// # Safety
/// As for [`Given::new`]; the text ends with a NUL.
pub unsafe fn given_text(p: PWSTR) -> String {
    // SAFETY: as the caller says.
    unsafe {
        let own = Given::new(p.0);
        let s = text(PCWSTR(p.0));
        drop(own);
        s
    }
}

// --- waiting --------------------------------------------------------------------

/// A flag one thread or Windows sets and another waits for; waiting for it
/// takes it back.
pub struct Event(OwnedHandle);

impl Event {
    pub fn new() -> Result<Event, Error> {
        // SAFETY: an unnamed event; the handle is checked by the call.
        let h = unsafe { CreateEventW(None, false, false, None) }.at("CreateEventW")?;
        // SAFETY: a new handle, ours from here on.
        Ok(Event(unsafe { OwnedHandle::from_raw_handle(h.0) }))
    }

    pub fn set(&self) {
        // SAFETY: a live event of ours; nothing can go wrong with it.
        let _ = unsafe { SetEvent(self.handle()) };
    }

    /// What the system's calls take. Valid as long as `self`.
    pub fn handle(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }

    /// Whether it was set in that time (None: however long that takes).
    pub fn wait(&self, time: Option<Duration>) -> bool {
        // SAFETY: a live handle.
        unsafe { WaitForSingleObject(self.handle(), millis(time)) == WAIT_OBJECT_0 }
    }
}

/// Waits for the first of them: its place in the list, or None when the time
/// is over (or the wait failed: a list that is empty or too long).
///
/// # Safety
/// All of them are open and stay open meanwhile.
pub unsafe fn wait_for_any(handles: &[HANDLE], time: Option<Duration>) -> Option<usize> {
    // SAFETY: as the caller says.
    let r = unsafe { WaitForMultipleObjects(handles, false, millis(time)) };
    let i = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
    (i < handles.len()).then_some(i)
}

/// Rounded up: a wait that ends a little early is asked for again at once.
fn millis(time: Option<Duration>) -> u32 {
    match time {
        None => INFINITE,
        Some(t) => t.as_micros().div_ceil(1000).min(u128::from(INFINITE - 1)) as u32,
    }
}

// --- properties -------------------------------------------------------------------

/// What Windows and the driver say about a device. A value that is not there
/// or of another type than expected is None; an error is one of the store,
/// as when the device went away meanwhile.
pub struct Props(IPropertyStore);

impl Props {
    pub fn of(device: &IMMDevice) -> Result<Props, Error> {
        // SAFETY: a plain call on a live object.
        unsafe { device.OpenPropertyStore(STGM_READ) }
            .at("IMMDevice::OpenPropertyStore")
            .map(Props)
    }

    fn value(&self, key: &PROPERTYKEY) -> Result<PROPVARIANT, Error> {
        // SAFETY: a plain call; the value frees itself.
        unsafe { self.0.GetValue(key) }.at("IPropertyStore::GetValue")
    }

    pub fn text(&self, key: &PROPERTYKEY) -> Result<Option<String>, Error> {
        Ok(as_text(&self.value(key)?))
    }

    pub fn number(&self, key: &PROPERTYKEY) -> Result<Option<u32>, Error> {
        let v = self.value(key)?;
        // SAFETY: the type tag says which field is set.
        Ok((v.vt() == VT_UI4).then(|| unsafe { v.Anonymous.Anonymous.Anonymous.ulVal }))
    }

    pub fn flag(&self, key: &PROPERTYKEY) -> Result<Option<bool>, Error> {
        let v = self.value(key)?;
        // SAFETY: as above.
        Ok((v.vt() == VT_BOOL)
            .then(|| unsafe { v.Anonymous.Anonymous.Anonymous.boolVal }.as_bool()))
    }

    pub fn format(&self, key: &PROPERTYKEY) -> Result<Option<Format>, Error> {
        let v = self.value(key)?;
        if v.vt() != VT_BLOB {
            return Ok(None);
        }
        // SAFETY: as above: a length and that many bytes, which belong to
        // the value.
        let bytes = unsafe {
            let b = &v.Anonymous.Anonymous.Anonymous.blob;
            if b.pBlobData.is_null() {
                &[][..]
            } else {
                std::slice::from_raw_parts(b.pBlobData, b.cbSize as usize)
            }
        };
        Ok(Format::read(bytes))
    }
}

/// Some drivers write the empty string where they have nothing to say.
fn as_text(v: &PROPVARIANT) -> Option<String> {
    if v.vt() != VT_LPWSTR {
        return None;
    }
    // SAFETY: the type tag says which field is set; the string belongs to
    // the value and ends with a NUL.
    let s = unsafe { text(PCWSTR(v.Anonymous.Anonymous.Anonymous.pwszVal.0)) };
    (!s.is_empty()).then_some(s)
}

/// A sound format, as far as people care.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Format {
    pub rate: u32,
    pub channels: u16,
    /// Bits that count (24 of 32, say).
    pub bits: u16,
    pub float: bool,
}

impl std::fmt::Display for Format {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Format {
            rate,
            channels,
            bits,
            float,
        } = self;
        let kind = if *float { "float" } else { "bit" };
        write!(f, "{rate} Hz, {channels} ch, {bits} {kind}")
    }
}

const PLAIN: usize = size_of::<WAVEFORMATEX>();
const LONG: usize = size_of::<WAVEFORMATEXTENSIBLE>();

impl Format {
    /// From the bytes of a `WAVEFORMATEX`, short or extended.
    pub fn read(bytes: &[u8]) -> Option<Format> {
        let u16_at = |at: usize| Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
        let u32_at = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
        let tag = u16_at(0)?;
        let mut format = Format {
            channels: u16_at(2)?,
            rate: u32_at(4)?,
            bits: u16_at(14)?,
            float: tag == 3,
        };
        // WAVE_FORMAT_EXTENSIBLE: valid bits, channel mask, and a GUID that
        // starts with the plain format's tag.
        if tag == 0xfffe && u16_at(16)? as usize >= LONG - PLAIN {
            let valid = u16_at(18)?;
            if valid != 0 {
                format.bits = valid;
            }
            format.float = u16_at(24)? == 3;
        }
        Some(format)
    }

    /// From what `IAudioClient::GetMixFormat` and its like return.
    ///
    /// # Safety
    /// `p` points to a `WAVEFORMATEX` with the `cbSize` bytes it names after
    /// it.
    pub unsafe fn of(p: *const WAVEFORMATEX) -> Option<Format> {
        // SAFETY: as the caller says.
        let bytes = unsafe {
            let extra = (&raw const (*p).cbSize).read_unaligned() as usize;
            std::slice::from_raw_parts(p.cast::<u8>(), PLAIN + extra)
        };
        Format::read(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{E_ACCESSDENIED, S_FALSE};

    #[test]
    fn errors_name_the_call_and_the_code() {
        let e = E_ACCESSDENIED.at("IAudioClient::Initialize").unwrap_err();
        assert_eq!(e.to_string(), "IAudioClient::Initialize: 0x80070005");
        assert_eq!(S_FALSE.at("anything"), Ok(()));
    }

    #[test]
    fn com_can_be_entered_again_and_beside_a_windows_thread() {
        use windows::Win32::System::Com::COINIT_APARTMENTTHREADED;
        std::thread::spawn(|| {
            let outer = Com::enter().unwrap();
            assert!(outer.ours);
            drop(Com::enter().unwrap());
            enumerator().unwrap();
        })
        .join()
        .unwrap();
        std::thread::spawn(|| {
            // SAFETY: this thread ends with the test.
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.unwrap();
            let guard = Com::enter().unwrap();
            assert!(!guard.ours);
            enumerator().unwrap();
        })
        .join()
        .unwrap();
    }

    #[test]
    fn strings_go_there_and_back() {
        let s = "Mikrofon (Größe 5, 麦克风)";
        let w = wide(s);
        assert_eq!(w.last(), Some(&0));
        assert_eq!(from_wide(&w), s);
        assert_eq!(from_wide(&w[..w.len() - 1]), s, "a buffer without a NUL");
        // SAFETY: NUL-terminated, and null.
        unsafe {
            assert_eq!(text(PCWSTR(w.as_ptr())), s);
            assert_eq!(text(PCWSTR::null()), "");
            assert_eq!(given_text(PWSTR::null()), "");
        }
    }

    #[test]
    fn an_event_is_taken_by_the_one_who_waits() {
        let (a, b) = (Event::new().unwrap(), Event::new().unwrap());
        assert!(!a.wait(Some(Duration::ZERO)));
        a.set();
        assert!(a.wait(None));
        assert!(!a.wait(Some(Duration::from_micros(1))));
        b.set();
        // SAFETY: both live to the end of the test.
        unsafe {
            let any = [a.handle(), b.handle()];
            assert_eq!(wait_for_any(&any, None), Some(1));
            assert_eq!(wait_for_any(&any, Some(Duration::ZERO)), None);
            assert_eq!(wait_for_any(&[], Some(Duration::ZERO)), None);
        }
    }

    #[test]
    fn formats_are_read_from_their_bytes() {
        // What Windows keeps for a cable end: 48 kHz, 24 bit, stereo.
        let cable = [
            0xfe, 0xff, 2, 0, 0x80, 0xbb, 0, 0, 0, 0x65, 4, 0, 6, 0, 0x18, 0, 0x16, 0, 0x18, 0, 3,
            0, 0, 0, 1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
        ];
        let f = Format::read(&cable).unwrap();
        assert_eq!(f.to_string(), "48000 Hz, 2 ch, 24 bit");
        let mut float = cable;
        (float[14], float[18], float[24]) = (32, 32, 3);
        let f = Format::read(&float).unwrap();
        assert_eq!(f.to_string(), "48000 Hz, 2 ch, 32 float");
        // The short form, 16 kHz float.
        let plain = [
            3, 0, 1, 0, 0x80, 0x3e, 0, 0, 0, 0xfa, 0, 0, 4, 0, 0x20, 0, 0, 0,
        ];
        let f = Format::read(&plain).unwrap();
        assert_eq!(f.to_string(), "16000 Hz, 1 ch, 32 float");
        for cut in [0, 1, 15, 17, 24] {
            assert_eq!(Format::read(&cable[..cut]), None, "{cut} bytes");
        }
        // SAFETY: a whole format with the size it names.
        let same = unsafe { Format::of(cable.as_ptr().cast()) };
        assert_eq!(same, Format::read(&cable));
    }
}
