// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Puts the usbip-win2 driver on this computer, and takes it away again.
//! Needs administrator rights.
//!
//! Not with the project's own setup program: that one puts its filter on
//! every USB 3 hub, which restarts them with everything that hangs on them,
//! and wants a restart of Windows. Here a virtual host controller is
//! registered and gets its driver, and the filter goes on the virtual hub
//! alone. The way it is done follows HIDMaestro (`UsbipDriverInstaller*.cs`,
//! `UsbipRemoval.cs`, MIT License, Copyright (c) 2026 HIDMaestro
//! Contributors).

use super::host::Host;
use super::sys::{failed, wide, Handle};
use super::tree::{self, Node};
use super::{until, GONE};
use crate::layout;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::core::{BOOL, GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::{
    DEVPKEY_Device_Stack, DEVPKEY_Device_UpperFilters, DEVPROP_TYPE_STRING,
};
use windows::Win32::Foundation::{
    LocalFree, DEVPROPKEY, ERROR_FILE_NOT_FOUND, ERROR_SERVICE_DOES_NOT_EXIST,
    ERROR_SERVICE_MARKED_FOR_DELETE, HLOCAL, HWND, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    CreateDirectoryW, MoveFileExW, DELETE, MOVEFILE_DELAY_UNTIL_REBOOT,
};
use windows::Win32::System::Services::*;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::{
    CreateMutexW, OpenMutexW, ReleaseMutex, WaitForSingleObject, SYNCHRONIZATION_SYNCHRONIZE,
};

/// The virtual host controller's hardware id.
pub const HARDWARE: &str = r"ROOT\USBIP_WIN2\UDE";

/// The files of usbip-win2 0.9.8.1 for x64 and their SHA-256, as in
/// `packaging/windows/usbip-win2/SHA256SUMS`.
const FILES: [(&str, &str); 4] = [
    (INF, INF_HASH),
    (
        "usbip2_ude.sys",
        "abd4fc43dce40e027e4acc884cbfe92433e026206f6565c5ee5284a39441169a",
    ),
    (
        "usbip2_ude.cat",
        "84dd6cc5985857adf1514a9ee202210ff3ee1384c9be40fd49d6810e23e25f3a",
    ),
    (
        FILTER_FILE,
        "b93a5fc3c23d56f9b49634742374e32f269e53f764caa2d5fcb43e3259f7eced",
    ),
];
const INF: &str = "usbip2_ude.inf";
const INF_HASH: &str = "1ae9e8dc497929de1a6be1291ae1dca6a19e7fd6c0351e8c266f65dd91f15073";
const FILTER_FILE: &str = "usbip2_filter.sys";

/// The class the INF names: USB controllers and hubs.
const CLASS: GUID = GUID::from_u128(0x36fc9e60_c465_11cf_8056_444553540000);

/// How the names of the filter's services begin, and of their files in
/// `System32\drivers`. Not `usbip2_filter`: that is the one of usbip-win2's
/// own setup.
const FILTER: &str = "HushMicUsbipFilter";
/// How they end if the driver's package is HushMic's too: see
/// [`package_is_ours`].
const WITH_PACKAGE: &str = "-package";

/// The record of what [`install`] did, kept on the controller it
/// registered: Windows forgets it together with the controller, so that one
/// another program registers later is never taken for ours.
const RECORD: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0xd2f0068b_b5f5_435b_9c5b_5ebaccbb94f9),
    pid: 2,
};
/// The controller is HushMic's.
const CONTROLLER: &str = "HushMic";
/// So is the driver's package in Windows' store: it was not there before.
const AND_PACKAGE: &str = "HushMic, with its driver package";

/// For a step of Windows' setup. A normal one takes some seconds; one that
/// Windows cannot do can take minutes.
const STEP: Duration = Duration::from_secs(90);
/// Until a controller that was started is there, and its hub.
const START: Duration = Duration::from_secs(30);

fn sha256(data: &[u8]) -> io::Result<String> {
    let mut hash = [0; 32];
    // SAFETY: a constant handle of Windows', and buffers of known length.
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash) }
        .ok()
        .map_err(|e| failed("BCryptHash", e))?;
    Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
}

/// The driver's files, read once and checked. Where they came from, every
/// program of the user can change them, so only what is in here counts.
pub struct Files(Vec<(&'static str, Vec<u8>)>);

impl Files {
    pub fn check(folder: &Path) -> io::Result<Files> {
        let read = |(name, hash): (&'static str, &str)| {
            let path = folder.join(name);
            let mut data = Vec::new();
            File::open(&path)
                .and_then(|f| f.take(1 << 24).read_to_end(&mut data))
                .map_err(|e| about(&path, e))?;
            if sha256(&data)? != hash {
                let release = layout::RELEASE;
                let text = format!("{name} is not the one of usbip-win2 {release}");
                return Err(io::Error::new(ErrorKind::InvalidData, text));
            }
            Ok((name, data))
        };
        FILES
            .into_iter()
            .map(read)
            .collect::<Result<_, _>>()
            .map(Files)
    }

    fn filter(&self) -> &[u8] {
        let file = self.0.iter().find(|(name, _)| *name == FILTER_FILE);
        file.map_or(&[][..], |(_, data)| &data[..])
    }

    /// Writes them to a folder of their own, for Windows, which opens them
    /// by their names.
    fn unpack(&self) -> io::Result<Folder> {
        let folder = Folder::new()?;
        for (name, data) in &self.0 {
            let path = folder.0.join(name);
            File::create_new(&path)
                .and_then(|mut f| f.write_all(data))
                .map_err(|e| about(&path, e))?;
        }
        Ok(folder)
    }
}

fn about(path: &Path, e: io::Error) -> io::Error {
    io::Error::new(e.kind(), format!("{}: {e}", path.display()))
}

/// A new folder in `C:\Windows\Temp`, where only administrators and Windows
/// can write. It goes with the value.
struct Folder(PathBuf);

/// How the folders' names begin.
const FOLDER: &str = "HushMic-usb-driver-";
/// Who may do what there, from the moment the folder is there. The owner is
/// not the user: an owner can always change the list.
const ACCESS: &str = "O:BAG:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

impl Folder {
    fn new() -> io::Result<Folder> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let name = format!("{FOLDER}{}-{:x}", std::process::id(), now.as_nanos());
        let path = temp()?.join(name);
        let access = Access::new(ACCESS)?;
        let name = wide(&path.to_string_lossy());
        // SAFETY: a text with its end, and a structure that says its size.
        unsafe { CreateDirectoryW(PCWSTR(name.as_ptr()), Some(&access.attributes())) }
            .map_err(|e| failed("CreateDirectory", e))?;
        Ok(Folder(path))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn temp() -> io::Result<PathBuf> {
    Ok(system32()?.with_file_name("Temp"))
}

/// Who may do what, as Windows wants to have it told.
struct Access(PSECURITY_DESCRIPTOR);

impl Access {
    /// From the words of Windows' "security descriptor definition language".
    fn new(words: &str) -> io::Result<Access> {
        let words = wide(words);
        let mut access = Access(PSECURITY_DESCRIPTOR::default());
        // SAFETY: a text with its end; what it gives belongs to the value.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(words.as_ptr()),
                SDDL_REVISION_1,
                &mut access.0,
                None,
            )
        }
        .map_err(|e| failed("ConvertStringSecurityDescriptorToSecurityDescriptor", e))?;
        Ok(access)
    }

    /// In the form a call takes that makes something. Good only while the
    /// value lives.
    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0 .0,
            bInheritHandle: false.into(),
        }
    }
}

