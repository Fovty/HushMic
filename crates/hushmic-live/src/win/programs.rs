// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The programs behind sound sessions, by the names people know.

use super::com::{from_wide, wide, At};
use super::{services, Error};
use crate::programs::{file_name, file_of_session, who, Process, Who};
use std::collections::HashMap;
use std::ffi::c_void;
use windows::core::{Owned, HSTRING, PCWSTR, PWSTR};
use windows::ApplicationModel::AppInfo;
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_SUCCESS, FILETIME, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};

/// Asks once for each process: reading a program's name takes some
/// milliseconds, and the sessions are looked at all the time.
#[derive(Default)]
pub struct Programs(HashMap<u32, Known>);

struct Known {
    /// As long as it is open, Windows does not give its number to another
    /// process. None: this one lets nobody look at it.
    process: Option<Owned<HANDLE>>,
    /// The session it was asked for.
    session: String,
    who: Who,
}

impl Programs {
    /// Who has the session with that identifier. None: the process has
    /// ended, and Windows has not cleared up yet.
    pub fn who(&mut self, pid: u32, session: &str) -> Option<Who> {
        if let Some(k) = self.0.get(&pid) {
            match &k.process {
                Some(p) if ended(p) => return None,
                None if k.session != session => {}
                _ => return Some(k.who.clone()),
            }
        }
        let process = match open(pid) {
            Ok(p) if ended(&p) => return None,
            Ok(p) => Some(p),
            // 0: Windows does not say who it is. Somebody it is.
            Err(e) if pid == 0 || e.code == ERROR_ACCESS_DENIED.to_hresult().0 => None,
            Err(_) => return None,
        };
        let all = Snapshot::take();
        let known = file_of_session(session);
        let who = who(all.process(pid, process.as_ref(), known), |pid| {
            let process = open(pid).ok();
            let there = process.as_ref().map_or(all.has(pid), |p| !ended(p));
            there.then(|| all.process(pid, process.as_ref(), None))
        });
        let known = Known {
            process,
            session: session.to_string(),
            who: who.clone(),
        };
        self.0.insert(pid, known);
        Some(who)
    }

    /// Forgets all others.
    pub fn keep(&mut self, pids: &[u32]) {
        self.0.retain(|pid, _| pids.contains(pid));
    }
}

fn open(pid: u32) -> Result<Owned<HANDLE>, Error> {
    let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    // SAFETY: a plain call; the handle is ours.
    unsafe { OpenProcess(rights, false, pid).map(|h| Owned::new(h)) }.at("OpenProcess")
}

fn ended(process: &Owned<HANDLE>) -> bool {
    // SAFETY: a live handle. It is set when the process ends.
    unsafe { WaitForSingleObject(**process, 0) == WAIT_OBJECT_0 }
}

/// The processes of this moment: who started whom, and the names of their
/// files. Anybody may read that, of every process.
struct Snapshot(HashMap<u32, (u32, String)>);

impl Snapshot {
    /// Empty when Windows refuses.
    fn take() -> Snapshot {
        let mut all = HashMap::new();
        // SAFETY: a plain call; the handle is ours.
        let list =
            unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map(|h| Owned::new(h)) };
        if let Ok(list) = list {
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            // SAFETY: a live handle, and an entry that says its size.
            let mut next = unsafe { Process32FirstW(*list, &mut entry) };
            while next.is_ok() {
                let file = from_wide(&entry.szExeFile);
                all.insert(entry.th32ProcessID, (entry.th32ParentProcessID, file));
                // SAFETY: as above.
                next = unsafe { Process32NextW(*list, &mut entry) };
            }
        }
        // No process, but the time nothing runs.
        all.remove(&0);
        Snapshot(all)
    }

    fn has(&self, pid: u32) -> bool {
        self.0.contains_key(&pid)
    }

    /// Everything there is to know about it. `process` is it, where it may
    /// be asked; `known` its program file by the path drivers use, where
    /// that is known.
    fn process(&self, pid: u32, process: Option<&Owned<HANDLE>>, known: Option<&str>) -> Process {
        let (parent, file) = self.0.get(&pid).cloned().unwrap_or_default();
        let path = process.and_then(path);
        // The way to such a path for everybody else.
        let path = path.or_else(|| Some(format!("\\\\?\\GLOBALROOT{}", known?)));
        let file = path
            .as_deref()
            .map_or(file, |path| file_name(path).to_string());
        let [description, product] = path.as_deref().map(says).unwrap_or_default();
        Process {
            pid,
            parent,
            since: process.map(since).unwrap_or(0),
            app: process.and_then(app),
            description,
            product,
            service: file
                .eq_ignore_ascii_case("svchost.exe")
                .then(|| services::of_process(pid))
                .flatten(),
            file,
        }
    }
}

