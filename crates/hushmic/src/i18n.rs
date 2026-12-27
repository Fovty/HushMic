//! Runtime localization: Fluent catalogs embedded in the binary (no install
//! paths to manage across packaging formats), language picked from the
//! desktop environment (LANG/LC_*) at startup, English as the complete
//! fallback catalog, also where a translation has only just begun
//! ([`Finished`]). A `HUSHMIC_LANG` environment variable overrides the
//! desktop's locale (also how the test suites pin English). Diagnostics and
//! CLI output stay English on purpose — bug reports must be readable
//! upstream.

use i18n_embed::fluent::{fluent_language_loader, FluentLanguageLoader};
use i18n_embed::unic_langid::LanguageIdentifier;
use i18n_embed::{DesktopLanguageRequester, I18nAssets};
use rust_embed::RustEmbed;
use std::borrow::Cow;
use std::sync::LazyLock;

#[derive(RustEmbed)]
#[folder = "i18n/"]
struct Localizations;

/// The languages the desktop's own may choose from: those that are nearly
/// done. In the others most of the window would be English, with a word of
/// the language here and there; it is all in English instead.
struct Finished;

impl I18nAssets for Finished {
    fn get_files(&self, path: &str) -> Vec<Cow<'_, [u8]>> {
        Localizations.get_files(path)
    }

    fn filenames_iter(&self) -> Box<dyn Iterator<Item = String> + '_> {
        let all = texts(&catalog("en/hushmic.ftl"));
        let done = move |path: &String| nearly_done(texts(&catalog(path)), all);
        Box::new(Localizations.filenames_iter().filter(done))
    }
}

/// 80 % of the texts.
fn nearly_done(texts: usize, all: usize) -> bool {
    texts * 10 >= all * 8
}

fn catalog(path: &str) -> String {
    Localizations::get(path)
        .map(|f| String::from_utf8_lossy(&f.data).into_owned())
        .unwrap_or_default()
}

/// How many of a catalog's texts this system's window, tray and
/// notifications can show.
fn texts(catalog: &str) -> usize {
    let name = |line: &str| Some(line.split_once('=')?.0.trim_end().to_string());
    let shown = |name: &String| {
        name.starts_with(|c: char| c.is_ascii_alphabetic())
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !name.starts_with("setup-")
            && (cfg!(windows) || !name.ends_with("-win"))
    };
    catalog.lines().filter_map(name).filter(shown).count()
}

/// `HUSHMIC_LANG` accepts both BCP-47 ("de", "de-DE") and POSIX locale
/// spellings ("de_DE", "de_DE.UTF-8") — it is the documented knob for
/// translators to preview their work, so the spelling everyone's `$LANG`
/// uses has to work. An unparseable value warns instead of silently
/// falling through to the desktop locale.
fn override_language() -> Option<LanguageIdentifier> {
    let raw = std::env::var("HUSHMIC_LANG").ok()?;
    let parsed = parse_override(&raw);
    if parsed.is_none() {
        eprintln!("[hushmic] HUSHMIC_LANG={raw} is not a language code; using the desktop locale");
    }
    parsed
}

/// Pure spelling normalization, separated so it is testable without
/// mutating the process environment.
fn parse_override(raw: &str) -> Option<LanguageIdentifier> {
    let trimmed = raw.split(['.', '@']).next().unwrap_or("");
    trimmed.replace('_', "-").parse().ok()
}

pub static LOADER: LazyLock<FluentLanguageLoader> = LazyLock::new(|| {
    let loader = fluent_language_loader!();
    // Negotiation failures leave the loader on the embedded English
    // fallback; a missing translation must never take the tray down.
    let _ = match override_language() {
        // a translator looks at any of them, however little there is yet
        Some(l) => i18n_embed::select(&loader, &Localizations, &[l]),
        None => {
            let desktop = DesktopLanguageRequester::requested_languages();
            i18n_embed::select(&loader, &Finished, &desktop)
        }
    };
    // Fluent wraps placeables in Unicode isolation marks by default; they
    // surface as visible garbage in tray menus and notifications on some
    // hosts, and would break exact-label lookups in the UI tests.
    loader.set_use_isolating(false);
    loader
});

/// `tr!("key")` / `tr!("key", arg = value)`: fetch a localized message.
/// Message keys are checked against the English catalog at compile time.
/// Internal to the hushmic crate: the underlying `fl!` resolves the catalog
/// through THIS crate's `i18n.toml`, so the macro cannot be used from
/// dependent crates.
#[macro_export]
macro_rules! tr {
    ($message_id:literal) => {
        i18n_embed_fl::fl!(&*$crate::i18n::LOADER, $message_id)
    };
    ($message_id:literal, $($args:tt)*) => {
        i18n_embed_fl::fl!(&*$crate::i18n::LOADER, $message_id, $($args)*)
    };
}

