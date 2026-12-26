// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The mic test's takes on Linux. The recording/playback helpers are
//! `pw-record`/`pw-play` (pw-cat), which ship in the same PipeWire tool
//! package as the `pw-dump`/`pw-metadata` binaries the app already requires.

use super::{CANCELLED_MSG, RECORD_SECS};
use crate::miccheck::Listen;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const RAW_NAME: &str = "mictest-raw.wav";
const CLEAN_NAME: &str = "mictest-cleaned.wav";

/// `pw-record` invocation for one leg: mono 48 kHz WAV (the chain's native
/// format) pinned to an explicit source node.
fn record_command(target: &str, out: &Path) -> Command {
    let mut c = Command::new("pw-record");
    c.args(["--target", target, "--rate", "48000", "--channels", "1"])
        .arg(out);
    c
}

/// `pw-play` invocation: default output device (the user must hear it), or
/// `target` when given: a real output while the default is HushMic Speakers
/// (the comparison must not be cleaned twice).
fn play_command_to(file: &Path, target: Option<&str>) -> Command {
    let mut c = Command::new("pw-play");
    // named as HushMic's own player, so the daemon moves it when the
    // default output changes while it plays
    if let Some(p) = crate::miccheck::proc::Purpose::MicTest.props() {
        c.args(["-P", &p]);
    }
    if let Some(t) = target {
        c.args(["--target", t]);
    }
    c.arg(file);
    c
}

/// The directories a recording could live in (no I/O, no creation).
fn candidate_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(d) = std::env::var_os("XDG_RUNTIME_DIR") {
        if !d.is_empty() {
            v.push(Path::new(&d).join("hushmic"));
        }
    }
    let uid = unsafe { libc::geteuid() };
    v.push(std::env::temp_dir().join(format!("hushmic-mictest-{uid}")));
    v
}

/// Best-effort removal of recordings a previous run may have left behind:
/// run()'s own cleanup is skipped when the process exits mid-test (Quit,
/// SIGTERM, crash), and the user's voice must not outlive the app. Called
/// at startup and on the way out.
pub fn remove_recordings() {
    remove_recordings_from(&candidate_dirs());
}

fn remove_recordings_from(dirs: &[PathBuf]) {
    // Includes the playback WAVs the A/B window of earlier versions could
    // leave behind when it died abnormally (crash, SIGKILL).
    for d in dirs {
        for f in [
            RAW_NAME,
            CLEAN_NAME,
            "abtest-raw.wav",
            "abtest-filtered.wav",
        ] {
            let _ = std::fs::remove_file(d.join(f));
        }
    }
}

/// Where the recordings live. Recordings are the user's voice: the runtime
/// dir is per-user 0700; the /tmp fallback is created 0700,
/// ownership-checked (same squat defense as the lock file), and its mode is
/// re-asserted when it already exists.
fn work_dir() -> std::io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    if let Ok(d) = std::env::var("XDG_RUNTIME_DIR") {
        let base = Path::new(&d);
        if base.is_dir() {
            let dir = base.join("hushmic");
            std::fs::create_dir_all(&dir)?;
            // The runtime dir is per-user 0700 by spec, but recordings live
            // in here: assert our subdir too (parity with the /tmp path).
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
            return Ok(dir);
        }
    }
    let uid = unsafe { libc::geteuid() };
    let dir = std::env::temp_dir().join(format!("hushmic-mictest-{uid}"));
    match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let md = std::fs::symlink_metadata(&dir)?;
            if !md.is_dir() || md.uid() != uid {
                return Err(std::io::Error::other(format!(
                    "refusing to record into {}: not a directory owned by this user",
                    dir.display()
                )));
            }
            // A leftover dir may carry a laxer mode (older runs, umask
            // accidents); the recordings inside must stay private.
            let mut perm = md.permissions();
            perm.set_mode(0o700);
            std::fs::set_permissions(&dir, perm)?;
        }
        Err(e) => return Err(e),
    }
    Ok(dir)
}

