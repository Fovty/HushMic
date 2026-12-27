//! Shared diagnostics: `hushmic --doctor` and the window's "Copy
//! diagnostics" button (Settings › About) both render the same plain-text
//! report.
//! Read-only probes, no audio, no network; everything in the report is
//! safe to paste into a public issue (device/model names only).
//!
//! Split: probe functions fill a [`Report`] (I/O), [`render`] turns it
//! into text + a problem count (pure — what the unit tests exercise).

/// One resolved asset path (plugin / model / ONNX Runtime).
pub struct AssetFact {
    pub what: &'static str,
    pub path: String,
    pub exists: bool,
    /// HushMic does without it here: missing is no problem.
    pub spare: bool,
}

/// Every fact the report prints. `Option` = the probe could not run
/// (rendered as `unavailable`, counted as a problem only where noted).
pub struct Report {
    pub version: String,
    pub install_type: String,
    /// None = pw-dump/daemon unreachable (problem).
    pub pw_version: Option<String>,
    /// A Flatpak, and that version is too old for it (problem).
    pub pw_too_old: bool,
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
    /// An engine that is installed runs on this processor.
    pub processor_fits: bool,
    /// Else an ONNX Runtime helps, which can be installed (not in a Flatpak).
    pub takes_onnx: bool,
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
    /// "Set as default microphone" makes our own node the default.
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
    let asset = |what, path: std::path::PathBuf| AssetFact {
        what,
        exists: path.exists(),
        path: path.display().to_string(),
        spare: false,
    };
    let capture_feeders =
        crate::pipewire::pw_dump().map(|d| crate::pipewire::parse_feeders(&d, "hushmic_input"));
    // the mic in use, by name: what feeds the capture, else what a chain
    // started now runs on (UX panel round 2, A9). One that is not plugged
    // in now is named as the running instance last saw it (A115 N-D1).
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
    let pw_version = dump
        .as_deref()
        .and_then(crate::pipewire::parse_core_version);
    Report {
        version: env!("CARGO_PKG_VERSION").into(),
        install_type: install_type(
            std::env::var_os("APPIMAGE").is_some(),
            crate::sandbox::is_flatpak(),
            prefix.as_ref().and_then(|p| p.to_str()),
        ),
        pw_too_old: pw_version.as_deref().is_some_and(|v| {
            crate::sandbox::is_flatpak() && crate::pipewire::too_old_for_flatpak(v)
        }),
        pw_version,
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
            asset("LADSPA plugin", paths.plugin_so.clone()),
            asset("model file", paths.model_file(&profile.model)),
            AssetFact {
                spare: paths.fits_processor() || !crate::controller::takes_onnx(),
                ..asset("ONNX Runtime", paths.dylib.clone())
            },
        ],
        processor_fits: paths.fits_processor(),
        takes_onnx: crate::controller::takes_onnx(),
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

/// `--doctor`'s exit code for a problem count from [`render`]: 0 when
/// nothing is wrong, 1 otherwise (warnings never count).
pub fn exit_code(problems: usize) -> i32 {
    if problems == 0 {
        0
    } else {
        1
    }
}

/// Render the report: plain `key: value` text, failing checks prefixed
/// `!!`, last line the problem summary. Returns (text, problem count);
/// `--doctor` exits with [`exit_code`] of the count.
impl Report {
    /// The running instance's version when it is not this command's.
    fn other_version(&self) -> Option<&str> {
        self.instance_version
            .as_deref()
            .filter(|v| self.instance_running && *v != self.version)
    }
}

/// The `version` of a `status --json` answer.
fn instance_version_of(status: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(status)
        .ok()?
        .get("version")?
        .as_str()
        .map(str::to_owned)
}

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
        Some(v) if r.pw_too_old => line(
            &mut out,
            true,
            format!(
                "pipewire: {v}, too old for the Flatpak, which needs 0.3.72 or newer: use \
                 another package of HushMic"
            ),
        ),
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
        // default — except when the default is our own node ("Set as
        // default microphone" on), where the persisted pre-takeover default
        // is what the chain follows. No expectation = plain fact.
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
        let state = match (a.exists, a.spare) {
            (true, _) => "ok",
            (false, true) if !r.processor_fits => "not in the Flatpak",
            (false, true) => "not installed, not needed here",
            (false, false) => "MISSING",
        };
        line(
            &mut out,
            !a.exists && !a.spare,
            format!("  {}: {} ({state})", a.what, a.path),
        );
    }
    if !r.processor_fits && r.takes_onnx {
        out.push_str(
            "  this processor lacks AVX2 or FMA: HushMic's native engine can't run on it, \
             ONNX Runtime could\n",
        );
    } else if !r.processor_fits {
        line(
            &mut out,
            true,
            "  this processor lacks AVX2 or FMA, which the Flatpak needs: use another \
             package of HushMic"
                .into(),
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

/// A microphone's display name: as PipeWire lists it, else as the running
/// instance names it (`names`: node name and display name, from its
/// `status --json`), else its node name. Pure.
pub fn mic_display_name(
    sources: Option<&[crate::pipewire::Source]>,
    names: &[(String, String)],
    node: &str,
) -> String {
    sources
        .and_then(|v| crate::pipewire::description_of(v, node))
        .or_else(|| {
            names
                .iter()
                .find(|(n, _)| n == node)
                .map(|(_, d)| d.as_str())
        })
        .unwrap_or(node)
        .to_string()
}

/// The running instance's names for its chosen and active microphones
/// (node name, display name), from its `status --json`. Pure.
pub fn parse_mic_names(json: &str) -> Vec<(String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let mic = &v["mic"];
    [("configured", "configured_name"), ("active", "active_name")]
        .iter()
        .filter_map(|(n, d)| {
            Some((
                mic[n].as_str()?.to_string(),
                mic[d].as_str().filter(|d| !d.is_empty())?.to_string(),
            ))
        })
        .collect()
}

/// The `active mic:` words: the mic in use and why when it is not the
/// one chosen, by display name, in `status`'s words ("USB Mic (fallback;
/// Headset is unplugged)", UX panel round 2, A9). Pure.
pub fn active_words(
    preferred: Option<&str>,
    in_use: Option<&str>,
    missing: bool,
    name: &dyn Fn(&str) -> String,
) -> String {
    let p = preferred.map(name);
    let a = in_use.map(name);
    crate::control::mic_words(p.as_deref(), a.as_deref(), missing)
}

/// The last `n` lines of `text` (all of it when shorter).
pub fn tail(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let start = lines.len().saturating_sub(n);
    lines[start..].concat()
}

/// Hard cap on the filter-chain log: a pathologically chatty child must
/// not fill a disk. Reached → one `[log capped]` marker, appends stop
/// (stderr forwarding continues).
pub const LOG_CAP_BYTES: u64 = 256 * 1024;

/// Where the filter-chain child's stderr is persisted so `--doctor` and
/// the window's Copy diagnostics (separate processes — and post-mortem runs after a
/// crash) can include its tail.
pub fn log_path() -> std::path::PathBuf {
    log_path_of(Chain::Mic)
}

/// [`log_path`] for either chain: each has its own log, so a speakers
/// chain's output never truncates the microphone's.
pub fn log_path_of(chain: Chain) -> std::path::PathBuf {
    let dirs = directories::ProjectDirs::from("io", "hushmic", "hushmic").expect("home");
    dirs.state_dir()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| dirs.data_local_dir().to_path_buf())
        .join(match chain {
            Chain::Mic => "filter-chain.log",
            Chain::Speakers => "filter-chain-speakers.log",
        })
}

/// Which of HushMic's two filter-chain processes something belongs to:
/// the microphone's, or the speakers cleaner's. Each reports its engine
/// tier, inference lines and generations on its own, so one chain's tee
/// can never change what the other shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Chain {
    Mic,
    Speakers,
}

