// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What is in a program file, and who signed it.

use super::com::{from_wide, wide, At};
use super::Error;
use std::fs::File;
use std::io::{self, Read, Seek};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use windows::core::{HRESULT, PCWSTR};
use windows::Win32::Foundation::{
    CERT_E_CHAINING, CERT_E_EXPIRED, CERT_E_UNTRUSTEDROOT, HANDLE, HWND,
};
use windows::Win32::Security::Cryptography::{
    BCryptHash, CertGetNameStringW, BCRYPT_SHA256_ALG_HANDLE, CERT_NAME_SIMPLE_DISPLAY_TYPE,
};
use windows::Win32::Security::WinTrust::*;
use windows::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};

/// A file that stays as it is for as long as this lives: nobody can write
/// to it, put another in its place or take it away.
#[derive(Debug)]
pub struct Held {
    path: PathBuf,
    file: File,
}

/// Who signed a file, by the name in the certificate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signed {
    pub by: String,
    /// Windows knows the authorities behind the certificate and behind the
    /// date (without which an old certificate is an expired one). It has
    /// only the most common ones from the start and fetches others when it
    /// needs them; that is not waited for here, as HushMic does not go
    /// online.
    pub known: bool,
}

impl Held {
    /// (A link is not followed: it could lead somewhere else a moment later.)
    pub fn open(path: &Path) -> io::Result<Held> {
        let file = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)?;
        let path = path.to_path_buf();
        Ok(Held { path, file })
    }

    /// In lower-case digits.
    pub fn sha256(&mut self) -> io::Result<String> {
        let mut all = Vec::new();
        self.file.rewind()?;
        self.file.read_to_end(&mut all)?;
        let mut hash = [0; 32];
        // SAFETY: a constant for the algorithm, and an output of its length.
        let r = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, &all, &mut hash) };
        r.ok().map_err(io::Error::other)?;
        Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
    }

    /// Who signed it. Err: nobody, the file was changed after that, or
    /// Windows does not trust the signature.
    pub fn signed(&self) -> Result<Signed, Error> {
        let path = wide(&self.path);
        let mut file = WINTRUST_FILE_INFO {
            cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: PCWSTR(path.as_ptr()),
            hFile: HANDLE(self.file.as_raw_handle()),
            ..Default::default()
        };
        let mut ask = WINTRUST_DATA {
            cbStruct: size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_NONE,
            dwUnionChoice: WTD_CHOICE_FILE,
            Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
            dwStateAction: WTD_STATEACTION_VERIFY,
            dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
            ..Default::default()
        };
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let nobody = HWND::default();
        // SAFETY: structures that say their sizes and live longer than the
        // calls; the second frees what the first left in `ask`.
        let (answer, by) = unsafe {
            let r = WinVerifyTrust(nobody, &mut action, (&raw mut ask).cast());
            let by = signer(&ask);
            ask.dwStateAction = WTD_STATEACTION_CLOSE;
            WinVerifyTrust(nobody, &mut action, (&raw mut ask).cast());
            (HRESULT(r), by)
        };
        let known = match answer {
            CERT_E_UNTRUSTEDROOT | CERT_E_CHAINING | CERT_E_EXPIRED => false,
            r => r.ok().map(|()| true).at("WinVerifyTrust")?,
        };
        let by = by.ok_or(Error {
            call: "WTHelperGetProvCertFromChain",
            code: 0,
        })?;
        Ok(Signed { by, known })
    }
}

/// The name in the certificate the file was signed with.
///
/// # Safety
///
/// `asked` has gone through `WTD_STATEACTION_VERIFY`, and not yet through
/// `WTD_STATEACTION_CLOSE`.
unsafe fn signer(asked: &WINTRUST_DATA) -> Option<String> {
    // SAFETY: each pointer comes from the call before, and each may be none.
    unsafe {
        let found = WTHelperProvDataFromStateData(asked.hWVTStateData);
        if found.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(found, 0, false, 0);
        if signer.is_null() {
            return None;
        }
        let first = WTHelperGetProvCertFromChain(signer, 0);
        if first.is_null() || (*first).pCert.is_null() {
            return None;
        }
        let mut name = [0; 256];
        let kind = CERT_NAME_SIMPLE_DISPLAY_TYPE;
        CertGetNameStringW((*first).pCert, kind, 0, None, Some(&mut name));
        Some(from_wide(&name)).filter(|n| !n.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{TRUST_E_BAD_DIGEST, TRUST_E_NOSIGNATURE};

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hushmic-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_held_file_stays_as_it_is() {
        let dir = folder("held");
        let (path, other) = (dir.join("a.txt"), dir.join("b.txt"));
        std::fs::write(&path, "abc").unwrap();
        std::fs::write(&other, "abd").unwrap();
        let mut held = Held::open(&path).unwrap();
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(held.sha256().unwrap(), abc);
        assert!(std::fs::write(&path, "abd").is_err());
        assert!(std::fs::remove_file(&path).is_err());
        assert!(std::fs::rename(&other, &path).is_err());
        assert!(std::fs::rename(&dir, dir.with_extension("x")).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"abc", "others can read it");
        assert_eq!(held.sha256().unwrap(), abc);
        drop(held);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Programs of Windows that carry their signature in themselves.
    #[test]
    fn signatures_are_read() {
        let windows = std::env::var_os("SystemRoot").unwrap();
        let explorer = Path::new(&windows).join("explorer.exe");
        let signed = Held::open(&explorer).unwrap().signed().unwrap();
        let by = "Microsoft Windows".to_string();
        assert_eq!(signed, Signed { by, known: true });

        let me = std::env::current_exe().unwrap();
        let unsigned = Held::open(&me).unwrap().signed().unwrap_err();
        assert_eq!(unsigned.code, TRUST_E_NOSIGNATURE.0);

        let dir = folder("signed");
        let changed = dir.join("changed.exe");
        let mut bytes = std::fs::read(&explorer).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 1;
        std::fs::write(&changed, bytes).unwrap();
        let bad = Held::open(&changed).unwrap().signed().unwrap_err();
        assert_eq!(bad.code, TRUST_E_BAD_DIGEST.0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