impl Drop for Access {
    fn drop(&mut self) {
        // SAFETY: given to this value alone, and freed once.
        unsafe { LocalFree(Some(HLOCAL(self.0 .0))) };
    }
}

/// Takes away the folders of setups that were killed. Only while no other
/// setup runs (see [`Alone`]).
fn sweep() {
    let all = temp().and_then(fs::read_dir);
    for folder in all.into_iter().flatten().flatten() {
        if folder.file_name().to_string_lossy().starts_with(FOLDER) {
            let _ = fs::remove_dir_all(folder.path());
        }
    }
}

/// Keeps a second setup waiting while the value lives, and every HushMic
/// from plugging in.
pub struct Alone(Handle);

/// The name of the mutex behind it.
const ALONE: &str = r"Global\HushMic USB microphone setup";

impl Alone {
    pub fn new() -> io::Result<Alone> {
        Alone::named(ALONE)
    }

    fn named(name: &str) -> io::Result<Alone> {
        let name = wide(name);
        // SAFETY: a text with its end; the handle belongs to the value.
        let mutex = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }
            .map(Handle)
            .map_err(|e| failed("CreateMutex", e))?;
        // SAFETY: an open handle.
        match unsafe { WaitForSingleObject(mutex.0, 2 * STEP.as_millis() as u32) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Alone(mutex)),
            _ => Err(io::Error::new(
                ErrorKind::TimedOut,
                "another setup of the driver runs",
            )),
        }
    }
}

/// The driver is being set up or taken away, by whomever.
pub fn runs() -> bool {
    is_there(ALONE)
}

fn is_there(mutex: &str) -> bool {
    let name = wide(mutex);
    // SAFETY: a text with its end; the handle belongs to the value.
    let mutex = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(name.as_ptr())) };
    match mutex.map(Handle) {
        Ok(_) => true,
        // Only the administrator that made it may open it. Who may not
        // learns by that that it is there.
        Err(e) => e.code() != ERROR_FILE_NOT_FOUND.to_hresult(),
    }
}

impl Drop for Alone {
    fn drop(&mut self) {
        // SAFETY: taken by this thread in `new`.
        unsafe {
            let _ = ReleaseMutex(self.0 .0);
        }
    }
}

/// Runs a step of Windows' setup that may never come back, and stops waiting
/// for it after a while. There is no way to stop the step itself.
fn limited<T: Send + 'static>(
    what: &str,
    step: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let (done, wait) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("usb driver setup".into())
        .spawn(move || done.send(step()))?;
    wait.recv_timeout(STEP).unwrap_or_else(|_| {
        let text = format!("{what} did not end within {} s", STEP.as_secs());
        Err(io::Error::new(ErrorKind::TimedOut, text))
    })
}

/// The device in the form Windows' setup functions want.
struct Device {
    set: HDEVINFO,
    data: SP_DEVINFO_DATA,
}

