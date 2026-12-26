// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! `hushmic miccheck`: record a few seconds of the raw microphone and of
//! the cleaned `hushmic_source` side by side, then play both back — an
//! audible is-it-even-working check that needs no window.
//!
//! How the two takes are recorded and played is each system's own
//! ([`takes`]). The flow runs on a dedicated worker thread; progress is
//! reported via desktop notifications. Every blocking point is bounded
//! (deadline or cancellation flag): the worker must always terminate and
//! report back, or the daemon would take the test for running forever.

use crate::miccheck::Listen;
use crate::notify::{self, Slot};
use crate::tr;
use std::sync::atomic::AtomicBool;
use takes::Takes;

#[cfg_attr(windows, path = "win/mictest.rs")]
mod takes;

pub use takes::remove_recordings;

pub const RECORD_SECS: u64 = 5;
/// No check takes longer: the record, two plays and their margins.
pub const LONGEST: std::time::Duration = std::time::Duration::from_secs(RECORD_SECS * 3 + 20);

/// The worker's result when the test was aborted because the filter-chain
/// was reconfigured/restarted mid-test (any chain mutation invalidates the
/// cleaned leg). Compared BY VALUE by the main loop as a sentinel — the
/// user-visible text is the `notify-mictest-cancelled-body` catalog key at
/// the display site; folding this constant into a translation would break
/// the equality match under a non-English locale.
pub const CANCELLED_MSG: &str = "Stopped — the audio settings changed during the test.";

const ICON: &str = "audio-input-microphone";

/// Why a mic test cannot start right now. [`Blocked::message`] is the
/// localized notification body; logs print the variant name (`{:?}`) so
/// journals stay English.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    AlreadyRunning,
    SuppressionOff,
    NodeMissing,
    ProbeFailed,
}

impl Blocked {
    pub fn message(&self) -> String {
        match self {
            Blocked::AlreadyRunning => crate::tr!("notify-mictest-blocked-running"),
            Blocked::SuppressionOff => crate::tr!("notify-mictest-blocked-disabled"),
            Blocked::NodeMissing => crate::tr!("notify-mictest-blocked-no-node"),
            Blocked::ProbeFailed => crate::tr!("notify-mictest-blocked-no-probe"),
        }
    }
}

/// Whether a mic test can start right now; the error is user-facing
/// (surfaced as a notification). Requires the chain to be up: the point of
/// the test is the raw-vs-cleaned comparison, and only a running chain says
/// which physical mic is actually in use.
pub fn precondition(
    enabled: bool,
    node_present: Option<bool>,
    already_running: bool,
) -> Result<(), Blocked> {
    if already_running {
        Err(Blocked::AlreadyRunning)
    } else if !enabled {
        Err(Blocked::SuppressionOff)
    } else {
        // None = the pw-dump probe itself failed: unknown, NOT "node gone".
        match node_present {
            Some(true) => Ok(()),
            Some(false) => Err(Blocked::NodeMissing),
            None => Err(Blocked::ProbeFailed),
        }
    }
}

/// The node feeding `sink_node`, traced through the link graph of a
/// `pw-dump` snapshot: find `sink_node`'s object id, the Link whose
/// `input-node-id` is that id, and the Node behind the link's
/// `output-node-id`. Pure function — no I/O.
///
/// This is the ground truth for the raw-mic leg: when no mic is configured
/// the chain follows the system default, and with "Use HushMic as the
/// default microphone" on the system default *is* `hushmic_source` — only
/// the live link says which physical device actually feeds the chain.
pub fn find_feeding_node(pwdump_json: &str, sink_node: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(pwdump_json).ok()?;
    let arr = v.as_array()?;

    let mut sink_id = None;
    for o in arr {
        if o.get("type").and_then(|t| t.as_str()) != Some("PipeWire:Interface:Node") {
            continue;
        }
        let props = o.get("info").and_then(|i| i.get("props"));
        if props
            .and_then(|p| p.get("node.name"))
            .and_then(|n| n.as_str())
            == Some(sink_node)
        {
            sink_id = o.get("id").and_then(|i| i.as_u64());
            break;
        }
    }
    let sink_id = sink_id?;

    let mut feeder_id = None;
    for o in arr {
        if o.get("type").and_then(|t| t.as_str()) != Some("PipeWire:Interface:Link") {
            continue;
        }
        let Some(info) = o.get("info") else { continue };
        if info.get("input-node-id").and_then(|i| i.as_u64()) == Some(sink_id) {
            feeder_id = info.get("output-node-id").and_then(|i| i.as_u64());
            break;
        }
    }
    let feeder_id = feeder_id?;

    for o in arr {
        if o.get("type").and_then(|t| t.as_str()) != Some("PipeWire:Interface:Node") {
            continue;
        }
        if o.get("id").and_then(|i| i.as_u64()) != Some(feeder_id) {
            continue;
        }
        return o
            .get("info")
            .and_then(|i| i.get("props"))
            .and_then(|p| p.get("node.name"))
            .and_then(|n| n.as_str())
            .map(String::from);
    }
    None
}

/// The node to record the raw leg from: the traced live feeder wins (it is
/// what the user actually hears through HushMic right now); the configured
/// mic is the fallback when the trace comes up empty.
pub fn raw_target(traced: Option<String>, cfg_mic: Option<&str>) -> Option<String> {
    traced.or_else(|| cfg_mic.map(String::from))
}