/// The program file, with its whole path.
fn path(process: &Owned<HANDLE>) -> Option<String> {
    // The longest path Windows has.
    let mut path = vec![0u16; 32768];
    let mut len = path.len() as u32;
    let to = PWSTR(path.as_mut_ptr());
    // SAFETY: a live handle, and a buffer of the length given.
    unsafe { QueryFullProcessImageNameW(**process, PROCESS_NAME_WIN32, to, &mut len) }.ok()?;
    Some(from_wide(&path))
}

fn since(process: &Owned<HANDLE>) -> u64 {
    let mut times = [FILETIME::default(); 4];
    let [made, exit, kernel, user] = &mut times;
    // SAFETY: a live handle and four output times.
    match unsafe { GetProcessTimes(**process, made, exit, kernel, user) } {
        Ok(()) => u64::from(made.dwHighDateTime) << 32 | u64::from(made.dwLowDateTime),
        Err(_) => 0,
    }
}

/// The name in the Start menu of a program that was installed as a package.
/// All its processes carry the package's identity.
fn app(process: &Owned<HANDLE>) -> Option<String> {
    // APPLICATION_USER_MODEL_ID_MAX_LENGTH is 130.
    let mut id = [0u16; 256];
    let mut len = id.len() as u32;
    let to = PWSTR(id.as_mut_ptr());
    // SAFETY: a live handle, and a buffer of the length given.
    let r = unsafe { GetApplicationUserModelId(**process, &mut len, Some(to)) };
    if r != ERROR_SUCCESS {
        return None;
    }
    let app = AppInfo::GetFromAppUserModelId(&HSTRING::from(from_wide(&id))).ok()?;
    let name = app.DisplayInfo().ok()?.DisplayName().ok()?.to_string();
    (!name.is_empty()).then_some(name)
}

/// What a program file says it is: its description and its product.
fn says(path: &str) -> [Option<String>; 2] {
    let path = wide(path);
    let path = PCWSTR(path.as_ptr());
    // SAFETY: a NUL-terminated path.
    let len = unsafe { GetFileVersionInfoSizeW(path, None) };
    // Whole numbers, which must lie as such.
    let mut info = vec![0u32; (len as usize).div_ceil(4)];
    // SAFETY: a buffer of the length given.
    let read = unsafe { GetFileVersionInfoW(path, None, len, info.as_mut_ptr().cast()) };
    if len == 0 || read.is_err() {
        return [None, None];
    }
    // The texts are kept for each language the file knows; Windows has
    // chosen the file for the user's.
    let known = query(&info, "\\VarFileInfo\\Translation").unwrap_or_default();
    let (known, _) = known.as_chunks::<2>();
    let usual = [[0x0409, 0x04b0], [0x0409, 0x04e4], [0, 0x04b0]];
    ["FileDescription", "ProductName"].map(|what| {
        known.iter().chain(&usual).find_map(|[language, table]| {
            let at = format!("\\StringFileInfo\\{language:04x}{table:04x}\\{what}");
            let text = from_wide(query(&info, &at)?);
            (!text.trim().is_empty()).then_some(text)
        })
    })
}

