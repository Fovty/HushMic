// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! VB-Audio's own package of VB-CABLE, as HushMic knows it: `VBCABLE_Driver_Pack46.zip`
//! (SHA-256 `bc44e8974191a5a2427d6c979e2dab08dbb09925f3f435dfa2f0ba3e45b6eb90`),
//! unpacked, with the driver 3.5.2.0.

/// The setup program in it.
pub const SETUP: &str = "VBCABLE_Setup_x64.exe";

/// What runs on a computer of today, and by whom it is signed: the setup,
/// the driver and its catalog. The others are for Windows 8.1 and older.
pub const SIGNED: [(&str, &str); 3] = [
    (SETUP, "BUREL VINCENT Entrepreneur individuel"),
    (
        "vbaudio_cable64_win10.sys",
        "BUREL VINCENT Entrepreneur individuel",
    ),
    (
        "vbaudio_cable64_win10.cat",
        "Microsoft Windows Hardware Compatibility Publisher",
    ),
];

/// Its files, as `sha256sum *` prints them.
const FILES: &str = "\
934865449455103c1c5997d8220acd160c3891f8a870f8e745b743d12681ac42  pin_in.ico
e8728a811e1f1af7d2ba31f77e47d449d5bba091e3e89a0df325ac7a3e67652c  pin_out.ico
f865f3e78e37006d48e56c93f51eff4ca79acda9969854400d79bfa3db38a8d5  readme.txt
70f88e34c857c999367eb5b0303e23f5676b15a79ed4054f374749232baa0e3a  vbaudio_cable64_2003.cat
5a726f3f1616f587c9f118bf337fd359df3f7cb9fc967a14229d59a31f2a9720  vbaudio_cable64_2003.sys
cc17731e91f2f071e4a108bba34a2b8dcb69ea5975f4b9c39fcbc670e5cf15fb  vbaudio_cable64_vista.cat
703572fa9e8aa1616e6b2abd36b91a4718de77eadc02ae05ed2c8f304d058afc  vbaudio_cable64_vista.sys
5d24c17858b49ad83bb856c66c24c5c2aecdb89cbaae2f8179c15d351124fa9f  vbaudio_cable64_win10.cat
7ebcbbe7004d185f7b29613cd27fdc2dd71c1712224b767a74d2f66bdc33a7ef  vbaudio_cable64_win10.sys
800b541f06bba3925ba058e7cc7ca837cfd4d845e073309eb2a9d36a2626403a  vbaudio_cable64_win7.cat
c7f3be383c81ab9aa642479f95872e40e19a4cfd72d4c8d7de80abc11b713e21  vbaudio_cable64_win7.sys
85c217af826c2e1d478b52afc7c2248889c8478030d44e8134bd4c23b8915216  vbaudio_cable64arm_win10.sys
23a10e3bcd6ffe0de6d3d67830be4c447724b3299e13e954dd6bd2257cf55da1  vbaudio_cable_2003.cat
9650e20c38429d4680a7e603ecbe6601914ec4c94f8473112f21515bf53b84cf  vbaudio_cable_2003.sys
810b30193a400b1559302c23f81ef8aaadf038b3caf3aff9bf200b59688a2def  vbaudio_cable_vista.cat
8b02c26313b75ceb8fb9bd16b6b167cf70d7f3bc977dfc1986c0859f8c72b49f  vbaudio_cable_vista.sys
1c38afacf115818c925bc26faf216e3563e85bbc4d6d793e5f76f2aa670d08e7  vbaudio_cable_win7.cat
d047e3ee66e3ee023e598232ea22aa28dbb39adeabe818adfb2a72ab738df0b9  vbaudio_cable_win7.sys
51434ebbda13caf3c7617ef3035126baacca3e523feaf6828b398d52503d70d2  vbaudio_cable_xp.cat
9f9bc80a96cc94c761887749e51d9b4fb7ee6741ce624b8b2f9f85cd2e3fb02e  vbaudio_cable_xp.sys
057d0965a633924acbb6bf6f74f3920e7abc65920f56976bb1d8d1e9fb8c43a1  VBCABLE_ControlPanel.exe
01ffc86b623ff3c75a883aa900c0215a89482988e1c8e55988fc0a9fb513dbed  VBCABLE_Setup.exe
734c35dfa6d98f48782a451633ceb471166ec70d60482fd89a1123d0ee3c4f41  VBCABLE_Setup_x64.exe
73aa40eef245da221c6fc6ea3299983421c9a9051df8da7414652304f01bb835  vbMmeCable64_2003.inf
340feb0ce66ffb7922595a763bf23d2fec07bed9e50b6cb6327e559174c515d4  vbMmeCable64_vista.inf
cecf9181b6c85842d707330efc594824a749a1d9e01db46eba0e60e72f0a66ee  vbMmeCable64_win10.inf
da35387ccfe813f5c553bb7e0caf4e67adbb4429e742c2bd3c2014f80e6ec516  vbMmeCable64_win7.inf
64b67f80535d92a1a8625b4c9b9f7302ed959cb375947ca993b8cbaf205d3569  vbMmeCable_2003.inf
50761a7e817b3a5e96a4eb8e3d31fbc249b0601343dcb732dd3cbe0b0a70f232  vbMmeCable_vista.inf
5664f33116c1021f4280cfde1c571554fbb70b5480bd58a4fd53b281cd4f515c  vbMmeCable_win7.inf
58d9737fa732c11c8cc52839a3f61ecf2cb2a98a7dfffe423e3e591de7f56d46  vbMmeCable_xp.inf
";

