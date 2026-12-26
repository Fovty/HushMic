// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The Windows setup takes its texts from the app's catalogs
//! (packaging/windows/setup-texts.ps1). That script and NSIS know less than
//! Fluent does: what a translator may write there without breaking the
//! release build is checked here, on every system.

use fluent_syntax::ast::{Entry, Expression, InlineExpression, Message, PatternElement};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> String {
    fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The variables of each setup text of a catalog.
fn setup_texts(catalog: &str, path: &str) -> BTreeMap<String, BTreeSet<String>> {
    let resource = fluent_syntax::parser::parse(catalog)
        .unwrap_or_else(|(_, errors)| panic!("{path}: {errors:?}"));
    let mut texts = BTreeMap::new();
    for entry in resource.body {
        if let Entry::Message(m) = entry {
            if m.id.name.starts_with("setup-") {
                texts.insert(m.id.name.to_string(), variables(&m, path));
            }
        }
    }
    texts
}

fn variables(m: &Message<&str>, path: &str) -> BTreeSet<String> {
    let name = m.id.name;
    assert!(m.attributes.is_empty(), "{path}: {name} has attributes");
    let value = m.value.as_ref().expect("a message without attributes");
    let element = |e: &PatternElement<&str>| match e {
        PatternElement::TextElement { .. } => None,
        PatternElement::Placeable {
            expression: Expression::Inline(InlineExpression::VariableReference { id }),
        } => Some(id.name.to_string()),
        _ => panic!("{path}: {name} is more than plain text and variables"),
    };
    value.elements.iter().filter_map(element).collect()
}

#[test]
fn the_setup_can_read_every_translation() {
    let script = read("packaging/windows/setup-texts.ps1");
    let english = setup_texts(&read("crates/hushmic/i18n/en/hushmic.ftl"), "en");
    assert!(english.len() > 10, "{}", english.len());

    for dir in fs::read_dir(root().join("crates/hushmic/i18n")).unwrap() {
        let language = dir.unwrap().file_name().into_string().unwrap();
        assert!(
            script.contains(&format!("'{language}' = '")),
            "setup-texts.ps1 does not know the language {language}: name it as NSIS does"
        );
        let path = format!("crates/hushmic/i18n/{language}/hushmic.ftl");
        for (key, used) in setup_texts(&read(&path), &path) {
            let known = english.get(&key);
            let known = known.unwrap_or_else(|| panic!("{path}: {key} is not in English"));
            assert_eq!(&used, known, "{path}: the variables of {key}");
        }
    }
}

/// The setup shows every text there is, and has every variable they name.
#[test]
fn the_setup_uses_the_texts_there_are() {
    let nsi = read("packaging/windows/hushmic.nsi");
    let english = setup_texts(&read("crates/hushmic/i18n/en/hushmic.ftl"), "en");
    for (key, variables) in &english {
        let text = format!("$({})", key.replace('-', "_"));
        assert!(nsi.contains(&text), "nothing in hushmic.nsi shows {key}");
        for v in variables {
            let declared = nsi.lines().any(|l| {
                let mut words = l.split_whitespace();
                words.next() == Some("Var") && words.next() == Some(v)
            });
            assert!(
                declared,
                "hushmic.nsi has no variable {v}, which {key} names"
            );
        }
    }
    for (at, _) in nsi.match_indices("$(setup_") {
        let name = nsi[at + 2..].split(')').next().unwrap();
        let key = name.replace('_', "-");
        assert!(english.contains_key(&key), "no catalog has {key}");
    }
}