/// A part of a file's version information: 16-bit units in both cases asked
/// for here.
fn query<'a>(info: &'a [u32], at: &str) -> Option<&'a [u16]> {
    let at_ = wide(at);
    let (mut p, mut len) = (std::ptr::null_mut::<c_void>(), 0);
    // SAFETY: a whole block of version information, a NUL-terminated name,
    // and two outputs.
    let there =
        unsafe { VerQueryValueW(info.as_ptr().cast(), PCWSTR(at_.as_ptr()), &mut p, &mut len) };
    if !there.as_bool() || p.is_null() {
        return None;
    }
    // Texts are counted in units, the languages in bytes.
    let units = if at.starts_with("\\String") {
        len
    } else {
        len / 2
    } as usize;
    // SAFETY: the pointer and the length lie inside the block.
    Some(unsafe { std::slice::from_raw_parts(p.cast(), units) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::User;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use windows::Win32::Security::{
        AdjustTokenPrivileges, ImpersonateSelf, InitializeAcl, InitializeSecurityDescriptor,
        LookupPrivilegeValueW, SecurityImpersonation, SetKernelObjectSecurity,
        SetSecurityDescriptorDacl, ACL, ACL_REVISION, DACL_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR, SECURITY_DESCRIPTOR, SE_DEBUG_NAME, TOKEN_ADJUST_PRIVILEGES,
        TOKEN_PRIVILEGES,
    };
    use windows::Win32::System::Threading::{GetCurrentThread, OpenThreadToken, CREATE_NO_WINDOW};

    /// A program every Windows has.
    fn ping() -> Child {
        Command::new("ping.exe")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .unwrap()
    }

    #[test]
    fn processes_are_named() {
        let mut child = ping();
        let pid = child.id();
        let mut programs = Programs::default();
        let who = programs.who(pid, "");
        let Some(Who::Other(user)) = who.clone() else {
            panic!("{who:?}");
        };
        assert_eq!((user.pid, &*user.id), (pid, "ping"));
        assert!(
            user.name.is_some_and(|n| n.len() > 3),
            "TCP/IP Ping Command"
        );
        assert_eq!(programs.who(pid, ""), who);
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(programs.who(pid, ""), None, "it has ended");
        programs.keep(&[]);
        assert_eq!(programs.who(pid, ""), None);
    }

    #[test]
    fn somebody_unknown_is_somebody() {
        let who = |session| Programs::default().who(0, session);
        let user = |id: &str| User {
            id: id.into(),
            ..Default::default()
        };
        assert_eq!(who(""), Some(Who::Other(user(""))));
        let session = "{0}|\\Device\\x\\Some.exe%b{0}|1%b0";
        assert_eq!(who(session), Some(Who::Other(user("some"))));
    }

    /// All of them run in one program file, and let only administrators look
    /// at them.
    #[test]
    fn services_are_named() {
        let all = Snapshot::take();
        let services = all.0.iter().filter(|(_, (_, f))| f == "svchost.exe");
        let session = "{0.0.1.00000000}.{df47}|\\Device\\x\\svchost.exe%b{0}|0%b1";
        let mut programs = Programs::default();
        let named = services.filter(|(pid, _)| match programs.who(**pid, session) {
            Some(Who::Other(User { id, name, .. })) if id != "svchost" => {
                // Such a number is another one after every start.
                let number = |s: &str| {
                    let end = s.rsplit_once('_').map(|(_, end)| end);
                    end.is_some_and(|n| u32::from_str_radix(n, 16).is_ok())
                };
                let name = name.unwrap();
                assert!(!number(&id) && !number(&name), "{id}, {name}");
                true
            }
            // It has just ended, or its service has.
            _ => false,
        });
        assert!(named.count() > 0);
    }

    /// As one that was started as administrator does.
    #[test]
    fn a_program_that_lets_nobody_look_is_somebody() {
        let mut child = ping();
        let pid = child.id();
        // A list of who may do what, and nobody is on it.
        let (mut list, mut lock) = (ACL::default(), SECURITY_DESCRIPTOR::default());
        let to = PSECURITY_DESCRIPTOR((&raw mut lock).cast());
        // An administrator may have the right to open every process all the
        // same (over ssh it is so): this thread gives it up.
        let mut rights = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            ..Default::default()
        };
        let mut token = HANDLE::default();
        // SAFETY: values that live through the calls, and live handles.
        unsafe {
            InitializeAcl(&mut list, size_of::<ACL>() as u32, ACL_REVISION).unwrap();
            InitializeSecurityDescriptor(to, 1).unwrap();
            SetSecurityDescriptorDacl(to, true, Some(&list), false).unwrap();
            let process = HANDLE(child.as_raw_handle());
            SetKernelObjectSecurity(process, DACL_SECURITY_INFORMATION, to).unwrap();
            let debug = &mut rights.Privileges[0].Luid;
            LookupPrivilegeValueW(None, SE_DEBUG_NAME, debug).unwrap();
            ImpersonateSelf(SecurityImpersonation).unwrap();
            OpenThreadToken(
                GetCurrentThread(),
                TOKEN_ADJUST_PRIVILEGES,
                true,
                &mut token,
            )
            .unwrap();
            let token = Owned::new(token);
            AdjustTokenPrivileges(*token, false, Some(&rights), 0, None, None).unwrap();
        }
        let refused = ERROR_ACCESS_DENIED.to_hresult().0;
        assert_eq!(open(pid).unwrap_err().code, refused);
        let who = Programs::default().who(pid, "");
        child.kill().unwrap();
        let Some(Who::Other(user)) = who else {
            panic!("{who:?}");
        };
        assert_eq!((user.pid, &*user.id), (pid, "ping"));
    }

    /// Those that run just now, if any does.
    #[test]
    fn a_packaged_program_has_the_name_of_the_start_menu() {
        for (pid, (_, file)) in Snapshot::take().0 {
            let name = open(pid).ok().and_then(|p| app(&p));
            let who = Programs::default().who(pid, "");
            // (A helper goes by the program it works for.)
            if let (Some(name), Some(Who::Other(user))) = (name, who) {
                if user.pid == pid {
                    assert_eq!(user.name.as_deref(), Some(name.trim()), "{file}");
                }
            }
        }
    }

    #[test]
    fn this_process_is_no_hushmic_by_itself() {
        let me = Programs::default().who(std::process::id(), "").unwrap();
        assert!(matches!(me, Who::Other(User { id, .. }) if id.starts_with("hushmic_live")));
    }
}
