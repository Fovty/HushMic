// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What a notification says to Windows: the XML of a toast.

/// Longer than a toast shows (two lines and four). With the longest of all
/// texts one has some 8 KB, which Windows still shows.
const SUMMARY_MAX: usize = 200;
const BODY_MAX: usize = 500;
const LABEL_MAX: usize = 60;
/// More buttons Windows refuses.
const BUTTONS_MAX: usize = 5;

/// The action of the notification itself, not of a button on it.
const DEFAULT: &str = "default";

/// The toast with this summary and body, and `actions` as `notify.rs` has
/// them: (key, label) pairs, "default" for a click on the toast itself. A
/// click comes back as the action's key; one on a toast without a default
/// has none. No sound: HushMic speaks while people are in a call.
pub fn xml(summary: &str, body: &str, actions: &[(&str, &str)]) -> String {
    let launch = match actions.iter().any(|(key, _)| *key == DEFAULT) {
        true => format!(" launch=\"{DEFAULT}\""),
        false => String::new(),
    };
    let buttons: String = actions
        .iter()
        .filter(|(key, _)| *key != DEFAULT)
        .take(BUTTONS_MAX)
        .map(|(key, label)| {
            let (key, label) = (written(key, LABEL_MAX), written(label, LABEL_MAX));
            format!("<action content=\"{label}\" arguments=\"{key}\"/>")
        })
        .collect();
    let buttons = match buttons.is_empty() {
        true => buttons,
        false => format!("<actions>{buttons}</actions>"),
    };
    let lines: String = [(summary, SUMMARY_MAX), (body, BODY_MAX)]
        .into_iter()
        .filter(|(text, _)| !text.is_empty())
        .map(|(text, max)| format!("<text>{}</text>", written(text, max)))
        .collect();
    format!(
        "<toast{launch}><visual><binding template=\"ToastGeneric\">{lines}</binding></visual>\
         {buttons}<audio silent=\"true\"/></toast>"
    )
}

/// `text` as it stands in XML, in a text or an attribute; cut to `max`
/// characters. The names of devices and programs are in it, so anything may
/// be, also what XML has no way to write.
fn written(text: &str, max: usize) -> String {
    let allowed = |c: &char| match c {
        '\t' | '\n' | '\r' => true,
        '\0'..='\x1f' | '\u{fffe}' | '\u{ffff}' => false,
        _ => true,
    };
    let mut out = String::with_capacity(text.len());
    for (i, c) in text.chars().filter(allowed).enumerate() {
        if i == max {
            out.push('…');
            break;
        }
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // An attribute would turn these into spaces.
            '\n' => out.push_str("&#10;"),
            '\r' | '\t' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Names as devices and programs really have them, and worse.
    pub(crate) const ODD: [&str; 6] = [
        "Headset <Jabra> & \"friends\" 'Evolve'",
        "Микрофон (Realtek®) 🎤",
        "a\0b\u{1}c\u{1f}d\u{fffe}e\u{ffff}f",
        "line one\r\nline two\tand a tab",
        "]]> <!-- --> &amp; &#0;",
        "%s {0} \\ $(x)",
    ];

    #[test]
    fn a_plain_notification_is_two_lines_without_a_sound() {
        assert_eq!(
            xml("HushMic is off", "Zoom hears nothing.", &[]),
            "<toast><visual><binding template=\"ToastGeneric\"><text>HushMic is off</text>\
             <text>Zoom hears nothing.</text></binding></visual><audio silent=\"true\"/></toast>"
        );
        assert!(!xml("Only a summary", "", &[]).contains("<text></text>"));
    }

    #[test]
    fn its_default_action_is_the_toast_and_the_others_are_buttons() {
        let x = xml(
            "s",
            "b",
            &[("default", ""), ("on", "Turn on"), ("open", "Show")],
        );
        assert!(x.starts_with("<toast launch=\"default\">"), "{x}");
        let buttons = "<actions><action content=\"Turn on\" arguments=\"on\"/>\
                       <action content=\"Show\" arguments=\"open\"/></actions>";
        assert!(x.contains(buttons), "{x}");
        assert_eq!(x.matches("<action ").count(), 2);
    }

    #[test]
    fn whatever_a_name_has_in_it_stays_a_text() {
        assert_eq!(
            written(ODD[0], 100),
            "Headset &lt;Jabra&gt; &amp; &quot;friends&quot; &apos;Evolve&apos;"
        );
        assert_eq!(written(ODD[1], 100), ODD[1]);
        assert_eq!(written(ODD[2], 100), "abcdef");
        assert_eq!(written(ODD[3], 100), "line one &#10;line two and a tab");
        for odd in ODD {
            let x = xml(odd, odd, &[("default", ""), (odd, odd)]);
            // tags are ours only
            let tags = x.matches('<').count();
            assert_eq!(tags, 14, "{x}");
            assert_eq!(x.matches('>').count(), tags, "{x}");
        }
    }

    #[test]
    fn too_long_a_text_is_cut_and_fits() {
        let long = "\"&'".repeat(2000);
        let many = [(long.as_str(), long.as_str()); 9];
        let x = xml(&long, &long, &many);
        assert!(x.contains("…</text>"));
        assert_eq!(x.matches("<action ").count(), 5);
        assert!(x.len() < 9000, "{}", x.len());
        assert_eq!(written("äöü", 3), "äöü");
        assert_eq!(written("äöüß", 3), "äöü…");
    }
}
