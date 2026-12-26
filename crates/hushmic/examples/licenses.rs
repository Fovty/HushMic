// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Prints what About › Licenses shows: the licences of all that is in the
//! program, for the packages that carry them as a file. A text many crates
//! share is printed once.

use hushmic::ui::licenses::{GROUPS, LICENSES};
use std::fmt::Write;

fn main() {
    let line = "=".repeat(78);
    let mut out = String::from(
        "HushMic is distributed under the MIT License or the Apache License 2.0.\n\
         It contains or works with the following. HushMic shows the same list\n\
         under Settings, About, Licenses.\n",
    );
    for l in LICENSES {
        let (name, text) = (l.name, l.text.trim_end());
        write!(out, "\n{line}\n{name}\n{line}\n\n{text}\n").unwrap();
    }

    let mut texts: Vec<&str> = Vec::new();
    write!(out, "\n{line}\nRust crates\n{line}\n").unwrap();
    for g in GROUPS {
        write!(out, "\n{}\n  Licence: {}\n", g.names(), g.license).unwrap();
        for url in g.sources() {
            writeln!(out, "  Source code: {url}").unwrap();
        }
        for t in g.texts {
            let at = texts.iter().position(|have| have == t).unwrap_or_else(|| {
                texts.push(t);
                texts.len() - 1
            });
            writeln!(out, "  Text {}", at + 1).unwrap();
        }
    }
    for (i, t) in texts.iter().enumerate() {
        write!(out, "\n{line}\nText {}\n{line}\n\n{t}\n", i + 1).unwrap();
    }
    print!("{out}");
}