/// Tee the filter-chain child's stderr: every line goes to our own stderr
/// unchanged (today's visible behavior) AND is appended to `log`, which is
/// created/truncated here — each chain spawn starts a fresh log. The
/// thread exits when the pipe closes.
pub fn spawn_stderr_tee(
    reader: impl std::io::Read + Send + 'static,
    log: std::path::PathBuf,
    chain: Chain,
    generation: u64,
) -> std::thread::JoinHandle<()> {
    tee_of(reader, log, LOG_CAP_BYTES, chain, generation)
}

/// The engine tier the running chain reports (issue #14). The plugin writes
/// one contract line per transition to stderr (`[dpdfnet-ladspa] engine:
/// <word> ...`); the tee below is the only reader, and this atomic is the
/// only channel from a `module-filter-chain` plugin to the app. Serialized
/// as its word (the window's `AppState`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineTier {
    Quality,
    Light,
    Passthrough,
}

impl EngineTier {
    pub fn word(self) -> &'static str {
        match self {
            EngineTier::Quality => "quality",
            EngineTier::Light => "light",
            EngineTier::Passthrough => "passthrough",
        }
    }
}

/// The reported tier and the chain generation that reported it in one
/// word: the low 8 bits hold the tier code (0 = nothing reported), the
/// rest the generation. Packing them means a tee left over from a killed
/// chain cannot land its last line on top of the fresh chain's tier: its
/// generation no longer matches and the store is dropped. Joining that tee
/// is best effort (`Controller::disable` waits a couple of seconds), so
/// this cannot rest on the join.
static ENGINE_TIER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// The same word for the speakers chain.
static SPEAKERS_TIER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn tier_slot(chain: Chain) -> &'static std::sync::atomic::AtomicU64 {
    match chain {
        Chain::Mic => &ENGINE_TIER,
        Chain::Speakers => &SPEAKERS_TIER,
    }
}