impl Device {
    fn new() -> io::Result<Device> {
        // SAFETY: a new list, which belongs to the value.
        let set = unsafe { SetupDiCreateDeviceInfoList(None, None) }
            .map_err(|e| failed("SetupDiCreateDeviceInfoList", e))?;
        let data = SP_DEVINFO_DATA {
            cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        Ok(Device { set, data })
    }

    /// The one with this instance id, plugged in or not.
    fn open(id: &str) -> io::Result<Device> {
        let mut d = Device::new()?;
        let id = wide(id);
        // SAFETY: a text with its end, and a structure that says its size.
        unsafe { SetupDiOpenDeviceInfoW(d.set, PCWSTR(id.as_ptr()), None, 0, Some(&mut d.data)) }
            .map_err(|e| failed("SetupDiOpenDeviceInfo", e))?;
        Ok(d)
    }

    /// Registers a controller, without a driver yet.
    fn register(record: &str) -> io::Result<Device> {
        let mut d = Device::new()?;
        let name = wide("USB");
        let hardware = bytes(&list(&[HARDWARE]));
        let record = bytes(&wide(record));
        // SAFETY: texts with their ends, buffers of known length, and a
        // structure that says its size.
        unsafe {
            SetupDiCreateDeviceInfoW(
                d.set,
                PCWSTR(name.as_ptr()),
                &CLASS,
                None,
                None,
                DICD_GENERATE_ID,
                Some(&mut d.data),
            )
            .map_err(|e| failed("SetupDiCreateDeviceInfo", e))?;
            let of = SPDRP_HARDWAREID;
            SetupDiSetDeviceRegistryPropertyW(d.set, &mut d.data, of, Some(&hardware))
                .map_err(|e| failed("SetupDiSetDeviceRegistryProperty", e))?;
            // Before it is registered: from then on it stays, whatever
            // happens to this process.
            let (data, is) = (&d.data, DEVPROP_TYPE_STRING);
            SetupDiSetDevicePropertyW(d.set, data, &RECORD, is, Some(&record), 0)
                .map_err(|e| failed("SetupDiSetDeviceProperty", e))?;
            SetupDiCallClassInstaller(DIF_REGISTERDEVICE, d.set, Some(&d.data))
                .map_err(|e| failed("DIF_REGISTERDEVICE", e))?;
        }
        Ok(d)
    }

    fn node(&self) -> Node {
        Node(self.data.DevInst)
    }

    /// Takes the device out of Windows, at the next start if somebody does
    /// not let go of it.
    fn uninstall(&self) -> io::Result<()> {
        // With nowhere to write this, Windows itself asks the user for a
        // restart, and waits for the answer.
        let mut restart = BOOL(0);
        let write = Some(&raw mut restart);
        // SAFETY: a list with this device in it, and a number to write to.
        unsafe { DiUninstallDevice(HWND::default(), self.set, &self.data, 0, write) }
            .map_err(|e| failed("DiUninstallDevice", e))
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: made by this value, and destroyed once.
        unsafe {
            let _ = SetupDiDestroyDeviceInfoList(self.set);
        }
    }
}

/// Texts as Windows wants a list of them.
fn list(texts: &[impl AsRef<str>]) -> Vec<u16> {
    let each = texts.iter().flat_map(|t| wide(t.as_ref()));
    each.chain(Some(0)).collect()
}

fn bytes(units: &[u16]) -> Vec<u8> {
    units.iter().flat_map(|u| u.to_le_bytes()).collect()
}

/// The controllers in Windows' tree, every program's.
pub fn controllers() -> Vec<Node> {
    use windows::Win32::Devices::Properties::DEVPKEY_Device_HardwareIds;
    let is_one = |n: &Node| {
        let ids = n.strings(&DEVPKEY_Device_HardwareIds);
        ids.iter().any(|id| id.eq_ignore_ascii_case(HARDWARE))
    };
    let nodes = tree::known("ROOT");
    let nodes = nodes.iter().filter_map(|id| Node::find(id));
    nodes.filter(is_one).collect()
}

/// How it is with the filter on a controller's hub.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Filter {
    /// Not there. The microphone works without, but Windows does not tell it
    /// when somebody listens, and gives programs nonsense for the time of
    /// each piece of sound.
    No,
    /// The hub takes it at its next start.
    Listed,
    Runs,
}

pub fn filter_of(controller: Node) -> Filter {
    // Every program that brings the filter gives it a name of its own.
    let is_one = |name: &String| {
        let name = name.to_ascii_lowercase();
        name.contains("usbip") && !name.ends_with(r"\usbip2_ude")
    };
    let hubs = controller.children();
    let any = |key| hubs.iter().any(|h| h.strings(key).iter().any(is_one));
    match (
        any(&DEVPKEY_Device_Stack),
        any(&DEVPKEY_Device_UpperFilters),
    ) {
        (true, _) => Filter::Runs,
        (false, true) => Filter::Listed,
        (false, false) => Filter::No,
    }
}

/// HushMic registered this controller.
pub fn is_ours(controller: &Node) -> bool {
    controller.string(&RECORD).is_some()
}

