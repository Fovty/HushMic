// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! "Clean a file": the offline path from a recording to its cleaned copy.
//! Decoding with exact timing ([`decode`], [`mp4`]), the conversion to and
//! from the engine's 48 kHz ([`resample`]), the engine ([`engine`]), the
//! cleaned sound on disk ([`cache`]) with the file's picture
//! ([`picture`]), the pass that fills both ([`pass`]),
//! every strength as a mix of it and the original ([`mix`]), playing it
//! ([`source`], [`player`]), saving it ([`save`], through [`ffmpeg`]
//! where there is one), and the process the daemon runs a pass in
//! ([`worker`]), one per file of the daemon's [`jobs`].

pub mod cache;
pub mod chooser;
pub mod cli;
pub mod decode;
pub mod docpath;
pub mod engine;
pub mod ffmpeg;
pub mod gather;
pub mod held;
pub mod jobs;
pub mod kinds;
pub mod mix;
pub mod mp4;
pub mod note;
pub mod pass;
pub mod picture;
#[cfg_attr(windows, path = "win/player.rs")]
pub mod player;
/// (for the tests of the other systems)
#[cfg(all(test, not(windows)))]
#[path = "win/player.rs"]
pub mod player_win;
pub mod probe;
pub mod resample;
#[cfg_attr(windows, path = "../win/reveal.rs")]
pub mod reveal;
pub mod save;
pub mod source;
pub mod worker;

use std::borrow::Cow;
use std::fmt::Display;
use std::path::Path;

/// `what` about the file at `path`, for the log. On Windows that is a file
/// of HushMic's own, and `--doctor` shows its end, for people to paste into
/// a report that everybody can read: there neither their files nor their
/// folders have names.
pub fn about(path: impl AsRef<Path>, what: impl Display) -> String {
    let (path, what) = (path.as_ref(), what.to_string());
    match cfg!(windows) {
        true => nameless(path, &what),
        false => format!("{}: {what}", path.display()),
    }
}

/// `text` for the log: on Windows without the paths in it ([`about`]).
pub fn for_the_log(text: &str) -> Cow<'_, str> {
    match cfg!(windows) {
        true => without_paths(text).into(),
        false => text.into(),
    }
}

/// "a .wav file: WHAT", without the paths in `what`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn nameless(path: &Path, what: &str) -> String {
    let kind = path.extension().map(|e| e.to_string_lossy().to_lowercase());
    // (The end of a name after a dot is not always a kind of file.)
    let kind = kind.filter(|k| k.len() < 6 && k.chars().all(|c| c.is_ascii_alphanumeric()));
    let kind = kind.map_or("a file".into(), |k| format!("a .{k} file"));
    format!("{kind}: {}", without_paths(what))
}

/// `text` with "…" for every path from a drive or a server on, up to the
/// first character that no name can have.
fn without_paths(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let starts = {
            let b = rest.as_bytes();
            let drive = b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
            let word = !out.ends_with(|c: char| c.is_alphanumeric());
            (word && drive && matches!(b[2], b'\\' | b'/')) || rest.starts_with(r"\\")
        };
        if !starts {
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        out.push('…');
        // `C:` itself has such a character, also in the middle: "C:\a to C:\b".
        let mut end = 0;
        for (i, c) in rest.char_indices() {
            let drive = c == ':' && rest[i + 1..].starts_with(['\\', '/']);
            if matches!(c, ':' | '*' | '"' | '<' | '>' | '|' | '\n') && !drive {
                break;
            }
            end = i + c.len_utf8();
        }
        rest = &rest[end..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_in_the_log_names_no_file() {
        let file = Path::new(r"C:\Users\me\Mrs Example\Interview Mrs Example.WAV");
        let line = |what: &str| nameless(file, what);
        assert_eq!(
            line("the format is not supported (x)"),
            "a .wav file: the format is not supported (x)"
        );
        // What the system, HushMic and ffmpeg say.
        for (what, said) in [
            (
                r"save: can't write to D:\Mrs Example (1)\cleaned",
                "save: can't write to …",
            ),
            (
                r"C:\Users\me\Mrs Example\Interview Mrs Example.WAV: Invalid data (os error 2)",
                "…: Invalid data (os error 2)",
            ),
            (
                r#"Error opening "\\server\Mrs Example\1.wav": denied"#,
                r#"Error opening "…": denied"#,
            ),
            (
                r"from C:\Mrs Example\1 to file:C:/Mrs Example/2: 5",
                "from …:…: 5",
            ),
            (
                r#"files add "C:\\Mrs Example's\\1.wav" now"#,
                r#"files add "…" now"#,
            ),
            ("tea: 3 of 5, at 10:30/x", "tea: 3 of 5, at 10:30/x"),
        ] {
            assert_eq!(line(what), format!("a .wav file: {said}"));
        }
        let kind = |name| nameless(Path::new(name), "x");
        assert_eq!(kind("Talk with Dr. Example"), "a file: x");
        assert_eq!(kind("Talk"), "a file: x");
        // Linux' journal is the user's own.
        let line = about("/home/me/a.wav", "gone");
        let linux = "/home/me/a.wav: gone";
        assert_eq!(
            line,
            if cfg!(windows) {
                "a .wav file: gone"
            } else {
                linux
            }
        );
    }
}