fn tier_code(t: EngineTier) -> u64 {
    match t {
        EngineTier::Quality => 1,
        EngineTier::Light => 2,
        EngineTier::Passthrough => 3,
    }
}

/// The microphone chain's tier.
pub fn engine_tier() -> Option<EngineTier> {
    engine_tier_of(Chain::Mic)
}

pub fn engine_tier_of(chain: Chain) -> Option<EngineTier> {
    match tier_slot(chain).load(std::sync::atomic::Ordering::Acquire) & 0xff {
        1 => Some(EngineTier::Quality),
        2 => Some(EngineTier::Light),
        3 => Some(EngineTier::Passthrough),
        _ => None,
    }
}

/// Retire the current chain's reporting: the tier is forgotten and every
/// tee started under an earlier generation is ignored from here on. Called
/// before a chain spawn (the returned token is what that chain's tee
/// reports under) and on disable (where the token is dropped). Only the
/// main thread calls this, in step with enable/disable.
pub fn new_engine_generation() -> u64 {
    new_engine_generation_of(Chain::Mic)
}

/// The tier slots are process-global: the tests that move them, or drop a
/// [`crate::controller::Controller`] (which retires its chain's), run one at
/// a time.
#[cfg(test)]
pub(crate) fn tier_tests() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// [`new_engine_generation`] for either chain: the two count apart.
pub fn new_engine_generation_of(chain: Chain) -> u64 {
    let slot = tier_slot(chain);
    let mut cur = slot.load(std::sync::atomic::Ordering::Acquire);
    loop {
        let next = ((cur >> 8) + 1) << 8;
        match slot.compare_exchange_weak(
            cur,
            next,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        ) {
            Ok(_) => return next >> 8,
            Err(c) => cur = c,
        }
    }
}

/// The current chain's generation: it changes on every chain spawn and
/// every stop, so anything measured on an older chain can tell it is stale.
pub fn engine_generation() -> u64 {
    engine_generation_of(Chain::Mic)
}

pub fn engine_generation_of(chain: Chain) -> u64 {
    tier_slot(chain).load(std::sync::atomic::Ordering::Acquire) >> 8
}

/// Called (from the tee thread) whenever the reported tier changes: the
/// daemon wakes its main loop with it so the window hears within moments,
/// not at the next tick. Set once.
static ENGINE_WAKE: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

pub fn on_engine_change(wake: impl Fn() + Send + Sync + 'static) {
    let _ = ENGINE_WAKE.set(Box::new(wake));
}

/// Record a tier on behalf of `generation`. A retired tee's line is
/// dropped: the value it carries describes a chain that is already gone.
#[cfg(test)]
fn store_engine_tier(generation: u64, t: EngineTier) {
    store_engine_tier_of(Chain::Mic, generation, t)
}

fn store_engine_tier_of(chain: Chain, generation: u64, t: EngineTier) {
    let slot = tier_slot(chain);
    let want = (generation << 8) | tier_code(t);
    let mut cur = slot.load(std::sync::atomic::Ordering::Acquire);
    while cur >> 8 == generation {
        match slot.compare_exchange_weak(
            cur,
            want,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        ) {
            Ok(_) => {
                if cur != want {
                    if let Some(wake) = ENGINE_WAKE.get() {
                        wake();
                    }
                }
                return;
            }
            Err(c) => cur = c,
        }
    }
}

/// The contract head is `[dpdfnet-ladspa] engine: <word>` followed by a
/// space, a newline or the end of the line; anything else (a torn line, a
/// foreign message) is ignored.
///
/// The head is looked for anywhere in the line, not only at the start: the
/// chain host and the plugin share one stderr, so a line the tee reads can
/// begin with the tail of somebody else's write. The last occurrence wins,
/// because a line that carries two heads carries the older report first.
pub fn parse_engine_line(line: &[u8]) -> Option<EngineTier> {
    const HEAD: &[u8] = b"[dpdfnet-ladspa] engine: ";
    let head_at = (0..line.len().saturating_sub(HEAD.len()) + 1)
        .rev()
        .find(|&i| line[i..].starts_with(HEAD))?;
    let rest = &line[head_at + HEAD.len()..];
    let end = rest
        .iter()
        .position(|&b| b == b' ' || b == b'\n' || b == b'\r')
        .unwrap_or(rest.len());
    match &rest[..end] {
        b"quality" => Some(EngineTier::Quality),
        b"light" => Some(EngineTier::Light),
        b"passthrough" => Some(EngineTier::Passthrough),
        _ => None,
    }
}

/// What the plugin runs one model on (issue #18), from its contract line
/// `[dpdfnet-ladspa] inference: <engine>[ (<reason>)] for <model>`, e.g.
/// `native w7a8 avx2` or `onnx (native weights not installed (...))`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inference {
    pub model: String,
    pub engine: String,
    /// Why ONNX runs; None for a native engine.
    pub reason: Option<String>,
}