/// Test-only: force the global loader to English BEFORE any message lookup.
/// All unit tests share one process, and the first `tr!` latches whatever
/// the environment says at that moment — every label-asserting test path
/// must come through here so the first toucher is always pinned. Also keeps
/// the process-env mutation in a single place.
#[cfg(test)]
pub fn pin_english() {
    std::env::set_var("HUSHMIC_LANG", "en");
    LazyLock::force(&LOADER);
}

/// A number with one decimal, as the window's language writes it: "0.3",
/// "0,3".
pub fn one_decimal(x: f64) -> String {
    use i18n_embed::LanguageLoader;
    decimal(x, LOADER.current_language().language.as_str())
}

/// Of the languages there are, only English has a point there.
fn decimal(x: f64, language: &str) -> String {
    let x = format!("{x:.1}");
    if language == "en" {
        x
    } else {
        x.replace('.', ",")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_fallback_serves_exact_messages() {
        // A LOCAL loader, deliberately not the global LOADER: touching the
        // global unpinned would race the pin_english() calls other test
        // modules rely on.
        let loader = fluent_language_loader!();
        i18n_embed::select(&loader, &Localizations, &["en".parse().unwrap()])
            .expect("English catalog embeds");
        loader.set_use_isolating(false);
        assert_eq!(loader.get("tray-quit-hushmic"), "Quit HushMic");
    }

    #[test]
    fn a_language_is_offered_once_most_of_it_is_translated() {
        // a name counts once: not its value's further lines, a comment, a
        // group's heading, or what this system doesn't show
        let some = "# a = b\n### Setup = x\none = 1\ntwo-lines =\n    x = y\n    .a = b\n\
                    setup-next = Next\nlive-gone-win = Gone\n";
        assert_eq!(texts(some), 2 + cfg!(windows) as usize);
        assert!(nearly_done(80, 100) && !nearly_done(79, 100));

        let offered = |lang: &str| {
            let loader = fluent_language_loader!();
            let chosen = i18n_embed::select(&loader, &Finished, &[lang.parse().unwrap()]);
            chosen.unwrap()[0].to_string()
        };
        assert_eq!(offered("en-GB"), "en");
        assert_eq!(offered("de-AT"), "de");
        // whatever the state of the translations is: never less than that
        let all = texts(&catalog("en/hushmic.ftl"));
        assert!(all > 500, "{all}");
        for path in Localizations::iter() {
            let done = nearly_done(texts(&catalog(&path)), all);
            let lang = path.split('/').next().unwrap();
            assert_eq!(offered(lang) == lang, done, "{lang}");
        }
    }

    #[test]
    fn a_decimal_has_the_languages_own_mark() {
        assert_eq!(decimal(0.31, "en"), "0.3");
        assert_eq!(decimal(12.0, "de"), "12,0");
    }

    #[test]
    fn override_accepts_posix_spellings() {
        assert_eq!(
            parse_override("de_DE.UTF-8"),
            Some("de-DE".parse().unwrap())
        );
        assert_eq!(parse_override("pt_BR"), Some("pt-BR".parse().unwrap()));
        assert_eq!(parse_override("es"), Some("es".parse().unwrap()));
        assert_eq!(parse_override("ca@valencia"), Some("ca".parse().unwrap()));
        assert_eq!(parse_override("not a language"), None);
    }

    #[test]
    fn catalogs_parse_and_stay_subsets_of_english() {
        use std::collections::{BTreeMap, BTreeSet};
        let mut keys: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for path in Localizations::iter() {
            let file = Localizations::get(&path).expect("embedded file present");
            let text = std::str::from_utf8(&file.data).expect("catalogs are UTF-8");
            let resource = fluent_syntax::parser::parse(text)
                .unwrap_or_else(|(_, errors)| panic!("{path} does not parse: {errors:?}"));
            let lang = path
                .split('/')
                .next()
                .expect("catalogs live under <lang>/")
                .to_string();
            let entry = keys.entry(lang).or_default();
            for item in resource.body {
                if let fluent_syntax::ast::Entry::Message(m) = item {
                    // a second definition is dropped when the bundle loads
                    // (the first one wins): never two of one key
                    let id = m.id.name.to_string();
                    assert!(entry.insert(id.clone()), "{path} defines {id} twice");
                }
            }
        }
        let en = keys
            .remove("en")
            .expect("English fallback catalog embedded");
        assert!(!en.is_empty(), "English catalog must define messages");
        // A translation may lag behind English (missing keys fall back),
        // but a key absent from English is unreachable: the compile-time
        // check only knows the fallback catalog.
        for (lang, lang_keys) in keys {
            let orphans: Vec<_> = lang_keys.difference(&en).collect();
            assert!(
                orphans.is_empty(),
                "{lang} has keys not present in en: {orphans:?}"
            );
        }
    }
}
