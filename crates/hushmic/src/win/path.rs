// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The user's own PATH, as the text it is: HushMic's folder goes in behind
//! all others, and taking it out gives back exactly what was there.

/// What to do with the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Leave,
    Write(String),
    /// There was none before.
    Delete,
}

/// Put `folder` into `path` (None: the user has none).
pub fn add(path: Option<&str>, folder: &str) -> Step {
    match path {
        None => Step::Write(folder.into()),
        Some(p) if p.split(';').any(|entry| same(entry, folder)) => Step::Leave,
        // Said like this so that `take_out` leaves what it was: also an
        // empty one, and one that ends with a semicolon.
        Some(p) if p.ends_with(';') => Step::Write(format!("{p}{folder};")),
        Some(p) => Step::Write(format!("{p};{folder}")),
    }
}

/// Take `folder` out of `path`, whatever came into it since.
pub fn take_out(path: Option<&str>, folder: &str) -> Step {
    let path = path.unwrap_or_default();
    let mut start = 0;
    for entry in path.split(';') {
        let end = start + entry.len();
        if same(entry, folder) {
            let (before, after) = (&path[..start], &path[end..]);
            return match (before.strip_suffix(';'), after.strip_prefix(';')) {
                (Some(before), _) => Step::Write(format!("{before}{after}")),
                (None, Some(after)) => Step::Write(after.into()),
                (None, None) => Step::Delete,
            };
        }
        start = end + 1;
    }
    Step::Leave
}

/// Whether an entry is `folder`: people write them in quotes and with a
/// backslash at the end.
fn same(entry: &str, folder: &str) -> bool {
    let plain = |s: &str| {
        s.trim()
            .trim_matches('"')
            .trim_end_matches('\\')
            .to_lowercase()
    };
    plain(entry) == plain(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OURS: &str = r"C:\Users\Jörg Müller\AppData\Local\Programs\HushMic";
    const CARGO: &str = r"C:\Users\Jörg Müller\.cargo\bin";

    #[test]
    fn what_was_there_comes_back_exactly() {
        for before in [
            None,
            Some(String::new()),
            Some(";".into()),
            Some(CARGO.into()),
            Some(format!("{CARGO};")),
            Some(format!("{CARGO};;%USERPROFILE%\\bin")),
            Some(format!(" {CARGO} ;\"C:\\a b\\\";;")),
        ] {
            let before = before.as_deref();
            let Step::Write(with) = add(before, OURS) else {
                panic!("{before:?}: not added");
            };
            assert!(with.split(';').any(|e| e == OURS), "{with}");
            assert_eq!(add(Some(&with), OURS), Step::Leave, "once is enough");
            let back = match take_out(Some(&with), OURS) {
                Step::Write(p) => Some(p),
                Step::Delete => None,
                Step::Leave => panic!("{with}: not taken out"),
            };
            assert_eq!(back.as_deref(), before);
        }
    }

    #[test]
    fn what_others_added_since_stays() {
        let out = |p: &str| match take_out(Some(p), OURS) {
            Step::Write(p) => p,
            other => panic!("{p}: {other:?}"),
        };
        assert_eq!(
            out(&format!("{CARGO};{OURS};D:\\x")),
            format!("{CARGO};D:\\x")
        );
        assert_eq!(out(&format!("{OURS};D:\\x")), "D:\\x");
        assert_eq!(out(&format!("{OURS};")), "");
        assert_eq!(out(&format!("D:\\x;{OURS}")), "D:\\x");
        // written another way
        let shouted = OURS.to_uppercase();
        assert_eq!(out(&format!("{CARGO};\"{shouted}\\\"")), CARGO);
    }

    #[test]
    fn where_it_is_not_nothing_happens() {
        for path in ["", CARGO, r"C:\HushMic;D:\Programs\HushMic", ";;"] {
            assert_eq!(take_out(Some(path), OURS), Step::Leave, "{path}");
        }
        assert_eq!(take_out(None, OURS), Step::Leave);
        // somebody put it there by hand, in quotes
        let quoted = format!("{CARGO};\"{OURS}\\\"");
        assert_eq!(add(Some(&quoted), OURS), Step::Leave);
    }
}