impl std::fmt::Display for Inference {
    /// The plugin's own wording, without the head.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.reason {
            Some(r) => write!(f, "{} ({r}) for {}", self.engine, self.model),
            None => write!(f, "{} for {}", self.engine, self.model),
        }
    }
}

/// Parse an inference contract line. Like the tier line, the head is found
/// anywhere in the line (a torn line can start with someone else's
/// write) and the last occurrence wins.
pub fn parse_inference_line(line: &[u8]) -> Option<Inference> {
    const HEAD: &[u8] = b"[dpdfnet-ladspa] inference: ";
    let head_at = (0..line.len().saturating_sub(HEAD.len()) + 1)
        .rev()
        .find(|&i| line[i..].starts_with(HEAD))?;
    let rest = std::str::from_utf8(&line[head_at + HEAD.len()..]).ok()?;
    let rest = rest.trim_end_matches(['\n', '\r']);
    // `<engine> for <model>` or `<engine> (<reason>) for <model>`: the
    // engine has no parentheses and the reason's are balanced, so the
    // model is whatever follows the first " for " outside them (a model
    // id may contain spaces or the word "for"; a reason may say "for").
    let (engine, reason, model) = match rest.split_once(" (") {
        Some((e, r)) if !e.contains(" for ") => {
            let mut depth = 1usize;
            let close = r.char_indices().find_map(|(i, c)| {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                (depth == 0).then_some(i)
            })?;
            let model = r[close + 1..].strip_prefix(" for ")?;
            (e, Some(r[..close].to_string()), model)
        }
        _ => {
            let (e, m) = rest.split_once(" for ")?;
            (e, None, m)
        }
    };
    if model.trim().is_empty() {
        return None;
    }
    if engine.is_empty() {
        return None;
    }
    Some(Inference {
        model: model.to_string(),
        engine: engine.to_string(),
        reason,
    })
}

/// The running chain's inference lines, one per model, stamped with the
/// generation that reported them (the same generations as the tier: a
/// retired chain's entries are simply never read again).
static INFERENCE: std::sync::Mutex<(u64, Vec<Inference>)> = std::sync::Mutex::new((0, Vec::new()));
static SPEAKERS_INFERENCE: std::sync::Mutex<(u64, Vec<Inference>)> =
    std::sync::Mutex::new((0, Vec::new()));

fn inference_slot(chain: Chain) -> &'static std::sync::Mutex<(u64, Vec<Inference>)> {
    match chain {
        Chain::Mic => &INFERENCE,
        Chain::Speakers => &SPEAKERS_INFERENCE,
    }
}

#[cfg(test)]
fn store_inference(generation: u64, i: Inference) {
    store_inference_of(Chain::Mic, generation, i)
}

fn store_inference_of(chain: Chain, generation: u64, i: Inference) {
    let mut g = inference_slot(chain)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if generation != engine_generation_of(chain) {
        return;
    }
    if g.0 != generation {
        *g = (generation, Vec::new());
    }
    g.1.retain(|old| old.model != i.model);
    g.1.push(i);
}

/// What the running chain reports running `model` on; None before the
/// plugin said so (or with a plugin that predates the line).
pub fn inference_for(model: &str) -> Option<Inference> {
    inference_for_of(Chain::Mic, model)
}

pub fn inference_for_of(chain: Chain, model: &str) -> Option<Inference> {
    let g = inference_slot(chain)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if g.0 != engine_generation_of(chain) {
        return None;
    }
    g.1.iter().find(|i| i.model == model).cloned()
}

/// The engine worker's last scheduling line in a log: Ok("10 (rtkit)"),
/// Err("EPERM") for "not available (EPERM)".
pub fn worker_rt_from_log(text: &str) -> Option<Result<String, String>> {
    const HEAD: &str = "[dpdfnet-ladspa] worker: realtime priority ";
    let rest = text
        .lines()
        .rev()
        .find_map(|l| Some(&l[l.rfind(HEAD)? + HEAD.len()..]))?;
    Some(match rest.strip_prefix("not available") {
        Some(why) => Err(why
            .trim()
            .trim_start_matches('(')
            .trim_end_matches(')')
            .to_string()),
        None => Ok(rest.trim().to_string()),
    })
}

/// The last `engine: TIER (cost N)` line in a log.
pub fn engine_cost_from_log(text: &str) -> Option<(String, f32)> {
    const HEAD: &str = "[dpdfnet-ladspa] engine: ";
    text.lines().rev().find_map(|l| {
        let rest = &l[l.rfind(HEAD)? + HEAD.len()..];
        let (tier, cost) = rest.split_once(" (cost ")?;
        let cost: f32 = cost.strip_suffix(')')?.parse().ok()?;
        Some((tier.to_string(), cost))
    })
}

