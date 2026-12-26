// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What the report says about PipeWire and the chain: `--doctor` on Linux.

use super::*;

/// One resolved asset path (plugin / model / ONNX Runtime).
pub struct AssetFact {
    pub what: &'static str,
    pub path: String,
    pub exists: bool,
}

/// Every fact the report prints. `Option` = the probe could not run
/// (rendered as `unavailable`, counted as a problem only where noted).
pub struct Report {
    pub version: String,
    pub install_type: String,
    /// None = pw-dump/daemon unreachable (problem).
    pub pw_version: Option<String>,
    pub pw_target_object: bool,
    pub config_path: String,
    pub enabled: bool,
    pub preferred_mic: Option<String>,
    pub active_mic: Option<String>,
    /// Whether the preferred mic is plugged in; None = no preferred mic,
    /// or the probe failed.
    pub preferred_present: Option<bool>,
    /// The `active mic:` words, as `status` says them (see
    /// [`active_words`]), and the mic in use by name (None = unknown).
    pub active_words: String,
    pub in_use: Option<String>,
    /// The model and strength in effect (the active profile's, see
    /// `Config::active_profile`) and the device whose saved profile that
    /// is, by display name; None = the defaults apply.
    pub model: String,
    pub attn_limit: f32,
    /// The noise gate's threshold (dBFS), none: off.
    pub noise_gate: Option<f32>,
    pub profile: Option<String>,
    pub set_default: bool,
    /// Saved per-mic profiles (config `mic_prefs` entries).
    pub mic_profiles: usize,
    /// None = probe failed; Some = real capture sources by description.
    pub sources: Option<Vec<String>>,
    pub default_source: Option<String>,
    /// The default WirePlumber links streams to, from the dump (it can
    /// differ from the configured one above, which may be unset).
    pub effective_default: Option<String>,
    /// None = probe failed. Some(false) is a problem only while
    /// `enabled` AND `instance_running` (otherwise a plain fact).
    pub hushmic_present: Option<bool>,
    pub can_set_default: bool,
    /// Which client the global shortcuts use in this session.
    pub shortcuts_backend: crate::shortcuts::Backend,
    /// With the portal backend: whether the portal is really there (its
    /// version) or why not. None for the other backends.
    pub shortcuts_portal: Option<crate::shortcuts::PortalAnswer>,
    pub instance_running: bool,
    /// The running instance's version as it reports it; None when none
    /// runs or it did not answer.
    pub instance_version: Option<String>,
    pub assets: Vec<AssetFact>,
    /// (command, on PATH). Missing = problem.
    pub commands: Vec<(&'static str, bool)>,
    /// Tail of the filter-chain log; None = no log file yet.
    pub log_tail: Option<String>,
    /// The configured engine choice (config `inference`).
    pub inference_setting: String,
    /// The `voice_hold` setting.
    pub voice_hold: bool,
    /// What the last chain's plugin ran each model on, from the whole
    /// filter-chain log; None = no log file yet.
    pub inference: Option<Vec<Inference>>,
    /// The filter-chain binary can declare latency (PipeWire >= 1.6).
    pub latency_supported: bool,
    /// Live read-back of what the running chain reports; None = nothing
    /// reported (or no chain/probe). Only judged when a chain is up on a
    /// supporting host.
    pub latency_reported: Option<u32>,
    /// Node names feeding the chain's capture stream, from the live link
    /// graph. None = probe failed; empty = no links (yet). A running chain
    /// fed by anything OTHER than the effective target is the issue-#5
    /// signature (another tool re-routed the stream) — the one failure
    /// where every presence check stays green while the mic is silent.
    pub capture_feeders: Option<Vec<String>>,
    /// The persisted pre-takeover default: the feeder expectation while
    /// "Use HushMic as the default microphone" makes our own node the
    /// default.
    pub prior_default: Option<String>,
    /// The `node.force-quantum` value on the running chain's source
    /// node (issue #10); 0 = node present but unpinned (pre-pin chain).
    /// None = chain not visible in the dump.
    pub chain_quantum_pin: Option<u32>,
    /// PipeWire's scheduling state for the chain's capture (`hushmic_input`) (`running`,
    /// `idle`, `suspended`, ...); None = no node or no dump. Idle is normal:
    /// with no active consumer PipeWire does not run the chain at all.
    pub chain_node_state: Option<String>,
    /// System-wide `clock.force-quantum` from the settings metadata (the
    /// manual override); None = not forced.
    pub forced_quantum: Option<u32>,
    /// The graph's `clock.min-quantum` (what the pin overrides while it
    /// is in effect); None = unknown.
    pub min_quantum: Option<u32>,
    /// The engine worker's scheduling from the filter-chain log:
    /// Ok(priority and how), Err(why not realtime); None = not logged.
    pub worker_rt: Option<Result<String, String>>,
    /// The last engine line's tier and cost (the share of real time a hop
    /// takes); None = not logged.
    pub engine_cost: Option<(String, f32)>,
    /// The chain's output is linked into the source host (hushmic_source);
    /// None = no dump.
    pub chain_linked: Option<bool>,
    /// App playbacks linked into HushMic's microphone input (the chain's
    /// capture or the source host's feed), by name
    /// (`pipewire::ChainGraph::intruders`); the running HushMic moves them
    /// off, so one listed here keeps coming back.
    pub stray_streams: Vec<String>,
    /// Mixer controls on the chain's capture and the two internal streams.
    pub stream_controls: Vec<crate::pipewire::StreamControls>,
    /// The speakers cleaner's section.
    #[cfg(feature = "speakers")]
    pub speakers: crate::speakers::doctor::Report,
}

/// Gather every fact — the I/O half. Never panics: anything un-probeable
/// lands as `None`/`false` and renders as such. Works with no tray running
/// and with PipeWire down (both are then facts in the report).
pub fn collect() -> Report {
    let cfg = crate::config::Config::load();
    let paths = crate::controller::Paths::resolve();
    let dump = crate::pipewire::pw_dump();
    let snapshot = dump.as_deref().map(crate::pipewire::parse_pwdump_nodes);
    let prefix = std::env::current_exe()
        .ok()
        .and_then(|e| crate::controller::prefix_of(&e));
    let prior_default = crate::controller::persisted_prior_default();
    // With our own node as the default, a follow-default chain runs on the
    // pre-takeover device — its profile is the one in effect.
    let target =
        crate::pipewire::resolve_chain_target(cfg.mic.as_deref(), prior_default.as_deref());
    let profile = cfg.profile_for(target.profile_device.as_deref());
    let profile_name = profile
        .device
        .as_deref()
        .filter(|_| profile.saved)
        .map(|d| {
            target
                .sources
                .as_deref()
                .and_then(|v| crate::pipewire::description_of(v, d))
                .unwrap_or(d)
                .to_string()
        });
    let model_path = paths.model_dir.join(format!("{}.onnx", profile.model));
    let capture_feeders =
        crate::pipewire::pw_dump().map(|d| crate::pipewire::parse_feeders(&d, "hushmic_input"));
    // the mic in use, by name: what feeds the capture, else what a chain
    // started now runs on. One that is not plugged in now is named as the
    // running instance last saw it.
    let status_json =
        crate::control::ask_within(&["status", "--json"], std::time::Duration::from_secs(2));
    let running = status_json
        .as_deref()
        .map(parse_mic_names)
        .unwrap_or_default();
    let name_of = |d: &str| mic_display_name(snapshot.as_deref(), &running, d);
    let in_use = capture_feeders
        .as_deref()
        .and_then(|f| {
            f.iter()
                .find(|d| crate::config::can_own_profile(d))
                .cloned()
        })
        .or_else(|| target.mic.clone())
        .or_else(|| target.profile_device.clone());
    let preferred_present = cfg
        .mic
        .as_deref()
        .and_then(|m| snapshot.as_deref().map(|v| v.iter().any(|s| s.name == m)));
    let active_words = active_words(
        cfg.mic.as_deref(),
        in_use.as_deref(),
        preferred_present == Some(false),
        &name_of,
    );
    let in_use = in_use.map(|d| name_of(&d));
    // Momentarily acquiring the lock is harmless (LOCK_NB; drop releases):
    // acquired = nothing was holding it. Err (unreadable path, foreign
    // owner) reads as "not running" — conservative, since the node-absent
    // problem only fires while an instance IS running.
    let log = std::fs::read_to_string(log_path()).ok();
    let instance_running = matches!(
        crate::lock::try_lock(&crate::lock::default_lock_path()),
        Ok(None)
    );
    let backend = crate::shortcuts::detect_backend(std::time::Duration::ZERO);
    Report {
        version: env!("CARGO_PKG_VERSION").into(),
        install_type: install_type(
            std::env::var_os("APPIMAGE").is_some(),
            crate::sandbox::is_flatpak(),
            prefix.as_ref().and_then(|p| p.to_str()),
        ),
        pw_version: dump
            .as_deref()
            .and_then(crate::pipewire::parse_core_version),
        pw_target_object: crate::pipewire::supports_target_object(),
        config_path: crate::config::Config::path().display().to_string(),
        enabled: cfg.enabled,
        preferred_mic: cfg.mic.as_deref().map(name_of),
        active_mic: crate::pipewire::resolve_effective_mic(cfg.mic.as_deref(), snapshot.as_deref()),
        preferred_present,
        active_words,
        in_use,
        model: profile.model.clone(),
        attn_limit: profile.attn_limit,
        noise_gate: profile.gate_db(),
        profile: profile_name,
        set_default: cfg.set_default,
        mic_profiles: cfg.mic_prefs.len(),
        sources: snapshot.as_deref().map(|v| {
            crate::pipewire::filter_real(v)
                .into_iter()
                .map(|s| s.description)
                .collect()
        }),
        default_source: crate::pipewire::get_default_source(),
        effective_default: dump
            .as_deref()
            .and_then(crate::pipewire::parse_effective_default_source),
        hushmic_present: snapshot
            .as_deref()
            .map(|v| v.iter().any(|s| s.name == "hushmic_source")),
        can_set_default: crate::pipewire::can_set_default(),
        shortcuts_backend: backend,
        shortcuts_portal: (backend == crate::shortcuts::Backend::Portal)
            .then(|| crate::shortcuts::portal_within(std::time::Duration::from_secs(2))),
        instance_running,
        instance_version: status_json.as_deref().and_then(instance_version_of),
        assets: vec![
            AssetFact {
                what: "LADSPA plugin",
                path: paths.plugin_so.display().to_string(),
                exists: paths.plugin_so.exists(),
            },
            AssetFact {
                what: "model file",
                path: model_path.display().to_string(),
                exists: model_path.exists(),
            },
            AssetFact {
                what: "ONNX Runtime",
                path: paths.dylib.display().to_string(),
                exists: paths.dylib.exists(),
            },
        ],
        commands: ["pw-dump", "pw-cli", "pw-metadata", "pw-record", "pw-play"]
            .into_iter()
            .map(|c| (c, on_path(c)))
            .collect(),
        log_tail: log.as_deref().map(|s| tail(s, 40)),
        inference_setting: cfg.inference.as_str().to_string(),
        voice_hold: cfg.voice_hold,
        inference: log.as_deref().map(inference_from_log),
        latency_supported: crate::pipewire::supports_latency_report(),
        latency_reported: crate::pipewire::chain_reported_latency(),
        capture_feeders: capture_feeders.clone(),
        prior_default,
        chain_quantum_pin: dump
            .as_deref()
            .and_then(crate::pipewire::chain_pins_quantum),
        chain_node_state: dump
            .as_deref()
            .and_then(|d| crate::pipewire::node_state(d, crate::pipewire::CHAIN_INPUT)),
        forced_quantum: crate::pipewire::settings_force_quantum(),
        min_quantum: crate::pipewire::settings_min_quantum(),
        worker_rt: log.as_deref().and_then(worker_rt_from_log),
        engine_cost: log.as_deref().and_then(engine_cost_from_log),
        chain_linked: dump
            .as_deref()
            .map(|d| crate::pipewire::chain_graph(d).linked),
        stray_streams: dump
            .as_deref()
            .map(|d| {
                crate::pipewire::chain_graph(d)
                    .intruders
                    .into_iter()
                    .map(|i| {
                        if i.name.is_empty() {
                            format!("node {}", i.id)
                        } else {
                            i.name
                        }
                    })
                    .collect()
            })
            .unwrap_or_default(),
        stream_controls: dump
            .as_deref()
            .map(crate::pipewire::stream_controls)
            .unwrap_or_default(),
        #[cfg(feature = "speakers")]
        speakers: crate::speakers::doctor::collect(&cfg, dump.as_deref(), status_json.as_deref()),
    }
}

/// Whether `cmd` resolves to a file in any `$PATH` directory.
fn on_path(cmd: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
        .unwrap_or(false)
}

impl Report {
    /// The running instance's version when it is not this command's.
    fn other_version(&self) -> Option<&str> {
        self.instance_version
            .as_deref()
            .filter(|v| self.instance_running && *v != self.version)
    }
}

/// Render the report: plain `key: value` text, failing checks prefixed
/// `!!`, last line the problem summary. Returns (text, problem count);
/// `--doctor` exits with [`exit_code`] of the count.
pub fn render(r: &Report) -> (String, usize) {
    use crate::shortcuts::PortalAnswer;
    let mut out = String::new();
    let mut problems = 0usize;
    // A line whose check failed: `!!`-prefixed and counted.
    let mut line = |out: &mut String, bad: bool, s: String| {
        if bad {
            problems += 1;
            out.push_str("!! ");
        }
        out.push_str(&s);
        out.push('\n');
    };
    // Something to know that is not a fault: `!`-prefixed, counted apart
    // (the exit code stays 0).
    let mut warnings = 0usize;
    let mut warn = |out: &mut String, s: String| {
        warnings += 1;
        out.push_str("! ");
        out.push_str(&s);
        out.push('\n');
    };

    out.push_str("hushmic diagnostics\n");
    line(&mut out, false, format!("version: {}", r.version));
    line(&mut out, false, format!("install: {}", r.install_type));
    match &r.pw_version {
        Some(v) => line(
            &mut out,
            false,
            format!(
                "pipewire: {v} (target.object: {})",
                if r.pw_target_object { "yes" } else { "no" }
            ),
        ),
        None => line(
            &mut out,
            true,
            "pipewire: unavailable (daemon unreachable or pw-dump failed)".into(),
        ),
    }
    line(&mut out, false, format!("config: {}", r.config_path));
    line(&mut out, false, format!("  enabled: {}", r.enabled));
    line(
        &mut out,
        false,
        format!(
            "  preferred mic: {}",
            r.preferred_mic.as_deref().unwrap_or("(system default)")
        ),
    );
    line(&mut out, false, format!("  active mic: {}", r.active_words));
    if let (Some(false), Some(m)) = (r.preferred_present, r.preferred_mic.as_deref()) {
        warn(
            &mut out,
            format!(
                "the preferred mic {m} is not plugged in; HushMic uses {} until it is back",
                r.in_use.as_deref().unwrap_or("the system default")
            ),
        );
    }
    line(&mut out, false, format!("  model: {}", r.model));
    line(
        &mut out,
        false,
        format!("  attenuation limit: {} dB", r.attn_limit),
    );
    if let Some(db) = r.noise_gate {
        line(
            &mut out,
            false,
            format!("  noise gate: on, silent below {db} dBFS"),
        );
    }
    line(
        &mut out,
        false,
        match &r.profile {
            Some(p) => format!("  settings: {p} profile"),
            None => "  settings: defaults".to_string(),
        },
    );
    line(&mut out, false, format!("  set default: {}", r.set_default));
    line(
        &mut out,
        false,
        format!("  per-mic profiles: {}", r.mic_profiles),
    );
    line(
        &mut out,
        false,
        format!("  inference: {}", r.inference_setting),
    );
    line(
        &mut out,
        false,
        format!("  voice hold: {}", if r.voice_hold { "on" } else { "off" }),
    );
    // After a package update the instance from before keeps running until
    // it is started again: this command and it then disagree about what the
    // graph looks like, so what follows is not checked against it.
    let other_version = r.other_version();
    match other_version {
        Some(v) => warn(
            &mut out,
            format!(
                "instance running: yes, version {v} (this command is {}; quit HushMic and \
                 start it again to finish the update)",
                r.version
            ),
        ),
        None => line(
            &mut out,
            false,
            format!(
                "instance running: {}",
                if r.instance_running { "yes" } else { "no" }
            ),
        ),
    }
    {
        use crate::controller::LATENCY_SAMPLES;
        line(
            &mut out,
            false,
            format!(
                "chain latency: {} ms ({} samples @ 48 kHz)",
                LATENCY_SAMPLES * 1000 / 48_000,
                LATENCY_SAMPLES
            ),
        );
        // The read-back is a verdict only when there is a chain to ask on
        // a host that can carry the declaration; otherwise a plain fact.
        let chain_up = r.hushmic_present == Some(true);
        let (bad, s) = if !chain_up {
            (false, "  reported to PipeWire: (chain not running)".into())
        } else if !r.latency_supported {
            (
                false,
                "  reported to PipeWire: no (PipeWire 1.6+ required)".into(),
            )
        } else {
            match r.latency_reported {
                Some(n) if n == LATENCY_SAMPLES => {
                    (false, format!("  reported to PipeWire: yes ({n})"))
                }
                Some(n) => (
                    true,
                    format!("  reported to PipeWire: mismatch ({n}, declared {LATENCY_SAMPLES})"),
                ),
                // The chain declares its latency once audio flows: while
                // no app records, PipeWire suspends it and nothing is
                // reported yet. That is a fact; missing on a RUNNING chain
                // is the bug this line exists to catch.
                None if r
                    .chain_node_state
                    .as_deref()
                    .is_some_and(crate::pipewire::state_is_idle) =>
                {
                    (
                        false,
                        "  reported to PipeWire: once an app records (the chain is idle)".into(),
                    )
                }
                None => (
                    true,
                    "  reported to PipeWire: missing (declaration not in effect)".into(),
                ),
            }
        };
        line(&mut out, bad, s);
    }
    // Issue #10: the chain must pin the graph quantum — the async DSP's
    // output margin and the declared latency are sized for exactly the
    // pinned value. Judged only for a visible chain.
    {
        use crate::controller::PINNED_QUANTUM;
        let (bad, s) = match (r.hushmic_present == Some(true), r.chain_quantum_pin) {
            (true, Some(q)) if q == PINNED_QUANTUM => (
                false,
                format!(
                    "quantum pin: {PINNED_QUANTUM} (the whole graph runs at {PINNED_QUANTUM} \
                     while an app records from HushMic{})",
                    match r.min_quantum {
                        Some(m) if m > PINNED_QUANTUM => {
                            format!("; your clock.min-quantum {m} is overridden then")
                        }
                        _ => String::new(),
                    }
                ),
            ),
            (true, Some(0)) => (
                true,
                "quantum pin: missing (chain from an older hushmic — restart HushMic)".to_string(),
            ),
            // A live pin from a DIFFERENT hushmic version: the declared
            // latency assumes PINNED_QUANTUM, so the figure is wrong
            // until the chain restarts with the current pin.
            (true, Some(q)) => (
                true,
                format!("quantum pin: {q} (from a different hushmic version — restart HushMic)"),
            ),
            _ => (false, "quantum pin: (chain not running)".to_string()),
        };
        line(&mut out, bad, s);
        if let Some(q) = r.forced_quantum {
            // The manual system-wide force wins over the node pin. With
            // the async DSP, smaller values are harmless (the RT path is
            // a memcpy); a value ABOVE the pin outgrows the output
            // margin, so real latency exceeds the declared figure.
            let s = if q > PINNED_QUANTUM {
                format!(
                    "  clock.force-quantum: {q} (system-wide manual override; \
                     chain latency exceeds the declared value)"
                )
            } else {
                format!("  clock.force-quantum: {q} (system-wide manual override)")
            };
            line(&mut out, q > PINNED_QUANTUM, s);
        }
    }
    // The link-graph fact: who actually feeds the capture stream. Judged
    // only for a running chain with a known expectation — a mismatch there
    // means the mic the user picked is NOT what the chain hears.
    if let Some(feeders) = &r.capture_feeders {
        let chain_up = r.instance_running && r.hushmic_present == Some(true);
        // Same expectation the watchdog's healer uses: pinned mic, else the
        // default — except when the default is our own node ("Use HushMic
        // as the default microphone" on), where the persisted pre-takeover
        // default is what the chain follows. No expectation = plain fact.
        let expected = crate::pipewire::repin_want(
            r.active_mic.as_deref(),
            // the one WirePlumber links to, as the healer reads it
            r.effective_default
                .clone()
                .or_else(|| r.default_source.clone()),
            r.prior_default.as_deref(),
        );
        let (bad, s) = if feeders.is_empty() {
            (false, "capture fed by: (no links)".to_string())
        } else if chain_up && feeders.iter().any(|f| f == "hushmic_source") {
            // Needs no expectation: the chain hearing its own output is a
            // silent loop under every configuration.
            (
                true,
                format!(
                    "capture fed by: {} (the chain's own output)",
                    feeders.join(", ")
                ),
            )
        } else if let (true, Some(want)) = (chain_up, expected.as_deref()) {
            if feeders.iter().any(|f| f == want) {
                (false, format!("capture fed by: {}", feeders.join(", ")))
            } else {
                (
                    true,
                    format!("capture fed by: {} (expected {want})", feeders.join(", ")),
                )
            }
        } else {
            (false, format!("capture fed by: {}", feeders.join(", ")))
        };
        line(&mut out, bad, s);
    }
    // The engine worker below the data loop: without realtime priority a
    // busy machine can make it late, and the audio drops out.
    match &r.worker_rt {
        Some(Ok(how)) => line(
            &mut out,
            false,
            format!("engine worker: realtime priority {how}"),
        ),
        Some(Err(why)) => warn(
            &mut out,
            format!(
                "engine worker: not realtime ({why}); under load the audio can drop out \
                 (rtkit or a realtime limit for your user gives it realtime)"
            ),
        ),
        None => {}
    }
    if let Some((tier, cost)) = &r.engine_cost {
        line(
            &mut out,
            false,
            format!(
                "engine: {tier} (cost {cost:.2}: a hop of audio takes {:.0} % of its own \
                 length, about that share of one CPU core while audio runs)",
                cost * 100.0
            ),
        );
    }
    // Which engine the last chain ran each model on (issue #18). A fact,
    // never a problem: ONNX is a supported engine, and the reason says
    // what would change it.
    match &r.inference {
        Some(v) if v.is_empty() => line(
            &mut out,
            false,
            "inference: (not in the filter-chain log)".into(),
        ),
        Some(v) => {
            for i in v {
                line(&mut out, false, format!("inference: {i}"));
            }
        }
        None => {}
    }
    match &r.sources {
        Some(s) if s.is_empty() => line(&mut out, false, "sources: 0".into()),
        Some(s) => line(
            &mut out,
            false,
            format!("sources: {} ({})", s.len(), s.join(", ")),
        ),
        None => line(&mut out, false, "sources: unavailable".into()),
    }
    // What WirePlumber uses, and what is configured (often unset: it then
    // picks one itself)
    line(
        &mut out,
        false,
        match (&r.effective_default, &r.default_source) {
            (Some(e), Some(c)) if e == c => format!("default source: {e}"),
            (Some(e), c) => format!(
                "default source: {e} (configured: {})",
                c.as_deref().unwrap_or("none set")
            ),
            (None, c) => format!(
                "default source: (unknown) (configured: {})",
                c.as_deref().unwrap_or("none set")
            ),
        },
    );
    // Some(false) is a problem only while an enabled instance is running:
    // that is precisely "the chain should be up but the node is gone".
    // Absent-with-nothing-running is a plain fact.
    let node_bad = r.hushmic_present == Some(false) && r.enabled && r.instance_running;
    match r.hushmic_present {
        Some(p) => line(
            &mut out,
            node_bad,
            format!("hushmic_source present: {}", if p { "yes" } else { "no" }),
        ),
        None => line(
            &mut out,
            false,
            "hushmic_source present: unavailable".into(),
        ),
    }
    // The chain reaches hushmic_source only through the daemon's link.
    if let (Some(true), Some(linked)) = (r.hushmic_present, r.chain_linked) {
        line(
            &mut out,
            !linked && r.enabled && r.instance_running && other_version.is_none(),
            format!(
                "  chain linked into it: {}",
                if linked { "yes" } else { "no" }
            ),
        );
    }
    // A stream where none belongs: an app's sound going into the call.
    if !r.stray_streams.is_empty() {
        line(
            &mut out,
            true,
            format!(
                "  linked into HushMic's microphone input: {} \
                 (its sound would go into the call; HushMic cuts the link and moves it \
                 to the default output)",
                r.stray_streams.join(", ")
            ),
        );
    }
    // A mixer (pavucontrol, the desktop's sound settings) can mute or turn
    // down the streams, and the session manager restores that. The
    // internal ones muted or down silence HushMic; the capture's volume is
    // the user's own knob for a hot mic (a fact), muted it silences too.
    for c in &r.stream_controls {
        let internal = c.name != crate::pipewire::CHAIN_INPUT;
        let pct = (c.volume * 100.0).round();
        if c.muted {
            line(
                &mut out,
                true,
                format!("  {} is muted in a mixer: HushMic is silent", c.name),
            );
        } else if pct < 100.0 {
            line(
                &mut out,
                internal,
                format!("  {} volume in a mixer: {pct} %", c.name),
            );
        }
    }
    // A fact, never a problem: idle is PipeWire not scheduling the chain,
    // normally because no stream reads from it (the capture side is passive).
    if let (Some(true), Some(st)) = (r.hushmic_present, r.chain_node_state.as_deref()) {
        let s = if crate::pipewire::state_is_idle(st) {
            format!("  state: {st} (PipeWire is not running the chain right now)")
        } else {
            format!("  state: {st}")
        };
        line(&mut out, false, s);
    }
    line(
        &mut out,
        false,
        format!(
            "can set default: {}",
            if r.can_set_default { "yes" } else { "no" }
        ),
    );
    // The backend that really works: the portal is asked, not assumed.
    line(
        &mut out,
        false,
        format!(
            "global shortcuts: {}",
            match (r.shortcuts_backend, &r.shortcuts_portal) {
                (crate::shortcuts::Backend::Portal, Some(PortalAnswer::Version(v))) =>
                    format!("desktop portal (v{v})"),
                // slow is not missing: a portal started on demand can take longer
                (crate::shortcuts::Backend::Portal, Some(PortalAnswer::NoAnswer(d))) => format!(
                    "unknown (the portal didn't answer within {} s)",
                    d.as_secs()
                ),
                (crate::shortcuts::Backend::Portal, Some(PortalAnswer::Missing(e))) => format!(
                    "none: no GlobalShortcuts portal ({e}); bind hushmic toggle mute|bypass \
                     in your desktop's keyboard settings"
                ),
                (crate::shortcuts::Backend::Portal, None) => "desktop portal".to_string(),
                (crate::shortcuts::Backend::KGlobalAccel, _) => {
                    "KDE kglobalaccel (Plasma before 6.4)".to_string()
                }
                (crate::shortcuts::Backend::Unsupported, _) => {
                    "unavailable (sandbox on Plasma 5)".to_string()
                }
            }
        ),
    );
    #[cfg(feature = "speakers")]
    for (kind, s) in crate::speakers::doctor::render(&r.speakers, r.instance_running) {
        use crate::speakers::doctor::Kind;
        match kind {
            Kind::Fact => line(&mut out, false, s),
            Kind::Problem => line(&mut out, true, s),
            Kind::Warning => warn(&mut out, s),
            Kind::Text => {
                out.push_str(&s);
                out.push('\n');
            }
        }
    }
    out.push_str("assets:\n");
    for a in &r.assets {
        line(
            &mut out,
            !a.exists,
            format!(
                "  {}: {} ({})",
                a.what,
                a.path,
                if a.exists { "ok" } else { "MISSING" }
            ),
        );
    }
    for (cmd, found) in &r.commands {
        line(
            &mut out,
            !found,
            format!(
                "command {}: {}",
                cmd,
                if *found { "ok" } else { "NOT ON PATH" }
            ),
        );
    }
    match &r.log_tail {
        Some(t) => {
            out.push_str("filter-chain log (tail):\n");
            for l in t.lines() {
                out.push_str("  ");
                out.push_str(l);
                out.push('\n');
            }
        }
        None => out.push_str("filter-chain log: no log file yet\n"),
    }
    match warnings {
        0 => {}
        1 => out.push_str("1 warning (marked !)\n"),
        n => out.push_str(&format!("{n} warnings (marked !)\n")),
    }
    if problems == 0 {
        out.push_str("no problems found\n");
    } else {
        out.push_str(&format!("{problems} problem(s) found\n"));
    }
    (out, problems)
}

/// Classify the install from environment facts. Pure; the caller feeds
/// `$APPIMAGE` presence, `/.flatpak-info` existence, and the install
/// prefix implied by the binary's location (`controller::prefix_of`).
pub fn install_type(appimage: bool, flatpak: bool, prefix: Option<&str>) -> String {
    if appimage {
        return "AppImage".into();
    }
    if flatpak {
        return "Flatpak".into();
    }
    match prefix {
        Some("/usr") => "system package (/usr)".into(),
        Some(p) => format!("prefix install ({p})"),
        None => "development build (no install prefix)".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::PortalAnswer;

    fn healthy() -> Report {
        Report {
            version: "0.3.0".into(),
            install_type: "prefix install (/usr/local)".into(),
            pw_version: Some("1.2.0".into()),
            pw_target_object: true,
            config_path: "/home/u/.config/hushmic/config.toml".into(),
            enabled: true,
            preferred_mic: None,
            active_mic: None,
            preferred_present: None,
            active_words: "RODE NT-USB (system default)".into(),
            in_use: Some("RODE NT-USB".into()),
            model: "dpdfnet8_48khz_hr".into(),
            attn_limit: 100.0,
            noise_gate: None,
            profile: Some("RODE NT-USB".into()),
            set_default: true,
            mic_profiles: 1,
            sources: Some(vec!["RODE NT-USB".into(), "Webcam C920".into()]),
            default_source: Some("hushmic_source".into()),
            effective_default: Some("hushmic_source".into()),
            hushmic_present: Some(true),
            can_set_default: true,
            shortcuts_backend: crate::shortcuts::Backend::Portal,
            shortcuts_portal: None,
            instance_running: true,
            instance_version: None,
            assets: vec![AssetFact {
                what: "LADSPA plugin",
                path: "/usr/lib/ladspa/libdpdfnet_ladspa.so".into(),
                exists: true,
            }],
            commands: vec![("pw-dump", true), ("pw-cli", true)],
            log_tail: Some("[hushmic] chain up\n".into()),
            latency_supported: true,
            latency_reported: Some(3840),
            capture_feeders: Some(vec!["alsa_input.usb-mic".into()]),
            prior_default: Some("alsa_input.usb-mic".into()),
            chain_quantum_pin: Some(crate::controller::PINNED_QUANTUM),
            chain_node_state: Some("running".into()),
            forced_quantum: None,
            min_quantum: None,
            worker_rt: None,
            engine_cost: None,
            chain_linked: Some(true),
            stray_streams: Vec::new(),
            stream_controls: vec![],
            #[cfg(feature = "speakers")]
            speakers: Default::default(),
            inference_setting: "auto".into(),
            voice_hold: false,
            inference: Some(vec![]),
        }
    }

    #[test]
    fn doctor_reports_the_setting_and_each_models_engine_as_facts() {
        let mut r = healthy();
        r.inference = Some(vec![
            Inference {
                model: "dpdfnet8_48khz_hr".into(),
                engine: "native w7a8 avx2".into(),
                reason: None,
            },
            Inference {
                model: "dpdfnet2_48khz_hr".into(),
                engine: "onnx".into(),
                reason: Some("CPU lacks AVX2/FMA for the native engine".into()),
            },
        ]);
        let (text, problems) = render(&r);
        assert_eq!(problems, 0, "{text}");
        assert!(text.contains("  inference: auto\n"), "{text}");
        assert!(
            text.contains("inference: native w7a8 avx2 for dpdfnet8_48khz_hr\n"),
            "{text}"
        );
        assert!(
            text.contains(
                "inference: onnx (CPU lacks AVX2/FMA for the native engine) for dpdfnet2_48khz_hr\n"
            ),
            "{text}"
        );
        r.inference = Some(vec![]);
        assert!(render(&r)
            .0
            .contains("inference: (not in the filter-chain log)"));
        r.inference = None;
        let (text, _) = render(&r);
        assert!(!text.contains("inference: ("), "{text}");
    }

    #[test]
    fn an_instance_from_before_the_update_is_named_and_not_judged() {
        assert_eq!(
            instance_version_of(r#"{"mode":"suppress","version":"0.11.0"}"#).as_deref(),
            Some("0.11.0")
        );
        assert_eq!(instance_version_of("not json"), None);
        let mut r = healthy();
        r.instance_version = Some(r.version.clone());
        let (text, _) = render(&r);
        assert!(text.contains("\ninstance running: yes\n"), "{text}");
        // The older instance links its chain another way: not a problem.
        r.instance_version = Some("0.1.0".into());
        r.chain_linked = Some(false);
        let (text, problems) = render(&r);
        assert_eq!(problems, 0, "{text}");
        assert!(
            text.contains("! instance running: yes, version 0.1.0 (this command is "),
            "{text}"
        );
        assert!(
            text.contains("start it again to finish the update)\n"),
            "{text}"
        );
        assert!(text.contains("\n  chain linked into it: no\n"), "{text}");
        // Nothing running: a version it left behind says nothing.
        r.instance_running = false;
        let (text, _) = render(&r);
        assert!(text.contains("\ninstance running: no\n"), "{text}");
    }

    #[test]
    fn a_missing_link_and_a_mixer_s_mute_on_the_internal_streams_are_problems() {
        use crate::pipewire::StreamControls;
        let c = |name: &str, muted: bool, volume: f32| StreamControls {
            name: name.into(),
            muted,
            volume,
        };
        let mut r = healthy();
        let (text, problems) = render(&r);
        assert_eq!(problems, 0, "{text}");
        assert!(text.contains("  chain linked into it: yes\n"), "{text}");
        r.chain_linked = Some(false);
        let (text, problems) = render(&r);
        assert_eq!(problems, 1, "{text}");
        assert!(text.contains("!!   chain linked into it: no\n"), "{text}");
        r.chain_linked = Some(true);
        r.stray_streams = vec!["Firefox".into()];
        let (text, problems) = render(&r);
        assert_eq!(problems, 1, "{text}");
        assert!(
            text.contains("!!   linked into HushMic's microphone input: Firefox ("),
            "{text}"
        );
        r.stray_streams.clear();
        // the capture turned down is the user's knob; muted it is silence
        r.stream_controls = vec![c("hushmic_input", false, 0.4)];
        let (text, problems) = render(&r);
        assert_eq!(problems, 0, "{text}");
        assert!(
            text.contains("  hushmic_input volume in a mixer: 40 %"),
            "{text}"
        );
        r.stream_controls = vec![
            c("hushmic_input", true, 1.0),
            c("hushmic_dsp_out", false, 0.3),
            c("hushmic_feed", true, 1.0),
        ];
        let (text, problems) = render(&r);
        assert_eq!(problems, 3, "{text}");
        assert!(
            text.contains("!!   hushmic_dsp_out volume in a mixer: 30 %"),
            "{text}"
        );
        assert!(
            text.contains("!!   hushmic_feed is muted in a mixer"),
            "{text}"
        );
        r.stream_controls = vec![c("hushmic_dsp_out", false, 1.0)];
        assert_eq!(render(&r).1, 0);
    }

    #[test]
    fn capture_feeder_matching_the_target_is_a_plain_fact() {
        // Follow-default mode: the expected feeder is the default source.
        let mut r = healthy();
        r.default_source = Some("alsa_input.usb-mic".into());
        r.capture_feeders = Some(vec!["alsa_input.usb-mic".into()]);
        let (text, problems) = render(&r);
        assert_eq!(problems, 0, "{text}");
        assert!(
            text.contains("capture fed by: alsa_input.usb-mic"),
            "{text}"
        );
    }

    #[test]
    fn an_idle_chain_is_a_plain_fact_worded_as_normal() {
        let mut r = healthy();
        let (text, problems) = render(&r);
        assert_eq!(problems, 0, "{text}");
        assert!(text.contains("  state: running\n"), "{text}");
        for st in ["idle", "suspended"] {
            r.chain_node_state = Some(st.into());
            let (text, problems) = render(&r);
            assert_eq!(problems, 0, "idle is never a problem: {text}");
            assert!(
                text.contains(&format!(
                    "  state: {st} (PipeWire is not running the chain right now)"
                )),
                "{text}"
            );
        }
        // No node, or no state: no state line.
        r.hushmic_present = Some(false);
        assert!(!render(&r).0.contains("  state: "));
        r.hushmic_present = Some(true);
        r.chain_node_state = None;
        assert!(!render(&r).0.contains("  state: "));
    }

    /// The doctor names the mic in use as `status` does, and warns while
    /// the preferred one is unplugged.
    #[test]
    fn the_doctor_names_the_mic_in_use_and_warns_when_the_chosen_is_gone() {
        let name = |d: &str| match d {
            "alsa_usb" => "USB Mic".to_string(),
            "alsa_headset" => "Headset".to_string(),
            d => d.to_string(),
        };
        assert_eq!(
            active_words(Some("alsa_headset"), Some("alsa_usb"), true, &name),
            "USB Mic (fallback; Headset is unplugged)"
        );
        assert_eq!(
            active_words(Some("alsa_headset"), Some("alsa_headset"), false, &name),
            "Headset"
        );
        assert_eq!(
            active_words(None, Some("alsa_usb"), false, &name),
            "USB Mic (system default)"
        );
        let r = healthy();
        let (text, _) = render(&r);
        assert!(
            text.contains("  active mic: RODE NT-USB (system default)\n"),
            "{text}"
        );
        assert!(!text.contains("not plugged in"), "{text}");
        // unplugged, it is not in PipeWire's list; the running instance's
        // name for it stands in for its node name
        let plugged = [crate::pipewire::Source {
            name: "alsa_usb".into(),
            description: "USB Mic".into(),
        }];
        let running = parse_mic_names(
            r#"{"mic":{"configured":"alsa_headset","active":"alsa_usb",
                "configured_name":"Headset","active_name":"USB Mic"}}"#,
        );
        let name = |d: &str| mic_display_name(Some(&plugged), &running, d);
        assert_eq!(name("alsa_headset"), "Headset");
        assert_eq!(name("alsa_usb"), "USB Mic");
        assert_eq!(
            mic_display_name(Some(&plugged), &[], "alsa_headset"),
            "alsa_headset"
        );
        let mut r = healthy();
        r.preferred_mic = Some(name("alsa_headset"));
        r.preferred_present = Some(false);
        r.active_words = active_words(Some("alsa_headset"), Some("alsa_usb"), true, &name);
        r.in_use = Some(name("alsa_usb"));
        let (text, problems) = render(&r);
        assert_eq!(problems, 0, "a warning, not a problem: {text}");
        assert!(text.contains("  preferred mic: Headset\n"), "{text}");
        assert!(
            text.contains("  active mic: USB Mic (fallback; Headset is unplugged)\n"),
            "{text}"
        );
        assert!(
            text.contains(
                "! the preferred mic Headset is not plugged in; HushMic uses USB Mic until it is back\n"
            ),
            "{text}"
        );
        assert!(text.contains("1 warning (marked !)"), "{text}");
    }

    #[test]
    fn the_quantum_pin_says_what_it_does_to_the_graph() {
        let mut r = healthy();
        r.chain_quantum_pin = Some(480);
        let (text, problems) = render(&r);
        assert_eq!(problems, 0, "{text}");
        assert!(
            text.contains(
                "quantum pin: 480 (the whole graph runs at 480 while an app records from HushMic)\n"
            ),
            "{text}"
        );
        r.min_quantum = Some(1024);
        let (text, _) = render(&r);
        assert!(
            text.contains("; your clock.min-quantum 1024 is overridden then)\n"),
            "{text}"
        );
    }

    #[test]
    fn the_doctor_says_both_defaults_the_real_backend_and_the_worker() {
        let mut r = healthy();
        r.effective_default = Some("usb_mic".into());
        r.default_source = None;
        r.chain_quantum_pin = Some(480);
        r.shortcuts_portal = Some(PortalAnswer::Missing(
            "org.freedesktop.DBus.Error.ServiceUnknown".into(),
        ));
        r.worker_rt = Some(Err("EPERM".into()));
        r.engine_cost = Some(("quality".into(), 0.52));
        r.capture_feeders = None;
        let (text, problems) = render(&r);
        assert!(
            text.contains("default source: usb_mic (configured: none set)\n"),
            "{text}"
        );
        assert!(
            text.contains("global shortcuts: none: no GlobalShortcuts portal"),
            "{text}"
        );
        assert!(
            text.contains("! engine worker: not realtime (EPERM); under load"),
            "{text}"
        );
        assert!(
            text.contains(
                "engine: quality (cost 0.52: a hop of audio takes 52 % of its own length"
            ),
            "{text}"
        );
        // a warning is not a problem: the exit code stays 0
        assert_eq!(problems, 0, "{text}");
        assert!(
            text.ends_with("1 warning (marked !)\nno problems found\n"),
            "{text}"
        );
        r.shortcuts_portal = Some(PortalAnswer::NoAnswer(std::time::Duration::from_secs(2)));
        let (text, _) = render(&r);
        assert!(
            text.contains("global shortcuts: unknown (the portal didn't answer within 2 s)\n"),
            "slow is not missing: {text}"
        );
        r.shortcuts_portal = Some(PortalAnswer::Version(1));
        r.worker_rt = Some(Ok("10 (rtkit)".into()));
        r.default_source = Some("usb_mic".into());
        let (text, _) = render(&r);
        assert!(
            text.contains("global shortcuts: desktop portal (v1)\n"),
            "{text}"
        );
        assert!(
            text.contains("engine worker: realtime priority 10 (rtkit)\n"),
            "{text}"
        );
        assert!(text.contains("default source: usb_mic\n"), "{text}");
        assert!(
            text.ends_with("\nno problems found\n") && !text.contains("warning"),
            "{text}"
        );
    }

    #[test]
    fn missing_quantum_pin_on_a_running_chain_is_a_problem() {
        // Issue #10: a pre-pin chain still running after an upgrade.
        let mut r = healthy();
        r.chain_quantum_pin = Some(0);
        let (text, problems) = render(&r);
        assert_eq!(problems, 1, "{text}");
        assert!(text.contains("quantum pin: missing"), "{text}");
    }

    #[test]
    fn stale_pin_value_on_a_running_chain_is_a_problem() {
        // v0.7.0's chain pinned 1024; after an upgrade the declared
        // latency assumes 480 — the doctor must say restart, not "yes".
        let mut r = healthy();
        r.chain_quantum_pin = Some(1024);
        let (text, problems) = render(&r);
        assert_eq!(problems, 1, "{text}");
        assert!(text.contains("quantum pin: 1024"), "{text}");
        assert!(text.contains("restart HushMic"), "{text}");
    }

    #[test]
    fn large_manual_force_quantum_is_a_problem_small_is_a_fact() {
        // Async DSP (issue #10): a small forced quantum only means more,
        // smaller memcpys — harmless. A value above the pin outgrows the
        // output margin: audio survives, latency exceeds the declared
        // figure, so the doctor must flag it.
        let mut r = healthy();
        r.forced_quantum = Some(2048);
        let (text, problems) = render(&r);
        assert_eq!(problems, 1, "{text}");
        assert!(text.contains("clock.force-quantum: 2048"), "{text}");
        assert!(text.contains("exceeds the declared value"), "{text}");

        let mut r = healthy();
        r.forced_quantum = Some(256);
        let (text, problems) = render(&r);
        assert_eq!(problems, 0, "{text}");
        assert!(text.contains("clock.force-quantum: 256"), "{text}");
    }

    #[test]
    fn capture_fed_by_a_foreign_node_is_a_problem() {
        // Issue #5's signature: chain healthy on paper, but another tool
        // (EasyEffects) re-routed the capture stream onto its own source.
        let mut r = healthy();
        r.active_mic = Some("alsa_input.usb-mic".into());
        r.capture_feeders = Some(vec!["easyeffects_source".into()]);
        let (text, problems) = render(&r);
        assert_eq!(problems, 1, "{text}");
        assert!(
            text.contains("capture fed by: easyeffects_source (expected alsa_input.usb-mic)"),
            "{text}"
        );
    }

    #[test]
    fn capture_feeder_facts_stay_quiet_when_unjudgeable() {
        // No links yet (snapshot mid-spawn), probe failure, or no chain:
        // plain facts, never a false alarm.
        let mut r = healthy();
        r.active_mic = Some("alsa_input.usb-mic".into());
        r.capture_feeders = Some(vec![]);
        let (text, problems) = render(&r);
        assert_eq!(problems, 0, "{text}");
        assert!(text.contains("capture fed by: (no links)"), "{text}");

        let mut r = healthy();
        r.capture_feeders = None;
        assert_eq!(render(&r).1, 0);

        let mut r = healthy();
        r.hushmic_present = Some(false);
        r.capture_feeders = Some(vec!["easyeffects_source".into()]);
        // instance not running / chain down: the feeder is stale info, and
        // the missing node is already the reported problem.
        let (_, problems) = render(&r);
        assert!(problems >= 1); // the node problem, not a feeder one
    }

    #[test]
    fn chain_fed_by_its_own_output_is_always_a_problem() {
        // No expectation needed: hushmic_source feeding hushmic_input is a
        // silent loop under every configuration.
        let mut r = healthy();
        r.active_mic = None;
        r.prior_default = None;
        r.capture_feeders = Some(vec!["hushmic_source".into()]);
        let (text, problems) = render(&r);
        assert_eq!(problems, 1, "{text}");
        assert!(text.contains("the chain's own output"), "{text}");
    }

    #[test]
    fn set_default_theft_is_caught_via_the_prior_default_breadcrumb() {
        // The set-default + follow-default config: the default source is
        // our own node, but the persisted pre-takeover default tells us
        // what the chain should follow — a re-routed stream is flagged.
        let mut r = healthy();
        r.active_mic = None;
        r.default_source = Some("hushmic_source".into());
        r.prior_default = Some("alsa_input.usb-mic".into());
        r.capture_feeders = Some(vec!["easyeffects_source".into()]);
        let (text, problems) = render(&r);
        assert_eq!(problems, 1, "{text}");
        assert!(
            text.contains("capture fed by: easyeffects_source (expected alsa_input.usb-mic)"),
            "{text}"
        );
    }

    #[test]
    fn set_default_users_never_get_a_false_feeder_alarm() {
        // Follow-default + set-default: the default source is our own node,
        // so there is no outside-knowable expectation — plain fact only.
        let mut r = healthy();
        r.active_mic = None;
        r.default_source = Some("hushmic_source".into());
        r.prior_default = None; // breadcrumb missing: no expectation at all
        r.capture_feeders = Some(vec!["alsa_input.usb-mic".into()]);
        let (text, problems) = render(&r);
        assert_eq!(problems, 0, "{text}");
        assert!(
            text.contains("capture fed by: alsa_input.usb-mic"),
            "{text}"
        );
    }

    #[test]
    fn latency_facts_render_and_verify() {
        let (text, problems) = render(&healthy());
        assert_eq!(problems, 0);
        assert!(
            text.contains("chain latency: 80 ms (3840 samples @ 48 kHz)"),
            "{text}"
        );
        assert!(text.contains("reported to PipeWire: yes (3840)"), "{text}");
    }

    #[test]
    fn latency_declaration_not_in_effect_is_a_problem() {
        // Supported host, chain up — but the read-back is missing or wrong:
        // the declaration is not in effect, which is exactly the bug class
        // --doctor exists to catch.
        let mut r = healthy();
        r.latency_reported = None;
        let (text, problems) = render(&r);
        assert_eq!(problems, 1, "{text}");
        let line = text.lines().find(|l| l.contains("reported to")).unwrap();
        assert!(line.starts_with("!!"), "{line}");

        let mut r = healthy();
        r.latency_reported = Some(480);
        let (text, problems) = render(&r);
        assert_eq!(problems, 1, "{text}");
        assert!(
            text.contains("480"),
            "mismatch shows the wrong value: {text}"
        );
    }

    #[test]
    fn latency_not_yet_declared_on_an_idle_chain_is_a_fact_not_a_problem() {
        // A healthy chain nobody records from is suspended, and the chain
        // declares its latency only once audio flows. Same report, same
        // exit code as a healthy recording one.
        for st in ["idle", "suspended"] {
            let mut r = healthy();
            r.chain_node_state = Some(st.into());
            r.latency_reported = None;
            let (text, problems) = render(&r);
            assert_eq!(problems, 0, "{text}");
            assert_eq!(exit_code(problems), 0);
            assert!(
                text.contains(
                    "\n  reported to PipeWire: once an app records (the chain is idle)\n"
                ),
                "{text}"
            );
            assert!(!text.contains("!!"), "{text}");
            assert!(text.ends_with("no problems found\n"), "{text}");
        }
        // As soon as an app records: running and declared.
        let (text, problems) = render(&healthy());
        assert_eq!((problems, exit_code(problems)), (0, 0), "{text}");
        assert!(
            text.contains("  reported to PipeWire: yes (3840)\n"),
            "{text}"
        );
        // Running with nothing declared is the real fault: one problem, exit 1.
        let mut r = healthy();
        assert_eq!(r.chain_node_state.as_deref(), Some("running"));
        r.latency_reported = None;
        let (text, problems) = render(&r);
        assert_eq!((problems, exit_code(problems)), (1, 1), "{text}");
        assert!(
            text.contains("\n!!   reported to PipeWire: missing (declaration not in effect)\n"),
            "{text}"
        );
        assert!(text.ends_with("1 problem(s) found\n"), "{text}");
        // An idle chain still reporting a WRONG value stays a problem.
        let mut r = healthy();
        r.chain_node_state = Some("suspended".into());
        r.latency_reported = Some(480);
        let (text, problems) = render(&r);
        assert_eq!((problems, exit_code(problems)), (1, 1), "{text}");
        assert!(text.contains("mismatch (480, declared 3840)"), "{text}");
    }

    #[test]
    fn latency_unsupported_host_is_a_plain_fact() {
        let mut r = healthy();
        r.latency_supported = false;
        r.latency_reported = None;
        let (text, problems) = render(&r);
        assert_eq!(problems, 0, "{text}");
        assert!(text.contains("no (PipeWire 1.6+ required)"), "{text}");
    }

    #[test]
    fn latency_readback_skipped_without_a_chain() {
        let mut r = healthy();
        r.hushmic_present = Some(false);
        r.enabled = false; // absent node while disabled is a plain fact
        r.latency_reported = None;
        let (text, problems) = render(&r);
        assert_eq!(problems, 0, "{text}");
        assert!(text.contains("(chain not running)"), "{text}");
    }

    #[test]
    fn healthy_report_has_no_problems() {
        let (text, problems) = render(&healthy());
        assert_eq!(problems, 0);
        assert!(text.contains("no problems found"), "{text}");
        assert!(!text.contains("!!"), "{text}");
        // Spot-check the facts are all present.
        for needle in [
            "0.3.0",
            "prefix install (/usr/local)",
            "1.2.0",
            "dpdfnet8_48khz_hr",
            "RODE NT-USB",
            "libdpdfnet_ladspa.so",
            "pw-dump",
            "chain up",
            "per-mic profiles: 1",
            "settings: RODE NT-USB profile",
        ] {
            assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
        }
    }

    #[test]
    fn settings_line_says_whose_settings_apply() {
        let mut r = healthy();
        r.profile = None;
        let (text, problems) = render(&r);
        assert_eq!(problems, 0);
        assert!(text.contains("  settings: defaults\n"), "{text}");
    }

    #[test]
    fn missing_asset_is_a_problem() {
        let mut r = healthy();
        r.assets[0].exists = false;
        let (text, problems) = render(&r);
        assert_eq!(problems, 1);
        assert!(text.contains("1 problem(s) found"), "{text}");
        // The failing line itself carries the marker.
        let line = text
            .lines()
            .find(|l| l.contains("libdpdfnet_ladspa.so"))
            .unwrap();
        assert!(line.starts_with("!!"), "{line}");
    }

    #[test]
    fn unreachable_pipewire_is_a_problem() {
        let mut r = healthy();
        r.pw_version = None;
        let (text, problems) = render(&r);
        assert_eq!(problems, 1);
        let line = text.lines().find(|l| l.contains("pipewire")).unwrap();
        assert!(line.starts_with("!!"), "{line}");
        assert!(line.contains("unavailable"), "{line}");
    }

    #[test]
    fn missing_command_is_a_problem() {
        let mut r = healthy();
        r.commands.push(("pw-metadata", false));
        let (_, problems) = render(&r);
        assert_eq!(problems, 1);
    }

    #[test]
    fn absent_node_is_a_problem_only_with_running_enabled_instance() {
        let mut r = healthy();
        r.hushmic_present = Some(false);
        let (text, problems) = render(&r);
        assert_eq!(problems, 1, "{text}");

        r.instance_running = false;
        let (text, problems) = render(&r);
        assert_eq!(problems, 0, "{text}");

        r.instance_running = true;
        r.enabled = false;
        let (text, problems) = render(&r);
        assert_eq!(problems, 0, "{text}");
    }

    #[test]
    fn several_problems_are_all_counted() {
        let mut r = healthy();
        r.pw_version = None;
        r.assets[0].exists = false;
        r.commands.push(("pw-play", false));
        let (text, problems) = render(&r);
        assert_eq!(problems, 3);
        assert!(text.contains("3 problem(s) found"), "{text}");
    }

    #[test]
    fn empty_sources_render_without_trailing_parens() {
        let mut r = healthy();
        r.sources = Some(vec![]);
        let (text, _) = render(&r);
        assert!(text.contains("sources: 0\n"), "{text}");
    }

    #[test]
    fn missing_log_renders_a_note_not_a_problem() {
        let mut r = healthy();
        r.log_tail = None;
        let (text, problems) = render(&r);
        assert_eq!(problems, 0);
        assert!(text.contains("no log"), "{text}");
    }

    #[test]
    fn install_type_classification() {
        // Sandbox/bundle formats win over any path inference.
        assert_eq!(install_type(true, false, Some("/usr")), "AppImage");
        assert_eq!(install_type(false, true, Some("/app")), "Flatpak");
        // Plain prefixes: /usr = distro package, others named as-is.
        assert_eq!(
            install_type(false, false, Some("/usr")),
            "system package (/usr)"
        );
        assert_eq!(
            install_type(false, false, Some("/usr/local")),
            "prefix install (/usr/local)"
        );
        // target/release & co: no <p>/bin layout.
        assert_eq!(
            install_type(false, false, None),
            "development build (no install prefix)"
        );
    }
}