/// Spawn a helper bound to this worker thread's lifetime via
/// PR_SET_PDEATHSIG (thread-scoped, like the controller's filter-chain
/// spawn): if hushmic dies mid-test, an orphaned pw-record must not keep
/// capturing the microphone. On every normal path the worker outlives its
/// helpers (it waits on them), so the binding only fires on abnormal
/// teardown. stderr is piped so failures can be quoted in the error
/// message (pw-cat prints little — the pipe cannot fill up).
fn spawn_bound(mut cmd: Command) -> std::io::Result<Child> {
    cmd.stderr(Stdio::piped());
    crate::sys::spawn_bound(&mut cmd, crate::sys::End::Asked)
}

/// Stop a helper: SIGTERM first (pw-cat drains and finalizes the WAV
/// header on it), bounded wait, SIGKILL as a last resort.
fn stop_helper(c: &mut Child) {
    crate::sys::ask_to_end(c);
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match c.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) if Instant::now() >= deadline => {
                let _ = c.kill();
                let _ = c.wait();
                return;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => return,
        }
    }
}

/// The last stderr line of an exited helper, as an error-message suffix
/// (" — <line>"), or empty. Only meaningful after the child has exited.
fn stderr_suffix(c: &mut Child) -> String {
    let mut s = String::new();
    if let Some(mut e) = c.stderr.take() {
        use std::io::Read;
        let _ = e.read_to_string(&mut s);
    }
    match s.trim().lines().last() {
        Some(line) if !line.is_empty() => {
            let line: String = line.chars().take(200).collect();
            format!(" — {line}")
        }
        _ => String::new(),
    }
}

/// Play `file` to the default output, bounded: the file is RECORD_SECS
/// long, so anything beyond that plus a margin means the stream is stuck
/// (output device vanished mid-test) and must be reaped, not waited on.
fn play(file: &Path, cancel: &AtomicBool) -> Result<(), String> {
    let target = crate::miccheck::proc::own_output();
    let mut child = spawn_bound(play_command_to(file, target.as_deref()))
        .map_err(|e| format!("could not start pw-play ({e}) — it ships with the PipeWire tools"))?;
    let deadline = Instant::now() + Duration::from_secs(RECORD_SECS + 5);
    loop {
        if cancel.load(Ordering::Relaxed) {
            stop_helper(&mut child);
            return Err(CANCELLED_MSG.to_string());
        }
        match child.try_wait() {
            Ok(Some(st)) if st.success() => return Ok(()),
            Ok(Some(st)) => {
                let detail = stderr_suffix(&mut child);
                return Err(format!(
                    "pw-play failed ({st}){detail} — is an output device available?"
                ));
            }
            Ok(None) if Instant::now() >= deadline => {
                stop_helper(&mut child);
                return Err("playback never finished — is an output device available?".to_string());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(format!("pw-play did not finish: {e}")),
        }
    }
}

/// The two recordings of one test. They are the user's voice: dropping
/// this deletes them. (Exits that skip that — Quit/SIGTERM/crash mid-test —
/// are swept by [`remove_recordings`] at startup and on the way out.)
pub(super) struct Takes {
    raw_node: String,
    raw: PathBuf,
    clean: PathBuf,
}

impl Drop for Takes {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.raw);
        let _ = std::fs::remove_file(&self.clean);
    }
}

impl Takes {
    /// `raw_node` is the microphone's node ([`super::raw_target`]).
    pub(super) fn new(raw_node: &str) -> Result<Takes, String> {
        let dir =
            work_dir().map_err(|e| format!("no private directory for the recordings: {e}"))?;
        Ok(Takes {
            raw_node: raw_node.to_string(),
            raw: dir.join(RAW_NAME),
            clean: dir.join(CLEAN_NAME),
        })
    }