/// Every model's last inference line in a log, in first-seen order.
pub fn inference_from_log(text: &str) -> Vec<Inference> {
    let mut out: Vec<Inference> = Vec::new();
    for line in text.lines() {
        if let Some(i) = parse_inference_line(line.as_bytes()) {
            match out.iter_mut().find(|o| o.model == i.model) {
                Some(o) => *o = i,
                None => out.push(i),
            }
        }
    }
    out
}

#[cfg(test)]
fn tee_with_cap(
    reader: impl std::io::Read + Send + 'static,
    log: std::path::PathBuf,
    cap: u64,
    generation: u64,
) -> std::thread::JoinHandle<()> {
    tee_of(reader, log, cap, Chain::Mic, generation)
}

fn tee_of(
    reader: impl std::io::Read + Send + 'static,
    log: std::path::PathBuf,
    cap: u64,
    chain: Chain,
    generation: u64,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        use std::io::{BufRead, BufReader, Write};
        // Best-effort: a failed log open must not lose the stderr
        // forwarding (and must never take the audio chain down).
        if let Some(d) = log.parent() {
            let _ = std::fs::create_dir_all(d);
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700));
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&log)
            .ok();
        let mut written = 0u64;
        let mut capped = false;
        let mut reader = BufReader::new(reader);
        let mut line = Vec::new();
        let mut said = Vec::new();
        // read_until, not lines(): the child's output is not guaranteed
        // UTF-8, and raw bytes must pass through unmangled.
        while {
            line.clear();
            matches!(reader.read_until(b'\n', &mut line), Ok(n) if n > 0)
        } {
            if let Some(t) = parse_engine_line(&line) {
                store_engine_tier_of(chain, generation, t);
            }
            if let Some(i) = parse_inference_line(&line) {
                store_inference_of(chain, generation, i);
                // the plugin says it again each time PipeWire sets it up
                // anew (a consumer after idle): once is the news
                if said_before(&mut said, &line) {
                    continue;
                }
            }
            let _ = std::io::stderr().write_all(&line);
            if let Some(f) = file.as_mut() {
                if written + line.len() as u64 <= cap {
                    if f.write_all(&line).is_ok() {
                        written += line.len() as u64;
                    }
                } else if !capped {
                    capped = true;
                    let _ = f.write_all(b"[log capped]\n");
                }
            }
        }
    })
}