fn system32() -> io::Result<PathBuf> {
    let mut path = [0; 300];
    // SAFETY: writes into the buffer, whose length it knows.
    let n = unsafe { GetSystemDirectoryW(Some(&mut path)) } as usize;
    match path.get(..n) {
        Some(p) if n > 0 => Ok(String::from_utf16_lossy(p).into()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// The driver's package in Windows' store: `oem12.inf`.
fn package() -> io::Result<Option<String>> {
    for file in fs::read_dir(system32()?.with_file_name("INF"))? {
        let file = file?;
        let name = file.file_name().to_string_lossy().to_ascii_lowercase();
        if name.starts_with("oem") && name.ends_with(".inf") {
            // One that Windows takes away at this moment cannot be read.
            let data = fs::read(file.path()).unwrap_or_default();
            if sha256(&data)? == INF_HASH {
                return Ok(Some(name));
            }
        }
    }
    Ok(None)
}

/// Gives the controller `id` the driver that lies in `folder`. True: Windows
/// wants a restart to finish.
///
/// Not with `UpdateDriverForPlugAndPlayDevices`, the usual way: that one sets
/// up every controller of this kind again, another program's too, and takes
/// away what hangs on it.
fn give_driver(id: &str, folder: &Folder) -> io::Result<bool> {
    let inf = wide(&folder.0.join(INF).to_string_lossy());
    let mut stored = [0; 260];
    // SAFETY: texts with their ends, and a buffer whose length it knows.
    unsafe {
        // No questions; what would need one fails.
        let _ = SetupSetNonInteractiveMode(true);
        // Into Windows' store. If it is there already, only its name comes
        // back.
        SetupCopyOEMInfW(
            PCWSTR(inf.as_ptr()),
            PCWSTR::null(),
            SPOST_NONE,
            SP_COPY_STYLE(0),
            Some(&mut stored),
            None,
            None,
        )
    }
    .map_err(|e| failed("SetupCopyOEMInf", e))?;
    let mut d = Device::open(id)?;
    let mut how = SP_DEVINSTALL_PARAMS_W {
        cbSize: size_of::<SP_DEVINSTALL_PARAMS_W>() as u32,
        ..Default::default()
    };
    let mut driver = SP_DRVINFO_DATA_V2_W {
        cbSize: size_of::<SP_DRVINFO_DATA_V2_W>() as u32,
        ..Default::default()
    };
    let kind = SPDIT_COMPATDRIVER;
    let mut restart = BOOL(0);
    // SAFETY: a list with this device in it, structures that say their size,
    // and a number to write to.
    unsafe {
        SetupDiGetDeviceInstallParamsW(d.set, Some(&d.data), &mut how)
            .map_err(|e| failed("SetupDiGetDeviceInstallParams", e))?;
        // From this package alone: the store may have a later release.
        how.Flags |= DI_ENUMSINGLEINF;
        how.FlagsEx |= DI_FLAGSEX_ALLOWEXCLUDEDDRVS;
        how.DriverPath = stored;
        SetupDiSetDeviceInstallParamsW(d.set, Some(&d.data), &how)
            .map_err(|e| failed("SetupDiSetDeviceInstallParams", e))?;
        SetupDiBuildDriverInfoList(d.set, Some(&mut d.data), kind)
            .map_err(|e| failed("SetupDiBuildDriverInfoList", e))?;
        SetupDiEnumDriverInfoW(d.set, Some(&d.data), kind, 0, &mut driver)
            .map_err(|e| failed("SetupDiEnumDriverInfo", e))?;
        let flags = DIINSTALLDEVICE_FLAGS(0);
        let write = Some(&raw mut restart);
        DiInstallDevice(None, d.set, &d.data, Some(&driver), flags, write)
            .map_err(|e| failed("DiInstallDevice", e))?;
    }
    Ok(restart.as_bool())
}

/// Without administrator rights nothing here would get far. So it does not
/// even begin.
fn rights() -> io::Result<()> {
    Service::manager().map(drop)
}

/// Puts the driver on this computer. True: it works after a restart of
/// Windows.
pub fn install(files: &Files) -> io::Result<bool> {
    rights()?;
    sweep();
    let controller = match controllers().into_iter().find(is_ours) {
        // From a setup that was cut short, perhaps while the hub stood still.
        Some(controller) => {
            let stand = |hub: &Node| hub.runs().is_err();
            for hub in controller.children().into_iter().filter(stand) {
                let _ = start(hub);
            }
            controller
        }
        None => {
            let record = match package()? {
                Some(_) if !package_is_ours() => CONTROLLER,
                _ => AND_PACKAGE,
            };
            Device::register(record)?.node()
        }
    };
    if controller.runs() == Err(CM_PROB_DISABLED) {
        // SAFETY: only numbers.
        match unsafe { CM_Enable_DevNode(controller.0, 0) } {
            CR_SUCCESS => {}
            r => return Err(refused("CM_Enable_DevNode", r)),
        }
    }
    if controller.runs().is_err() {
        let id = controller.id().ok_or(ErrorKind::NotFound)?;
        let folder = files.unpack()?;
        let restart = limited("Windows' driver setup", move || give_driver(&id, &folder))?;
        // Windows also asks for a restart when it was faster than this: then
        // the controller runs already.
        let limit = if restart { Duration::ZERO } else { START };
        match until(limit, || controller.runs().ok()) {
            Some(()) => {}
            None if restart => return Ok(true),
            None => return Err(broken("controller", controller)),
        }
    }
    filter(controller, files)
}

fn broken(what: &str, device: Node) -> io::Error {
    let text = match device.runs() {
        Err(p) if p.0 != 0 => format!("Windows did not start the virtual {what} (problem {})", p.0),
        _ => format!("Windows did not start the virtual {what}"),
    };
    io::Error::other(text)
}

/// Puts the filter on the controller's hub. True: it works after a restart
/// of Windows.
fn filter(controller: Node, files: &Files) -> io::Result<bool> {
    let running = || controller.children().into_iter().find(|h| h.runs().is_ok());
    let hub = until(START, running).ok_or_else(|| broken("hub", controller))?;
    if filter_of(controller) == Filter::Runs {
        return Ok(false);
    }
    // What an earlier setup left.
    forget()?;
    let name = file(files.filter())?;
    service(&name)?;
    list_filter(hub, Some(&name))?;
    // The hub takes it when it starts. It starts again only while nothing
    // hangs on it.
    if !hub.children().is_empty() || !limited("the hub's restart", move || restart(hub))? {
        return Ok(true);
    }
    let there = || (hub.runs().is_ok() && filter_of(controller) == Filter::Runs).then_some(());
    if until(START, there).is_some() {
        return Ok(false);
    }
    // Better a hub without the filter than none.
    let e = broken("hub", hub);
    list_filter(hub, None)?;
    limited("the hub's restart", move || restart(hub))?;
    Err(e)
}

/// Starts a hub again. False: Windows does not let go of it now.
fn restart(hub: Node) -> io::Result<bool> {
    let stopped = stop(hub);
    if stopped {
        start(hub)?;
    }
    Ok(stopped)
}

fn stop(hub: Node) -> bool {
    let (mut veto, mut by) = (PNP_VETO_TYPE::default(), [0; 260]);
    // SAFETY: writes the one number, and the text into the buffer.
    let r = unsafe {
        let ui = CM_REMOVE_UI_NOT_OK;
        CM_Query_And_Remove_SubTreeW(hub.0, Some(&mut veto), Some(&mut by), ui)
    };
    r == CR_SUCCESS
}

fn start(hub: Node) -> io::Result<()> {
    // SAFETY: only numbers.
    match unsafe { CM_Setup_DevNode(hub.0, CM_SETUP_DEVNODE_READY) } {
        CR_SUCCESS => Ok(()),
        r => Err(refused("CM_Setup_DevNode", r)),
    }
}

fn refused(call: &str, r: CONFIGRET) -> io::Error {
    io::Error::other(format!("{call}: {}", r.0))
}

/// Puts this filter on the list of a hub's in place of HushMic's others, or
/// takes them all off.
fn list_filter(hub: Node, name: Option<&str>) -> io::Result<()> {
    let before = hub.strings(&DEVPKEY_Device_UpperFilters);
    let mut filters = before.clone();
    filters.retain(|f| !is_filter(f));
    filters.extend(name.map(String::from));
    if filters == before {
        return Ok(());
    }
    let list = if filters.is_empty() {
        Vec::new()
    } else {
        list(&filters)
    };
    let data = (!list.is_empty()).then_some(list.as_ptr().cast());
    let size = size_of_val(&list[..]) as u32;
    // SAFETY: a buffer of the length it is told, or none to forget the list.
    match unsafe { CM_Set_DevNode_Registry_PropertyW(hub.0, CM_DRP_UPPERFILTERS, data, size, 0) } {
        CR_SUCCESS => Ok(()),
        r => Err(refused("CM_Set_DevNode_Registry_Property", r)),
    }
}

/// The virtual and the real hubs that list the filter, also those that are
/// not there now: Windows takes up their entries again.
fn hubs_with_filter() -> Vec<Node> {
    let lists = |hub: &Node| {
        let filters = hub.strings(&DEVPKEY_Device_UpperFilters);
        filters.iter().any(|f| is_filter(f))
    };
    let known = tree::known("USB");
    let hubs = known.iter().filter(|id| id.starts_with(r"USB\ROOT_HUB"));
    hubs.filter_map(|id| Node::known(id))
        .filter(lists)
        .collect()
}

fn is_filter(name: &str) -> bool {
    let start = name.get(..FILTER.len());
    start.is_some_and(|s| s.eq_ignore_ascii_case(FILTER))
}

fn drivers() -> io::Result<PathBuf> {
    Ok(system32()?.join("drivers"))
}

/// The filter's services, by their files: of every setup that ran here.
fn filters() -> io::Result<Vec<String>> {
    let mut all = Vec::new();
    for file in fs::read_dir(drivers()?)? {
        let name = file?.file_name().to_string_lossy().into_owned();
        all.extend(name.strip_suffix(".sys").map(String::from));
    }
    all.retain(|name| is_filter(name));
    Ok(all)
}

/// A setup left the filter here, whether it runs or not.
pub fn has_filter() -> bool {
    filters().is_ok_and(|all| !all.is_empty())
}

/// The driver's package in Windows' store is HushMic's: it was not there
/// before. HushMic's controller says so. For the time after that one is gone
/// the filter's name does, which goes last: a removal that was cut short is
/// finished by the next.
fn package_is_ours() -> bool {
    let says = |c: &Node| c.string(&RECORD).as_deref() == Some(AND_PACKAGE);
    let too = |name: &String| name.ends_with(WITH_PACKAGE);
    controllers().iter().any(says) || filters().is_ok_and(|all| all.iter().any(too))
}

/// Writes the filter's file and says its name, which its service has too. A
/// new one every time: the one before may be in use, and Windows forgets a
/// service that runs only at its next start.
fn file(filter: &[u8]) -> io::Result<String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let end = if package_is_ours() { WITH_PACKAGE } else { "" };
    let name = format!("{FILTER}-{:x}{end}", now.as_millis());
    let mut file = File::create_new(drivers()?.join(format!("{name}.sys")))?;
    file.write_all(filter)?;
    file.sync_all()?;
    Ok(name)
}

/// Deletes the filter's services and files. True: one is in use, and goes
/// at the next start of Windows.
fn forget() -> io::Result<bool> {
    // Off the lists first, also a hub's that is not there now: none starts
    // with a filter that is gone.
    for hub in hubs_with_filter() {
        list_filter(hub, None)?;
    }
    let mut left = false;
    for name in filters()? {
        delete_service(&name)?;
        let path = drivers()?.join(format!("{name}.sys"));
        // A virus scanner may have it for a moment.
        let deleted = || fs::remove_file(&path).ok();
        if until(Duration::from_secs(1), deleted).is_some() {
            continue;
        }
        left = true;
        let path = wide(&path.to_string_lossy());
        // SAFETY: a text with its end.
        unsafe { MoveFileExW(PCWSTR(path.as_ptr()), None, MOVEFILE_DELAY_UNTIL_REBOOT) }
            .map_err(|e| failed("MoveFileEx", e))?;
    }
    Ok(left)
}

/// A handle of the service manager's, closed with the value.
struct Service(SC_HANDLE);

impl Service {
    fn manager() -> io::Result<Service> {
        // SAFETY: this computer's, and no name.
        unsafe { OpenSCManagerW(None, None, SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE) }
            .map(Service)
            .map_err(|e| failed("OpenSCManager", e))
    }

    fn open(&self, name: &str, access: u32) -> windows::core::Result<Service> {
        let name = wide(name);
        // SAFETY: an open handle and a text with its end.
        unsafe { OpenServiceW(self.0, PCWSTR(name.as_ptr()), access) }.map(Service)
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        // SAFETY: opened by this value, and closed once.
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

/// Makes the filter's service `name`, which runs the file of that name.
fn service(name: &str) -> io::Result<()> {
    let manager = Service::manager()?;
    let path = wide(&format!(r"\SystemRoot\System32\drivers\{name}.sys"));
    let name = wide(name);
    let shown = wide("HushMic: usbip-win2's filter on the virtual USB hub");
    let none = PCWSTR::null();
    // SAFETY: an open handle, texts with their ends.
    unsafe {
        CreateServiceW(
            manager.0,
            PCWSTR(name.as_ptr()),
            PCWSTR(shown.as_ptr()),
            SERVICE_QUERY_STATUS,
            SERVICE_KERNEL_DRIVER,
            SERVICE_DEMAND_START,
            SERVICE_ERROR_NORMAL,
            PCWSTR(path.as_ptr()),
            none,
            None,
            none,
            none,
            none,
        )
    }
    .map(|s| drop(Service(s)))
    .map_err(|e| failed("CreateService", e))
}

/// Deletes the filter's service `name`. While a hub runs the filter, Windows
/// only forgets it at its next start.
fn delete_service(name: &str) -> io::Result<()> {
    // SAFETY: an open handle.
    let deleted = Service::manager()?
        .open(name, DELETE.0)
        .and_then(|s| unsafe { DeleteService(s.0) });
    let gone = [
        ERROR_SERVICE_DOES_NOT_EXIST,
        ERROR_SERVICE_MARKED_FOR_DELETE,
    ];
    match deleted {
        Err(e) if !gone.iter().any(|g| e.code() == g.to_hresult()) => {
            Err(failed("DeleteService", e))
        }
        _ => Ok(()),
    }
}

/// Takes away what [`install`] brought. True: Windows does that at its next
/// start.
pub fn remove() -> io::Result<bool> {
    rights()?;
    sweep();
    let _door = super::door(super::PLUGS);
    let ours: Vec<Node> = controllers().into_iter().filter(is_ours).collect();
    for controller in &ours {
        vacate(*controller)?;
    }
    let package_too = package_is_ours();
    for controller in ours {
        let hubs = controller.children().into_iter().filter_map(Node::id);
        let hubs: Vec<String> = hubs.collect();
        let id = controller.id().ok_or(ErrorKind::NotFound)?;
        limited("the removal of the controller", move || {
            Device::open(&id)?.uninstall()
        })?;
        for hub in hubs {
            // Windows remembers a hub that is gone, and gives its settings to
            // the next controller's.
            if Node::find(&hub).is_none() && Node::known(&hub).is_some() {
                Device::open(&hub)?.uninstall()?;
            }
        }
    }
    let left = controllers();
    if package_too {
        remove_package(left.iter().all(is_ours))?;
    }
    // Last, for its name says whose the package is.
    let filter_left = forget()?;
    Ok(filter_left || left.iter().any(is_ours))
}

/// Takes the driver's package out of Windows' store. `alone`: also from
/// under our controller while it waits for the restart, but not from under
/// another program's: without force Windows says no.
fn remove_package(alone: bool) -> io::Result<()> {
    let Some(inf) = package()? else {
        return Ok(());
    };
    let force = if alone { SUOI_FORCEDELETE } else { 0 };
    let name = wide(&inf);
    // SAFETY: a text with its end.
    let r = unsafe { SetupUninstallOEMInfW(PCWSTR(name.as_ptr()), force, None) };
    match r.ok() {
        Err(e) if alone => Err(failed(&format!("SetupUninstallOEMInf of {inf}"), e)),
        _ => Ok(()),
    }
}

/// Unplugs HushMic's own microphones from the controller, and waits until
/// Windows is through with them. An error if another program has something on
/// it.
///
/// The wait is what counts: usbip-win2 0.9.8.1 takes Windows down with it (a
/// blue screen, stop code 0xD1) if its hub goes while a device is on its way
/// out.
/// A dead device (see `Mic::appear`) never leaves; the controller then takes
/// it along.
fn vacate(controller: Node) -> io::Result<()> {
    let id = controller.id().ok_or(ErrorKind::NotFound)?;
    let hosts = super::host::controllers_of(&id);
    let hosts: Vec<Host> = hosts
        .iter()
        .map(|p| Host::open(p))
        .collect::<Result<_, _>>()?;
    let vacant = || -> io::Result<bool> {
        let mut rows = 0;
        for host in &hosts {
            for row in host.rows()? {
                if !row.at.bus_id.starts_with(super::BUS) {
                    let text = format!(
                        "another program uses the driver: it plugged in {} from {}",
                        row.at.bus_id, row.at.host
                    );
                    return Err(io::Error::new(ErrorKind::ResourceBusy, text));
                }
                host.plug_out(&row)?;
                rows += 1;
            }
        }
        let hubs = controller.children();
        Ok(rows == 0 && hubs.iter().all(|hub| hub.children().is_empty()))
    };
    let done = || match vacant() {
        Ok(false) => None,
        r => Some(r.map(drop)),
    };
    until(GONE, done).unwrap_or(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::super::{attach, open, serve::Serving, Mic, TALK};
    use super::*;
    use crate::driver::{self, State};
    use crate::layout::{Location, Row};
    use crate::session::Session;
    use crate::{Error, Identity};
    use std::net::{Ipv4Addr, TcpListener};
    use std::sync::atomic::Ordering::Relaxed;
    use windows::core::PWSTR;
    use windows::Win32::Devices::Properties::DEVPROP_TYPE_EMPTY;
    use windows::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW, SE_FILE_OBJECT,
    };
    use windows::Win32::Security::{DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION};

    const SHIPPED: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        r"\..\..\packaging\windows\usbip-win2"
    );

    /// On a computer without the sources the environment says where they are.
    fn shipped() -> PathBuf {
        std::env::var_os("HUSHMIC_TEST_DRIVER").map_or(SHIPPED.into(), PathBuf::from)
    }

    /// A copy of the driver's files that a test may spoil. Its path is
    /// longer than Windows' setup functions take one.
    struct Copy(PathBuf);

    impl Copy {
        fn new() -> Copy {
            let name = format!("usbmic-changed-{}", std::process::id());
            let folder = std::env::temp_dir().join(name).join("x".repeat(250));
            fs::create_dir_all(&folder).unwrap();
            for (name, _) in FILES {
                fs::copy(Path::new(SHIPPED).join(name), folder.join(name)).unwrap();
            }
            Copy(folder)
        }
    }

    impl Drop for Copy {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    #[test]
    fn what_we_ship_is_what_we_take() {
        let files = Files::check(SHIPPED.as_ref()).unwrap();
        let names = files.0.iter().map(|(name, _)| *name);
        assert!(names.eq(FILES.map(|(name, _)| name)));
        assert_eq!(files.filter().len(), 61928);
    }

    #[test]
    fn a_file_that_is_another_is_refused() {
        for (name, _) in FILES {
            let copy = Copy::new();
            Files::check(&copy.0).unwrap();
            let path = copy.0.join(name);
            let mut data = fs::read(&path).unwrap();
            data[1000] ^= 1;
            fs::write(&path, data).unwrap();
            let e = Files::check(&copy.0).err().unwrap();
            assert_eq!(e.kind(), ErrorKind::InvalidData);
            assert!(e.to_string().starts_with(name), "{e}");
            fs::remove_file(&path).unwrap();
            let e = Files::check(&copy.0).err().unwrap();
            assert_eq!(e.kind(), ErrorKind::NotFound);
            assert!(e.to_string().contains(name), "{e}");
        }
        let nowhere = Files::check(r"C:\there\is\no\such\folder".as_ref());
        assert_eq!(nowhere.err().unwrap().kind(), ErrorKind::NotFound);
    }

    /// The owner of a file or folder, and who may do what with it.
    fn access(path: &Path) -> String {
        let path = wide(&path.to_string_lossy());
        let what = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
        let (mut descriptor, mut text) = (PSECURITY_DESCRIPTOR::default(), PWSTR::null());
        // SAFETY: a text with its end; what the calls give is freed once.
        unsafe {
            let (path, kind) = (PCWSTR(path.as_ptr()), SE_FILE_OBJECT);
            GetNamedSecurityInfoW(path, kind, what, None, None, None, None, &mut descriptor)
                .ok()
                .unwrap();
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                SDDL_REVISION_1,
                what,
                &mut text,
                None,
            )
            .unwrap();
            let own = text.to_string().unwrap();
            LocalFree(Some(HLOCAL(text.0.cast())));
            LocalFree(Some(HLOCAL(descriptor.0)));
            own
        }
    }

    /// Nobody else than administrators and Windows can change the files
    /// between our look at them and Windows'.
    #[test]
    fn windows_gets_what_was_checked() {
        let files = Files::check(&shipped()).unwrap();
        if rights().is_err() {
            assert!(files.unpack().is_err());
            return;
        }
        let folder = files.unpack().unwrap();
        assert_eq!(access(&folder.0), ACCESS.replace("G:BA", ""));
        for (name, data) in &files.0 {
            let path = folder.0.join(name);
            assert!(fs::read(&path).unwrap() == *data, "{name}");
            let inherited = access(&path).replace("AI", "");
            assert_eq!(inherited, "O:BAD:(A;ID;FA;;;SY)(A;ID;FA;;;BA)");
        }
        let path = folder.0.clone();
        drop(folder);
        assert!(!path.exists());
    }

    #[test]
    fn everybody_sees_that_a_setup_runs() {
        // Not the real one: this computer may have a HushMic that works.
        let name = format!(r"Local\HushMic test {}", std::process::id());
        assert!(!is_there(&name));
        let alone = Alone::named(&name).unwrap();
        assert!(is_there(&name));
        drop(alone);
        assert!(!is_there(&name));
    }

    #[test]
    fn hushmics_filter_is_known_by_its_name() {
        let ours = [
            FILTER,
            "HushMicUsbipFilter-19b5",
            "hushmicusbipfilter-1-package",
        ];
        assert!(ours.iter().all(|name| is_filter(name)));
        let others = ["usbip2_filter", "HushMic", "", "HushMicUsbipFilté"];
        assert!(!others.iter().any(|name| is_filter(name)));
    }

    #[test]
    fn a_list_ends_twice() {
        let texts = |l: &[&str]| String::from_utf16(&list(l)).unwrap();
        assert_eq!(texts(&["ab", "c"]), "ab\0c\0\0");
        assert_eq!(bytes(&list(&["a"])), [97, 0, 0, 0, 0, 0]);
    }

    struct Silence;

    impl crate::Source for Silence {
        fn listened(&mut self, _: bool) {}
        fn fill(&mut self, out: &mut [i16]) {
            out.fill(0);
        }
    }

    /// Plugs in a device as another program does: its bus id is not
    /// HushMic's. The device, and its line in the driver's list.
    fn another_device(host: &Host) -> (Serving, Row) {
        let device = crate::device::Device::new("Another Microphone", "ANOTHER", 2);
        let session = Session::new(device);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let at = Location {
            bus_id: "1-1".into(),
            service: listener.local_addr().unwrap().port().to_string(),
            host: Ipv4Addr::LOCALHOST.to_string(),
        };
        let (stream, row) = attach(host, listener, at, session.descriptor()).unwrap();
        let serving = Serving::start(stream, session, Box::new(Silence)).unwrap();
        let there = || (serving.seen.asked.load(Relaxed) > 5).then_some(());
        until(TALK, there).expect("Windows asks the device");
        (serving, row)
    }

    fn microphone() -> Result<Mic, Error> {
        Mic::plug_as(&Identity::test(), Box::new(Silence))
    }

    /// Takes the controllers away, and leaves the rest.
    fn without_controllers() {
        for controller in controllers() {
            vacate(controller).unwrap();
            let id = controller.id().unwrap();
            Device::open(&id).unwrap().uninstall().unwrap();
        }
    }

    // The tests from here on install and remove the driver. For a computer
    // for tests without it, with administrator rights, one after the other.

    #[test]
    #[ignore = "installs and removes the driver"]
    fn another_programs_device_keeps_the_driver() {
        let works = State::Yes(layout::RELEASE.into());
        assert!(!driver::is_ours());
        assert_eq!(driver::install(&shipped()).unwrap(), works);
        assert!(driver::is_ours());
        let host = open().unwrap();
        let (serving, row) = another_device(&host);
        let e = driver::remove().unwrap_err();
        println!("{e}");
        assert_eq!(e.kind(), ErrorKind::ResourceBusy);
        assert!(!serving.seen.over.load(Relaxed));
        assert_eq!(driver::state(), works);
        host.plug_out(&row).unwrap();
        drop((serving, host));
        assert_eq!(driver::remove().unwrap(), State::No);
        assert!(controllers().is_empty() && package().unwrap().is_none());
        assert!(!driver::is_ours());
    }

    /// As the uninstaller of usbip-win2's own setup does it: every controller
    /// and the package go, whoever they belong to.
    #[test]
    #[ignore = "installs and removes the driver"]
    fn what_another_uninstaller_leaves_of_ours_goes_too() {
        let works = State::Yes(layout::RELEASE.into());
        for again in [true, false] {
            assert_eq!(driver::install(&shipped()).unwrap(), works);
            without_controllers();
            forget_package();
            assert_eq!(driver::state(), State::No);
            assert!(driver::is_ours());
            if !again {
                assert_eq!(driver::remove().unwrap(), State::No);
            }
        }
        assert!(!driver::is_ours());
    }

    /// However far the setup before came, the next one finishes it.
    #[test]
    #[ignore = "installs and removes the driver"]
    fn a_setup_that_was_cut_short_is_finished() {
        let works = State::Yes(layout::RELEASE.into());
        let files = Files::check(&shipped()).unwrap();
        let registered = || Device::register(AND_PACKAGE).unwrap().node();
        let with_driver = || {
            let node = registered();
            give_driver(&node.id().unwrap(), &files.unpack().unwrap()).unwrap();
            until(START, || node.children().first().copied()).expect("a hub")
        };
        let with_filter = || {
            let hub = with_driver();
            let name = file(files.filter()).unwrap();
            service(&name).unwrap();
            list_filter(hub, Some(&name)).unwrap();
            hub
        };
        let steps: [(&str, &dyn Fn(), State); 4] = [
            ("registered", &|| _ = registered(), State::No),
            ("with its driver", &|| _ = with_driver(), State::No),
            ("with the filter", &|| _ = with_filter(), State::Restart),
            (
                "with its hub stopped",
                &|| assert!(stop(with_filter())),
                State::Restart,
            ),
        ];
        for (how_far, step, then) in steps {
            step();
            let folder = std::mem::ManuallyDrop::new(files.unpack().unwrap());
            let hubs: Vec<_> = controllers()[0]
                .children()
                .iter()
                .map(|h| h.runs())
                .collect();
            println!("{how_far}: {:?}, hubs {hubs:?}", driver::state());
            assert_eq!(driver::state(), then, "{how_far}");
            assert!(driver::is_ours(), "{how_far}");
            assert_eq!(driver::install(&shipped()).unwrap(), works, "{how_far}");
            assert!(!folder.0.exists(), "{how_far}");
            let left = (controllers().len(), filters().unwrap().len());
            assert_eq!(left, (1, 1), "{how_far}");
            assert_eq!(driver::remove().unwrap(), State::No, "{how_far}");
            assert!(!driver::is_ours(), "{how_far}");
            assert_eq!(package().unwrap(), None, "{how_far}");
        }
    }

    /// So does a removal, also after another setup: what HushMic brought
    /// goes, the driver's package too.
    #[test]
    #[ignore = "installs and removes the driver"]
    fn a_removal_that_was_cut_short_is_finished() {
        let works = State::Yes(layout::RELEASE.into());
        for again in [false, true] {
            assert_eq!(driver::install(&shipped()).unwrap(), works);
            without_controllers();
            assert!(driver::is_ours() && package().unwrap().is_some());
            if again {
                assert_eq!(driver::install(&shipped()).unwrap(), works);
            }
            assert_eq!(driver::remove().unwrap(), State::No);
            assert!(!driver::is_ours());
            assert_eq!(package().unwrap(), None);
        }
    }

    /// A program that has the device itself open keeps the filter in use
    /// when the device goes. That hinders neither the next setup nor the
    /// next removal.
    #[test]
    #[ignore = "installs and removes the driver"]
    fn a_program_that_does_not_let_go_hinders_nothing() {
        let works = State::Yes(layout::RELEASE.into());
        assert_eq!(driver::install(&shipped()).unwrap(), works);
        let mic = microphone().unwrap();
        // GUID_DEVINTERFACE_USB_DEVICE
        let path = format!(
            r"\\?\{}#{{a5dcbf10-6530-11d2-901f-00c04fb951ed}}",
            mic.instance.replace('\\', "#")
        );
        let held = File::options().read(true).write(true).open(path).unwrap();
        for _ in 0..2 {
            assert_eq!(driver::remove().unwrap(), State::Restart);
            assert!(driver::is_ours());
            assert_eq!(driver::install(&shipped()).unwrap(), works);
            assert!(microphone().unwrap().alive());
        }
        assert!(!mic.alive());
        drop((mic, held));
        assert_eq!(driver::remove().unwrap(), State::No);
        assert!(!driver::is_ours());
    }

    /// Nobody plugs in while the driver is taken away.
    #[test]
    #[ignore = "installs and removes the driver"]
    fn no_microphone_comes_during_a_setup() {
        let works = State::Yes(layout::RELEASE.into());
        assert_eq!(driver::install(&shipped()).unwrap(), works);
        let alone = Alone::new().unwrap();
        assert!(matches!(microphone(), Err(Error::NoDriver)));
        drop(alone);
        assert!(microphone().is_ok());
        assert_eq!(driver::remove().unwrap(), State::No);
    }

    /// Another program's controller that has no filter does not do for
    /// HushMic, which sets up its own beside it. That one goes on as it was,
    /// with everything that hangs on it, now and when HushMic's goes again.
    #[test]
    #[ignore = "installs and removes the driver"]
    fn another_programs_controller_stays_as_it_is() {
        let works = State::Yes(layout::RELEASE.into());
        let files = Files::check(&shipped()).unwrap();
        let theirs = Device::register(CONTROLLER).unwrap();
        let (data, is) = (&theirs.data, DEVPROP_TYPE_EMPTY);
        // SAFETY: a list with this device in it; deletes the record.
        unsafe { SetupDiSetDevicePropertyW(theirs.set, data, &RECORD, is, None, 0) }.unwrap();
        let node = theirs.node();
        give_driver(&node.id().unwrap(), &files.unpack().unwrap()).unwrap();
        until(START, || node.children().first().copied()).expect("a hub");
        assert_eq!((is_ours(&node), filter_of(node)), (false, Filter::No));
        assert_eq!(driver::state(), State::No);

        let paths = super::super::host::controllers_of(&node.id().unwrap());
        let host = Host::open(&paths[0]).unwrap();
        let (serving, row) = another_device(&host);
        let still = || {
            assert!(!serving.seen.over.load(Relaxed), "its device went");
            assert!(host.rows().unwrap().contains(&row));
            assert_eq!((node.runs(), filter_of(node)), (Ok(()), Filter::No));
        };
        still();
        assert_eq!(driver::install(&shipped()).unwrap(), works);
        assert_eq!(controllers().len(), 2);
        still();
        // Nothing left to do for a second setup.
        assert_eq!(driver::install(&shipped()).unwrap(), works);
        assert_eq!(controllers().len(), 2);
        // HushMic's microphone comes to HushMic's controller.
        assert!(is_ours(&controllers_with_filter()[0]));
        // The package was there before.
        assert!(!package_is_ours());
        assert_eq!(driver::remove().unwrap(), State::No);
        assert_eq!(controllers(), [node]);
        still();
        assert!(package().unwrap().is_some());

        // As `vacate` says: first the device, all of it, then the controller.
        host.plug_out(&row).unwrap();
        let hub = node.children()[0];
        until(GONE, || hub.children().is_empty().then_some(())).expect("it goes");
        drop((serving, host));
        theirs.uninstall().unwrap();
        forget_package();
    }

    fn forget_package() {
        let inf = wide(&package().unwrap().unwrap());
        // SAFETY: a text with its end.
        let r = unsafe { SetupUninstallOEMInfW(PCWSTR(inf.as_ptr()), SUOI_FORCEDELETE, None) };
        r.unwrap();
    }

    fn controllers_with_filter() -> Vec<Node> {
        let runs = |n: &Node| filter_of(*n) == Filter::Runs;
        controllers().into_iter().filter(runs).collect()
    }
}
