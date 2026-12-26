// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Starting with the user's session: what starts, and (each system its own
//! way) the entry that does it: an XDG autostart file or the Background
//! portal (`autostart/xdg.rs`), a value under Windows' Run key
//! (`win/autostart.rs`).

use directories::BaseDirs;
use std::path::PathBuf;

#[cfg(unix)]
mod xdg;
#[cfg(windows)]
pub use crate::win::autostart::{desktop_path, reconcile, set_autostart};
#[cfg(unix)]
pub use xdg::{desktop_contents, desktop_path, is_autostart_enabled, reconcile, set_autostart};

/// How to start THIS install from outside a login shell: the program to
/// run (the AppImage file when running from one, else the absolute binary,
/// else plain `hushmic`) plus the HUSHMIC_*/ORT_DYLIB_PATH overrides the
/// current process carries. Shared by the autostart entry (`Exec=`) and
/// the generated systemd unit (`ExecStart=` + `Environment=`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchSpec {
    pub program: String,
    pub env: Vec<(String, String)>,
}

pub(crate) fn launch_spec_for(
    appimage: Option<&str>,
    exe: Option<&str>,
    env: &[(&str, String)],
) -> LaunchSpec {
    let from_appimage = appimage.is_some_and(|p| !p.is_empty());
    let program = match (appimage, exe) {
        (Some(p), _) if !p.is_empty() => p.to_string(),
        (_, Some(e)) if !e.is_empty() => e.to_string(),
        _ => "hushmic".to_string(),
    };
    // An AppImage's AppRun re-exports the asset vars itself.
    let env = if from_appimage {
        Vec::new()
    } else {
        env.iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    };
    LaunchSpec { program, env }
}

/// A Nix store path pins one build: after an upgrade it points at the old
/// version and after a garbage collection at nothing. When the profile's
/// `bin/hushmic` symlink resolves to the running binary, use the symlink.
fn nix_profile_alias(exe: &std::path::Path) -> Option<PathBuf> {
    if !exe.starts_with("/nix/store") {
        return None;
    }
    let home = BaseDirs::new()?.home_dir().to_path_buf();
    [
        home.join(".nix-profile/bin/hushmic"),
        PathBuf::from("/run/current-system/sw/bin/hushmic"),
        PathBuf::from("/etc/profiles/per-user")
            .join(std::env::var("USER").ok()?)
            .join("bin/hushmic"),
    ]
    .into_iter()
    .find(|candidate| std::fs::canonicalize(candidate).ok().as_deref() == Some(exe))
}

pub fn launch_spec() -> LaunchSpec {
    let appimage = std::env::var("APPIMAGE").ok();
    let exe = std::env::current_exe()
        .ok()
        .map(|p| nix_profile_alias(&p).unwrap_or(p).display().to_string());
    let mut envs: Vec<(&str, String)> = Vec::new();
    for k in ["HUSHMIC_PLUGIN_SO", "HUSHMIC_MODEL_DIR", "ORT_DYLIB_PATH"] {
        if let Ok(v) = std::env::var(k) {
            envs.push((k, v));
        }
    }
    launch_spec_for(appimage.as_deref(), exe.as_deref(), &envs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_spec_prefers_the_appimage_and_drops_its_env() {
        let envs = [("HUSHMIC_MODEL_DIR", "/x".to_string())];
        assert_eq!(
            launch_spec_for(
                Some("/a/Hush.AppImage"),
                Some("/tmp/.mount_x/usr/bin/hushmic"),
                &envs
            ),
            LaunchSpec {
                program: "/a/Hush.AppImage".into(),
                env: vec![]
            }
        );
        assert_eq!(
            launch_spec_for(Some(""), Some("/usr/local/bin/hushmic"), &envs),
            LaunchSpec {
                program: "/usr/local/bin/hushmic".into(),
                env: vec![("HUSHMIC_MODEL_DIR".into(), "/x".into())]
            }
        );
        assert_eq!(launch_spec_for(None, None, &[]).program, "hushmic");
    }
}