/// `line` (an inference line) was already said by this chain: the same
/// bytes, line end aside. Remembers it otherwise.
fn said_before(said: &mut Vec<Vec<u8>>, line: &[u8]) -> bool {
    let body = line.strip_suffix(b"\n").unwrap_or(line).to_vec();
    if said.contains(&body) {
        return true;
    }
    said.push(body);
    false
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

    #[test]
    fn an_inference_line_is_said_once_per_chain() {
        let mut said = Vec::new();
        let q = b"[dpdfnet-ladspa] inference: native w7a8 avx2 for q\n";
        let l = b"[dpdfnet-ladspa] inference: native w7a8 avx2 for l\n";
        assert!(!said_before(&mut said, q));
        assert!(!said_before(&mut said, l), "another model is news");
        assert!(said_before(&mut said, q));
        assert!(said_before(&mut said, &q[..q.len() - 1]), "line end aside");

        // the tee drops the repeat (log and stderr alike), and only that
        let dir = std::env::temp_dir().join(format!("hushmic-said-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("tee-said.log");
        let qz = "[dpdfnet-ladspa] inference: native fp32 for zq\n";
        let lz = "[dpdfnet-ladspa] inference: native fp32 for zl\n";
        let other = "[dpdfnet-ladspa] something else\n";
        let input = format!("{qz}{other}{qz}{lz}{other}{qz}");
        tee_with_cap(
            std::io::Cursor::new(input.into_bytes()),
            log.clone(),
            LOG_CAP_BYTES,
            0,
        )
        .join()
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            format!("{qz}{other}{lz}{other}")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn healthy() -> Report {
        Report {
            version: "0.3.0".into(),
            install_type: "prefix install (/usr/local)".into(),
            pw_version: Some("1.2.0".into()),
            pw_too_old: false,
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
                spare: false,
            }],
            processor_fits: true,
            takes_onnx: true,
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
    fn inference_lines_parse_with_and_without_a_reason() {
        assert_eq!(
            parse_inference_line(
                b"[dpdfnet-ladspa] inference: native w7a8 avx2 for dpdfnet8_48khz_hr\n"
            ),
            Some(Inference {
                model: "dpdfnet8_48khz_hr".into(),
                engine: "native w7a8 avx2".into(),
                reason: None,
            })
        );
        let i = parse_inference_line(
            b"[pw] xrun[dpdfnet-ladspa] inference: onnx (native weights not installed \
              (/usr/share/hushmic/models/dpdfnet2_48khz_hr.weights.f32)) for dpdfnet2_48khz_hr\r\n",
        )
        .unwrap();
        assert_eq!(i.engine, "onnx");
        assert_eq!(i.model, "dpdfnet2_48khz_hr");
        assert_eq!(
            i.reason.as_deref(),
            Some("native weights not installed (/usr/share/hushmic/models/dpdfnet2_48khz_hr.weights.f32)")
        );
        // A reason may itself say "for".
        let i = parse_inference_line(
            b"[dpdfnet-ladspa] inference: onnx (CPU lacks AVX2/FMA for the native engine) for m\n",
        )
        .unwrap();
        assert_eq!(
            i.reason.as_deref(),
            Some("CPU lacks AVX2/FMA for the native engine")
        );
        assert_eq!(
            i.to_string(),
            "onnx (CPU lacks AVX2/FMA for the native engine) for m"
        );
        // A model id with spaces, or with "for" in it.
        let i = parse_inference_line(
            b"[dpdfnet-ladspa] inference: onnx (no native build of this model file) for my model for calls\n",
        )
        .unwrap();
        assert_eq!(i.model, "my model for calls");
        assert_eq!(
            i.reason.as_deref(),
            Some("no native build of this model file")
        );
        let i = parse_inference_line(b"[dpdfnet-ladspa] inference: native w7a8 avx2 for a b\n")
            .unwrap();
        assert_eq!(
            (i.engine.as_str(), i.model.as_str()),
            ("native w7a8 avx2", "a b")
        );
        for torn in [
            &b"[dpdfnet-ladspa] inference: native w7a8 avx2"[..],
            b"[dpdfnet-ladspa] inference: native w7a8 avx2 for \n",
            b"[dpdfnet-ladspa] inference: onnx (no close for m\n",
            b"[dpdfnet-ladspa] engine: quality (cost 0.42)\n",
            b"inference: native w7a8 avx2 for m\n",
        ] {
            assert_eq!(
                parse_inference_line(torn),
                None,
                "{}",
                String::from_utf8_lossy(torn)
            );
        }
        // The two contracts never read each other's lines.
        assert_eq!(
            parse_engine_line(b"[dpdfnet-ladspa] inference: native w7a8 avx2 for m\n"),
            None
        );
    }

    #[test]
    fn the_log_keeps_each_models_last_inference_line() {
        let log = "[dpdfnet-ladspa] inference: native w7a8 avx2 for q\n\
                   [dpdfnet-ladspa] inference: onnx (requested) for l\n\
                   [dpdfnet-ladspa] engine: quality (cost 0.30)\n\
                   [dpdfnet-ladspa] inference: onnx (requested) for q\n";
        let v = inference_from_log(log);
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].model.as_str(), v[0].engine.as_str()), ("q", "onnx"));
        assert_eq!(v[1].model, "l");
        assert!(inference_from_log("[hushmic] chain up\n").is_empty());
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

    /// UX panel round 2, A9: the doctor names the mic in use as `status`
    /// does, and warns while the preferred one is unplugged.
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
        // A115 N-D1: unplugged, it is not in PipeWire's list; the running
        // instance's name for it stands in for its node name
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
    fn the_worker_and_cost_lines_are_read_from_the_log() {
        let log = "[dpdfnet-ladspa] worker: realtime priority not available (EPERM)\n\
                   [dpdfnet-ladspa] engine: quality (cost 0.30)\n\
                   [dpdfnet-ladspa] engine: passthrough (cpu overloaded, lag 4 hops)\n\
                   [dpdfnet-ladspa] engine: light (cost 0.21)\n\
                   [pw] x[dpdfnet-ladspa] worker: realtime priority 10 (rtkit)\n";
        assert_eq!(worker_rt_from_log(log), Some(Ok("10 (rtkit)".into())));
        assert_eq!(engine_cost_from_log(log), Some(("light".into(), 0.21)));
        assert_eq!(
            worker_rt_from_log(
                "[dpdfnet-ladspa] worker: realtime priority not available (EPERM)\n"
            ),
            Some(Err("EPERM".into()))
        );
        assert_eq!(worker_rt_from_log("nothing\n"), None);
        assert_eq!(
            engine_cost_from_log("[dpdfnet-ladspa] engine: passthrough (x)\n"),
            None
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
        // The workstation report: a healthy chain nobody records from is
        // suspended, and the chain declares its latency only once audio
        // flows. Same report, same exit code as a healthy recording one.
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
    fn a_missing_onnx_runtime_is_a_problem_only_for_an_old_processor() {
        let mut r = healthy();
        r.assets.push(AssetFact {
            what: "ONNX Runtime",
            path: "/app/lib/hushmic/libonnxruntime.so".into(),
            exists: false,
            spare: true,
        });
        let (text, problems) = render(&r);
        assert_eq!(problems, 0, "{text}");
        assert!(
            text.contains("libonnxruntime.so (not installed, not needed here)\n"),
            "{text}"
        );
        assert!(!text.contains("AVX2"), "{text}");

        r.assets.last_mut().unwrap().spare = false;
        r.processor_fits = false;
        let (text, problems) = render(&r);
        assert_eq!(problems, 1, "{text}");
        assert!(text.contains("libonnxruntime.so (MISSING)\n"), "{text}");
        assert!(text.contains("this processor lacks AVX2"), "{text}");

        // the Flatpak has none, and none can be added
        r.assets.last_mut().unwrap().spare = true;
        r.takes_onnx = false;
        let (text, problems) = render(&r);
        assert_eq!(problems, 1, "{text}");
        assert!(
            text.contains("libonnxruntime.so (not in the Flatpak)\n"),
            "{text}"
        );
        assert!(text.contains("\n!!   this processor lacks AVX2"), "{text}");
        assert!(text.contains("use another package of HushMic\n"), "{text}");
    }

    #[test]
    fn a_pipewire_too_old_for_the_flatpak_is_a_problem() {
        let mut r = healthy();
        r.pw_version = Some("0.3.65".into());
        assert_eq!(render(&r).1, 0);
        r.pw_too_old = true;
        let (text, problems) = render(&r);
        assert_eq!(problems, 1, "{text}");
        let line = text.lines().find(|l| l.contains("pipewire: ")).unwrap();
        assert!(line.starts_with("!!") && line.contains("0.3.65, too old for the Flatpak"));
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
    fn tee_writes_lines_and_truncates_the_previous_log() {
        let dir = std::env::temp_dir().join(format!("hushmic-diag-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("tee-basic.log");
        std::fs::write(&log, "stale content from the previous spawn\n").unwrap();
        let handle = tee_with_cap("one\ntwo\n".as_bytes(), log.clone(), LOG_CAP_BYTES, 0);
        handle.join().unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "one\ntwo\n");
        // The log's directory is private, like the mictest recording dir.
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "log dir mode {mode:o}");
    }

    #[test]
    fn tee_caps_the_log_with_a_marker() {
        let dir = std::env::temp_dir().join(format!("hushmic-diag-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("tee-cap.log");
        // 5 lines of 11 bytes; cap 25 fits two of them.
        let input = "0123456789\n".repeat(5);
        let handle = tee_with_cap(std::io::Cursor::new(input.into_bytes()), log.clone(), 25, 0);
        handle.join().unwrap();
        let got = std::fs::read_to_string(&log).unwrap();
        assert!(got.ends_with("[log capped]\n"), "{got:?}");
        assert_eq!(got.matches("0123456789").count(), 2, "{got:?}");
    }

    #[test]
    fn tee_survives_non_utf8_bytes() {
        let dir = std::env::temp_dir().join(format!("hushmic-diag-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("tee-raw.log");
        let handle = tee_with_cap(
            std::io::Cursor::new(vec![0xff, 0xfe, b'\n']),
            log.clone(),
            LOG_CAP_BYTES,
            0,
        );
        handle.join().unwrap();
        assert_eq!(std::fs::read(&log).unwrap(), vec![0xff, 0xfe, b'\n']);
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

    #[test]
    fn tail_returns_last_lines() {
        assert_eq!(tail("a\nb\nc\nd\n", 2), "c\nd\n");
        assert_eq!(tail("a\nb\n", 5), "a\nb\n");
        assert_eq!(tail("", 3), "");
        // No trailing newline on the input: preserved as-is.
        assert_eq!(tail("a\nb\nc", 2), "b\nc");
    }

    #[test]
    fn engine_lines_parse_by_head_only() {
        use super::{parse_engine_line, EngineTier};
        assert_eq!(
            parse_engine_line(
                b"[dpdfnet-ladspa] engine: light (cpu tight, 9.2 ms per 10 ms hop)\n"
            ),
            Some(EngineTier::Light)
        );
        assert_eq!(
            parse_engine_line(
                b"[dpdfnet-ladspa] engine: passthrough (cpu overloaded, lag 3 hops)\n"
            ),
            Some(EngineTier::Passthrough)
        );
        assert_eq!(
            parse_engine_line(b"[dpdfnet-ladspa] engine: quality (cost 0.42)\n"),
            Some(EngineTier::Quality)
        );
        assert_eq!(
            parse_engine_line(b"[dpdfnet-ladspa] engine: quality"),
            Some(EngineTier::Quality)
        );
        // Torn by another writer, unrelated, or the worker line: ignored.
        assert_eq!(
            parse_engine_line(b"[dpdfnet-ladspa] engine: li[pw] xrun\n"),
            None
        );
        assert_eq!(
            parse_engine_line(b"[dpdfnet-ladspa] worker: realtime priority 10\n"),
            None
        );
        assert_eq!(parse_engine_line(b"engine: light\n"), None);
        // Another writer's unterminated line in front of an intact
        // contract line: the report is still read.
        assert_eq!(
            parse_engine_line(b"[pw] xrun of 12 ms[dpdfnet-ladspa] engine: passthrough (cpu overloaded, lag 3 hops)\n"),
            Some(EngineTier::Passthrough)
        );
        // Two heads in one line: the later report is the current one.
        assert_eq!(
            parse_engine_line(
                b"[dpdfnet-ladspa] engine: passthrough[dpdfnet-ladspa] engine: light\n"
            ),
            Some(EngineTier::Light)
        );
        // Shorter than the head: no panic, no match.
        assert_eq!(parse_engine_line(b"e\n"), None);
        assert_eq!(parse_engine_line(b""), None);
    }

    #[test]
    fn a_retired_tee_cannot_overwrite_the_next_chain() {
        let _g = tier_tests();
        // Sequential, so it asserts the rule rather than racing on it:
        // the generation a tee reports under is the only thing that
        // decides, no matter when its line arrives.
        let old_gen = new_engine_generation();
        store_engine_tier(old_gen, EngineTier::Quality);
        assert_eq!(engine_tier(), Some(EngineTier::Quality));
        // The chain is replaced: a new generation, nothing reported yet.
        let new_gen = new_engine_generation();
        assert_ne!(old_gen, new_gen);
        assert_eq!(engine_tier(), None);
        // The old tee drains its last line now.
        store_engine_tier(old_gen, EngineTier::Passthrough);
        assert_eq!(engine_tier(), None, "a retired tee wrote the live tier");
        // The new chain reports, and the old tee still cannot take it back.
        store_engine_tier(new_gen, EngineTier::Light);
        store_engine_tier(old_gen, EngineTier::Passthrough);
        assert_eq!(engine_tier(), Some(EngineTier::Light));

        // A real tee reports under the generation it was started with.
        let dir = std::env::temp_dir().join(format!("hushmic-diag-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("tee-engine.log");
        let live = new_engine_generation();
        let handle = tee_with_cap(
            std::io::Cursor::new(b"[dpdfnet-ladspa] engine: quality (cost 0.42)\n".to_vec()),
            log,
            LOG_CAP_BYTES,
            live,
        );
        handle.join().unwrap();
        assert_eq!(engine_tier(), Some(EngineTier::Quality));
        store_engine_tier(new_gen, EngineTier::Passthrough);
        assert_eq!(engine_tier(), Some(EngineTier::Quality));

        // Inference lines follow the same generations.
        let line = |engine: &str| Inference {
            model: "q".into(),
            engine: engine.into(),
            reason: None,
        };
        store_inference(live, line("native w7a8 avx2"));
        assert_eq!(inference_for("q"), Some(line("native w7a8 avx2")));
        assert_eq!(inference_for("l"), None);
        store_inference(new_gen, line("onnx"));
        assert_eq!(inference_for("q"), Some(line("native w7a8 avx2")));
        let next = new_engine_generation();
        assert_eq!(inference_for("q"), None, "a new chain starts unreported");
        store_inference(live, line("onnx"));
        assert_eq!(
            inference_for("q"),
            None,
            "a retired tee wrote the live engine"
        );
        let handle = tee_with_cap(
            std::io::Cursor::new(b"[dpdfnet-ladspa] inference: native fp32 for q\n".to_vec()),
            dir.join("tee-inference.log"),
            LOG_CAP_BYTES,
            next,
        );
        handle.join().unwrap();
        assert_eq!(inference_for("q"), Some(line("native fp32")));
    }

    #[test]
    fn the_speakers_chain_reports_apart_from_the_mic() {
        let _g = tier_tests();
        let mic = engine_generation();
        let mic_tier = engine_tier();
        let dir = std::env::temp_dir().join(format!("hushmic-diag-spk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let spk = new_engine_generation_of(Chain::Speakers);
        let handle = tee_of(
            std::io::Cursor::new(
                b"[dpdfnet-ladspa] engine: passthrough (cost 1.20)\n\
                  [dpdfnet-ladspa] inference: native w7a8 avx2 for spk-model\n"
                    .to_vec(),
            ),
            dir.join("tee-speakers.log"),
            LOG_CAP_BYTES,
            Chain::Speakers,
            spk,
        );
        handle.join().unwrap();
        assert_eq!(
            engine_tier_of(Chain::Speakers),
            Some(EngineTier::Passthrough)
        );
        assert!(inference_for_of(Chain::Speakers, "spk-model").is_some());
        // the microphone's tier, generation and engine lines are untouched
        assert_eq!(engine_generation(), mic);
        assert_eq!(engine_tier(), mic_tier);
        assert_eq!(inference_for("spk-model"), None);
        // a new speakers chain retires only the speakers report
        new_engine_generation_of(Chain::Speakers);
        assert_eq!(engine_tier_of(Chain::Speakers), None);
        assert_eq!(engine_generation(), mic);
        assert_ne!(log_path_of(Chain::Speakers), log_path());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