/// The full record-then-play flow. Runs on a dedicated worker thread.
/// `from` is where the takes come from ([`Takes::new`]). `cancel` is set by
/// the main loop when the filter-chain is mutated mid-test (which
/// invalidates the cleaned leg).
pub fn run(from: &str, cancel: &AtomicBool) -> Result<(), String> {
    let mut takes = Takes::new(from)?;
    say(&tr!("notify-mictest-recording-body", secs = RECORD_SECS));
    takes.record(cancel)?;
    say(&tr!("notify-mictest-playing-raw-body"));
    takes.play(Listen::Original, cancel)?;
    say(&tr!("notify-mictest-playing-clean-body"));
    takes.play(Listen::HushMic, cancel)?;
    say(&tr!("notify-mictest-finished-body"));
    Ok(())
}

fn say(body: &str) {
    notify::send_transient(Slot::MicTest, ICON, &tr!("notify-mictest-title"), body);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precondition_gating() {
        assert!(precondition(true, Some(true), false).is_ok());
        assert!(precondition(true, Some(true), true).is_err()); // already running
        assert!(precondition(false, Some(true), false).is_err()); // disabled
        assert!(precondition(true, Some(false), false).is_err()); // node gone
        assert!(precondition(true, None, false).is_err()); // probe failed
    }

    #[test]
    fn precondition_distinguishes_probe_failure_from_absence() {
        // None = pw-dump itself failed: the message must not claim the node
        // is down (None-means-unknown invariant), and the two cases need
        // different advice.
        crate::i18n::pin_english();
        let probe_failed = precondition(true, None, false).unwrap_err();
        let node_absent = precondition(true, Some(false), false).unwrap_err();
        assert_eq!(probe_failed, Blocked::ProbeFailed);
        assert_eq!(node_absent, Blocked::NodeMissing);
        let msg = probe_failed.message();
        assert!(msg.contains("PipeWire"), "{msg}");
        assert!(!msg.contains("not up yet"), "{msg}");
    }

    // Shape mirrors real pw-dump output: Node objects carry node.name under
    // info.props, Link objects carry output-node-id/input-node-id under info.
    const DUMP: &str = r#"[
      {"id": 30, "type": "PipeWire:Interface:Node",
       "info": {"props": {"node.name": "alsa_input.usb-mic", "media.class": "Audio/Source"}}},
      {"id": 42, "type": "PipeWire:Interface:Node",
       "info": {"props": {"node.name": "hushmic_input", "media.class": "Stream/Input/Audio"}}},
      {"id": 43, "type": "PipeWire:Interface:Node",
       "info": {"props": {"node.name": "hushmic_source", "media.class": "Audio/Source"}}},
      {"id": 77, "type": "PipeWire:Interface:Port", "info": {}},
      {"id": 50, "type": "PipeWire:Interface:Link",
       "info": {"output-node-id": 43, "input-node-id": 99}},
      {"id": 51, "type": "PipeWire:Interface:Link",
       "info": {"output-node-id": 30, "input-node-id": 42}}
    ]"#;

    #[test]
    fn traces_the_feeder_through_the_link_graph() {
        assert_eq!(
            find_feeding_node(DUMP, "hushmic_input").as_deref(),
            Some("alsa_input.usb-mic")
        );
    }

    #[test]
    fn trace_misses_yield_none() {
        assert_eq!(find_feeding_node(DUMP, "no_such_node"), None);
        assert_eq!(find_feeding_node("not json", "hushmic_input"), None);
        assert_eq!(find_feeding_node("[]", "hushmic_input"), None);
        // node exists but nothing links INTO it (hushmic_source only links out)
        assert_eq!(find_feeding_node(DUMP, "hushmic_source"), None);
    }

    #[test]
    fn stereo_mic_double_link_resolves_to_one_feeder() {
        // A stereo capture feeding the mono chain produces one link per
        // channel — both from the same node. The trace must settle on it.
        const STEREO: &str = r#"[
          {"id": 30, "type": "PipeWire:Interface:Node",
           "info": {"props": {"node.name": "alsa_input.usb-mic", "media.class": "Audio/Source"}}},
          {"id": 42, "type": "PipeWire:Interface:Node",
           "info": {"props": {"node.name": "hushmic_input", "media.class": "Stream/Input/Audio"}}},
          {"id": 50, "type": "PipeWire:Interface:Link",
           "info": {"output-node-id": 30, "input-node-id": 42}},
          {"id": 51, "type": "PipeWire:Interface:Link",
           "info": {"output-node-id": 30, "input-node-id": 42}}
        ]"#;
        assert_eq!(
            find_feeding_node(STEREO, "hushmic_input").as_deref(),
            Some("alsa_input.usb-mic")
        );
    }

    #[test]
    fn raw_target_prefers_the_live_trace() {
        assert_eq!(
            raw_target(Some("traced".into()), Some("configured")).as_deref(),
            Some("traced")
        );
        assert_eq!(
            raw_target(None, Some("configured")).as_deref(),
            Some("configured")
        );
        assert_eq!(raw_target(None, None), None);
    }
}
