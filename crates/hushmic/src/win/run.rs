// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What Windows starts at sign-in, as it stands in the registry: HushMic's
//! value under the Run key, and Windows' own switch for it (Settings › Apps
//! › Startup, Task Manager).

/// How this program came to the PC. Only an installed one keeps the value
/// by itself: one that somebody only tries, or a build, leaves it alone
/// until the user asks for it in HushMic's settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Installed,
    /// Unpacked somewhere: its models lie beside it.
    Portable,
    /// Run from where it was built.
    Tree,
}

/// What a start does about the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Leave,
    Write,
    Remove,
}

/// The value that starts `program`.
pub fn command(program: &str) -> String {
    format!("\"{program}\" --tray")
}

/// The program a value starts, if HushMic wrote it.
pub fn program(command: &str) -> Option<&str> {
    let (program, words) = command.trim().strip_prefix('"')?.split_once('"')?;
    (words.trim() == "--tray").then_some(program)
}

/// Windows does not tell paths apart by case.
pub fn same_path(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Whether `noted` is how Windows writes `program` down in its own lists:
/// the path, or one that begins with a known folder's number in braces
/// (`{F1B32785-…}\Programs\HushMic\hushmic.exe`).
pub fn is_noted_as(noted: &str, program: &str) -> bool {
    let rest = noted.strip_prefix('{').and_then(|n| n.split_once('}'));
    match rest {
        Some((_, rest)) => {
            rest.starts_with('\\') && program.to_lowercase().ends_with(&rest.to_lowercase())
        }
        None => same_path(noted, program),
    }
}

/// What this program (`me`) does at its start about the value there is, for
/// a user who wants HushMic to start at sign-in or not. `there`: whether a
/// program still exists.
pub fn at_start(
    wanted: bool,
    origin: Origin,
    value: Option<&str>,
    me: &str,
    there: impl Fn(&str) -> bool,
) -> Step {
    let starts = value.and_then(program);
    let starts_me = starts.is_some_and(|p| same_path(p, me));
    match (wanted, origin) {
        (true, Origin::Installed) if !starts_me => Step::Write,
        // Moved since the user asked for it: the value starts nothing.
        (true, Origin::Portable) if starts.is_some_and(|p| !there(p)) => Step::Write,
        (false, Origin::Installed) if value.is_some() => Step::Remove,
        (false, _) if starts_me => Step::Remove,
        _ => Step::Leave,
    }
}

/// Whether the user switched the program off in Windows, from the bytes
/// Windows keeps for it: a number whose lowest bit says so, and when that
/// was. Nothing is kept for a program nobody touched.
pub fn switched_off(kept: Option<&[u8]>) -> bool {
    kept.and_then(|b| b.first()).is_some_and(|b| b & 1 == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_writes_a_program_down_in_two_ways() {
        let local = "{F1B32785-6FBA-4FCF-9D55-7B8E7F157091}";
        assert!(is_noted_as(ME, ME));
        assert!(is_noted_as(&ME.to_uppercase(), ME));
        let rest = r"\Programs\HushMic\hushmic.exe";
        assert!(is_noted_as(&format!("{local}{rest}"), ME));
        for other in [
            "",
            "{",
            local,
            OTHER,
            r"{0}hushmic.exe",
            r"{0}\other\hushmic.exe",
        ] {
            assert!(!is_noted_as(other, ME), "{other}");
        }
    }

    const ME: &str = r"C:\Users\Jörg Müller\AppData\Local\Programs\HushMic\hushmic.exe";
    const OTHER: &str = r"E:\stick\hushmic.exe";

    fn step(wanted: bool, origin: Origin, value: Option<&str>, others_there: bool) -> Step {
        let value = value.map(command);
        at_start(wanted, origin, value.as_deref(), ME, |_| others_there)
    }

    #[test]
    fn the_value_starts_the_program_without_a_window() {
        let c = command(ME);
        assert_eq!(
            c,
            r#""C:\Users\Jörg Müller\AppData\Local\Programs\HushMic\hushmic.exe" --tray"#
        );
        assert_eq!(program(&c), Some(ME));
        for foreign in [
            "",
            r"C:\x.exe --tray",
            r#""C:\x.exe" --other"#,
            r#""C:\x.exe"#,
        ] {
            assert_eq!(program(foreign), None, "{foreign}");
        }
    }

    #[test]
    fn an_installed_copy_keeps_its_value_right() {
        use Origin::Installed;
        assert_eq!(step(true, Installed, None, true), Step::Write);
        assert_eq!(step(true, Installed, Some(ME), true), Step::Leave);
        assert_eq!(
            step(true, Installed, Some(&ME.to_uppercase()), true),
            Step::Leave
        );
        assert_eq!(step(true, Installed, Some(OTHER), true), Step::Write);
        assert_eq!(step(false, Installed, None, true), Step::Leave);
        assert_eq!(step(false, Installed, Some(ME), true), Step::Remove);
        assert_eq!(step(false, Installed, Some(OTHER), true), Step::Remove);
        // one that was cut short or edited
        let broken = at_start(true, Installed, Some("\"C:\\Us"), ME, |_| true);
        assert_eq!(broken, Step::Write);
    }

    #[test]
    fn any_other_registers_nothing_unasked() {
        for other in [Origin::Portable, Origin::Tree] {
            assert_eq!(step(true, other, None, true), Step::Leave);
            assert_eq!(step(true, other, Some(ME), true), Step::Leave);
            assert_eq!(step(true, other, Some(OTHER), true), Step::Leave);
            assert_eq!(step(false, other, Some(OTHER), true), Step::Leave);
            assert_eq!(step(false, other, Some(ME), true), Step::Remove);
        }
        // the stick has another letter now
        assert_eq!(
            step(true, Origin::Portable, Some(OTHER), false),
            Step::Write
        );
        assert_eq!(step(true, Origin::Tree, Some(OTHER), false), Step::Leave);
    }

    #[test]
    fn windows_own_switch_is_read_from_its_first_bit() {
        assert!(!switched_off(None));
        assert!(!switched_off(Some(&[])));
        // Settings writes 0 and 1, Task Manager 2 and 3
        for (first, off) in [(0, false), (1, true), (2, false), (3, true)] {
            let mut kept = [0u8; 12];
            kept[0] = first;
            assert_eq!(switched_off(Some(&kept)), off, "{first}");
        }
    }
}