/// Name and SHA-256 of each.
fn files() -> impl Iterator<Item = (&'static str, &'static str)> {
    let halves = FILES.lines().filter_map(|l| l.split_once("  "));
    halves.map(|(hash, name)| (name, hash))
}

/// Why a folder is not that package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wrong {
    Missing(&'static str),
    /// Another version, or somebody changed it.
    Changed(String),
    /// Nothing of VB-Audio's. A program loads libraries from its own folder
    /// first, and this one runs with administrator rights.
    Unknown(String),
}

impl std::fmt::Display for Wrong {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Wrong::Missing(name) => write!(f, "{name} is missing"),
            Wrong::Changed(name) => write!(f, "{name} is not the file VB-Audio published"),
            Wrong::Unknown(name) => write!(f, "{name} does not belong there"),
        }
    }
}

/// Whether a folder with these files (names and SHA-256) is the package: all
/// of it, unchanged, and nothing else.
pub fn check(found: &[(String, String)]) -> Result<(), Wrong> {
    for (name, hash) in found {
        match files().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
            None => return Err(Wrong::Unknown(name.clone())),
            Some((_, known)) if known != hash => return Err(Wrong::Changed(name.clone())),
            Some(_) => {}
        }
    }
    let there = |name: &str| found.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
    match files().find(|(name, _)| !there(name)) {
        Some((name, _)) => Err(Wrong::Missing(name)),
        None => Ok(()),
    }
}

/// Whether that is the content of the package's file of that name.
pub fn is(name: &str, hash: &str) -> bool {
    files().any(|f| f == (name, hash))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole() -> Vec<(String, String)> {
        files().map(|(n, h)| (n.into(), h.into())).collect()
    }

    #[test]
    fn only_the_whole_unchanged_package_will_do() {
        assert_eq!(check(&whole()), Ok(()));
        let mut upper = whole();
        upper[3].0 = upper[3].0.to_uppercase();
        assert_eq!(check(&upper), Ok(()), "Windows does not tell them apart");

        for (i, (name, _)) in files().enumerate() {
            let mut some = whole();
            some.remove(i);
            assert_eq!(check(&some), Err(Wrong::Missing(name)));
            some.push((name.into(), "00".repeat(32)));
            assert_eq!(check(&some), Err(Wrong::Changed(name.into())));
        }
        for extra in ["newdev.dll", "VBCABLE_Setup_x64.exe.local"] {
            let mut more = whole();
            more.push((extra.into(), whole()[0].1.clone()));
            assert_eq!(check(&more), Err(Wrong::Unknown(extra.into())));
        }
        assert!(matches!(check(&[]), Err(Wrong::Missing(_))));
    }

    #[test]
    fn the_list_is_well_formed() {
        let digits = |h: &str| h.bytes().all(|b| b"0123456789abcdef".contains(&b));
        for (i, (name, hash)) in files().enumerate() {
            assert!(hash.len() == 64 && digits(hash), "{name}");
            assert!(
                !files().take(i).any(|(n, _)| n.eq_ignore_ascii_case(name)),
                "{name}"
            );
        }
        assert_eq!(files().count(), 31);
        for (name, by) in SIGNED {
            assert!(files().any(|(n, _)| n == name) && !by.is_empty());
        }
        let (name, hash) = files().last().unwrap();
        assert!(is(name, hash) && !is(SETUP, hash) && !is("", hash));
    }
}
