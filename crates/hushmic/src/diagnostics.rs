// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Shared diagnostics: `hushmic --doctor` and the window's "Copy
//! diagnostics" button (Settings › About) both render the same plain-text
//! report.
//! Read-only probes, no audio, no network; everything in the report is
//! safe to paste into a public issue (device/model names only).
//!
//! Split: probe functions fill a [`Report`] (I/O), [`render`] turns it
//! into text + a problem count (pure — what the unit tests exercise).
//! What they ask and say is each system's own.

#[cfg(unix)]
mod pipewire;

#[cfg(windows)]
pub use crate::win::doctor::{collect, render, Report};
#[cfg(unix)]
pub use pipewire::{collect, install_type, render, AssetFact, Report};

/// `--doctor`'s exit code for a problem count from [`render`]: 0 when
/// nothing is wrong, 1 otherwise (warnings never count).
pub fn exit_code(problems: usize) -> i32 {
    if problems == 0 {
        0
    } else {
        1
    }
}

/// The `version` of a `status --json` answer.
pub(crate) fn instance_version_of(status: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(status)
        .ok()?
        .get("version")?
        .as_str()
        .map(str::to_owned)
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
/// Headset is unplugged)"). Pure.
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
    crate::dirs::state().join(match chain {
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

/// Tee the filter-chain child's stderr: its lines go to our own stderr
/// unchanged AND are appended to `log` (up to [`LOG_CAP_BYTES`]), which is
/// created/truncated here — each chain spawn starts a fresh log. An
/// inference line this chain already said is left out of both. The thread
/// exits when the pipe closes.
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
            let _ = crate::sys::make_private(d);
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

#[cfg(test)]
mod tests {
    use super::*;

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

    #[cfg(unix)]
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