    pub(super) fn record(&mut self, cancel: &AtomicBool) -> Result<(), String> {
        let started = Instant::now();
        // pw-cat < 0.3.64 (e.g. Ubuntu 22.04's 0.3.48) rejects a node NAME as
        // `--target` and the recorder dies at start; resolve name→numeric id (see
        // pipewire::record_target). Falls back to the name on modern pw-cat.
        let raw_target = crate::pipewire::record_target(&self.raw_node);
        let clean_target = crate::pipewire::record_target("hushmic_source");
        let mut raw = spawn_bound(record_command(&raw_target, &self.raw)).map_err(|e| {
            format!("could not start pw-record ({e}) — it ships with the PipeWire tools")
        })?;
        let mut clean = match spawn_bound(record_command(&clean_target, &self.clean)) {
            Ok(c) => c,
            Err(e) => {
                stop_helper(&mut raw);
                return Err(format!("could not start the second pw-record: {e}"));
            }
        };

        // A recorder that dies instantly (bad target, no permission) must not
        // cost the user the full speak window before being reported.
        std::thread::sleep(Duration::from_millis(400));
        if let Ok(Some(st)) = raw.try_wait() {
            let detail = stderr_suffix(&mut raw);
            stop_helper(&mut clean);
            return Err(format!(
                "recording the raw microphone failed at start ({st}){detail}"
            ));
        }
        if let Ok(Some(st)) = clean.try_wait() {
            let detail = stderr_suffix(&mut clean);
            stop_helper(&mut raw);
            return Err(format!(
                "recording the cleaned microphone failed at start ({st}){detail}"
            ));
        }

        while started.elapsed() < Duration::from_secs(RECORD_SECS) {
            if cancel.load(Ordering::Relaxed) {
                stop_helper(&mut raw);
                stop_helper(&mut clean);
                return Err(CANCELLED_MSG.to_string());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        stop_helper(&mut raw);
        stop_helper(&mut clean);

        for (what, p, rec) in [
            ("raw", &self.raw, &mut raw),
            ("cleaned", &self.clean, &mut clean),
        ] {
            // 44 bytes = an empty canonical WAV (header only).
            let has_audio = std::fs::metadata(p).map(|m| m.len() > 44).unwrap_or(false);
            if !has_audio {
                let detail = stderr_suffix(rec);
                return Err(format!(
                    "the {what} recording came out empty{detail} — is the microphone capturing?"
                ));
            }
        }
        Ok(())
    }

    pub(super) fn play(&self, side: Listen, cancel: &AtomicBool) -> Result<(), String> {
        let file = match side {
            Listen::Original => &self.raw,
            Listen::HushMic => &self.clean,
        };
        play(file, cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_command_pins_target_and_format() {
        let c = record_command("alsa_input.x", Path::new("/run/user/1000/hushmic/raw.wav"));
        assert_eq!(c.get_program(), "pw-record");
        let args: Vec<_> = c
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            [
                "--target",
                "alsa_input.x",
                "--rate",
                "48000",
                "--channels",
                "1",
                "/run/user/1000/hushmic/raw.wav"
            ]
        );
    }

    #[test]
    fn play_command_uses_default_output() {
        let c = play_command_to(Path::new("/tmp/x.wav"), None);
        assert_eq!(c.get_program(), "pw-play");
        let args: Vec<_> = c
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        // its properties, where this pw-play takes them, then no --target:
        // the default sink
        let skip = if args.first().map(String::as_str) == Some("-P") {
            assert!(
                args[1].contains(r#"node.name = "hushmic-mictest""#),
                "{args:?}"
            );
            2
        } else {
            0
        };
        assert_eq!(args[skip..], ["/tmp/x.wav"]);
        let c = play_command_to(Path::new("/tmp/x.wav"), Some("alsa_output.dac"));
        let args: Vec<_> = c
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args[skip..], ["--target", "alsa_output.dac", "/tmp/x.wav"]);
    }

    #[test]
    fn remove_recordings_sweeps_only_the_recordings() {
        let scratch =
            std::env::temp_dir().join(format!("hushmic-sweeptest-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let victim = scratch.join(RAW_NAME);
        let victim2 = scratch.join(CLEAN_NAME);
        let bystander = scratch.join("keep.txt");
        std::fs::write(&victim, b"x").unwrap();
        std::fs::write(&victim2, b"x").unwrap();
        std::fs::write(&bystander, b"x").unwrap();
        remove_recordings_from(std::slice::from_ref(&scratch));
        assert!(!victim.exists(), "stale raw recording must be swept");
        assert!(!victim2.exists(), "stale cleaned recording must be swept");
        assert!(bystander.exists(), "unrelated files must survive");
        let _ = std::fs::remove_dir_all(&scratch);
    }
}
