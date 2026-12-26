// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What HushMic remembers of the microphones between two runs. Windows
//! names a device only while it is there, so the names of the ones the
//! settings speak of are kept; and the microphone Windows used by default
//! before HushMic's own became the default, which "System default" then
//! means.

use super::live::Sound;
use crate::config::Config;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// By `Device::id`.
    names: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    default: Option<String>,
    usb_seen: bool,
}

pub struct Known {
    kept: Kept,
    file: PathBuf,
    /// What is to be written: the newest only, whoever writes it.
    unwritten: Arc<Mutex<Option<Vec<u8>>>>,
}

impl Known {
    /// A file that is not there, or is not readable, is an empty memory.
    pub fn load(file: &Path) -> Known {
        let kept = crate::fsutil::patiently(|| std::fs::read(file))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Known {
            kept,
            file: file.to_path_buf(),
            unwritten: Arc::default(),
        }
    }

    /// The names of the microphones the settings speak of, by id.
    pub fn names(&self) -> &BTreeMap<String, String> {
        &self.kept.names
    }

    /// The last microphone Windows used by default that was not HushMic's.
    pub fn last_default(&self) -> Option<&str> {
        self.kept.default.as_deref()
    }

    /// HushMic's USB microphone was plugged in on this computer before.
    pub fn usb_seen(&self) -> bool {
        self.kept.usb_seen
    }

    /// Learns from a look at what is there, and forgets what the settings no
    /// longer speak of. Written behind the caller's back: the main loop does
    /// not wait for a disk.
    pub fn note(&mut self, cfg: &Config, sound: &Sound) {
        let mut next = self.kept.clone();
        let spoken_of: Vec<&String> = cfg.mic.iter().chain(cfg.mic_prefs.keys()).collect();
        next.names.retain(|id, _| spoken_of.contains(&id));
        for m in &sound.microphones {
            if spoken_of.contains(&&m.id) && !m.name.is_empty() {
                next.names.insert(m.id.clone(), m.name.clone());
            }
        }
        if let Some(d) = &sound.default {
            next.default = Some(d.clone());
        }
        next.usb_seen |= sound.usb_microphone.is_some();
        if next == self.kept {
            return;
        }
        self.kept = next;
        self.write();
    }

    fn write(&self) {
        let Ok(bytes) = serde_json::to_vec_pretty(&self.kept) else {
            return;
        };
        *lock(&self.unwritten) = Some(bytes);
        let (file, unwritten) = (self.file.clone(), self.unwritten.clone());
        let _ = std::thread::Builder::new()
            .name("hushmic-known".into())
            .spawn(move || {
                // One after the other, and each takes the newest.
                static WRITING: Mutex<()> = Mutex::new(());
                let _one = lock(&WRITING);
                let Some(bytes) = lock(&unwritten).take() else {
                    return;
                };
                if let Err(e) = crate::config::write_if_changed(&file, &bytes) {
                    eprintln!("[hushmic] could not write {}: {e}", file.display());
                }
            });
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hushmic_live::proto::Device;

    fn sound(mics: &[(&str, &str)], default: Option<&str>) -> Sound {
        Sound {
            service: true,
            microphones: mics
                .iter()
                .map(|(id, name)| Device {
                    id: id.to_string(),
                    name: name.to_string(),
                    ..Device::default()
                })
                .collect(),
            default: default.map(str::to_string),
            ..Sound::default()
        }
    }

    fn written(file: &Path, want: &Kept) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while Known::load(file).kept != *want {
            assert!(std::time::Instant::now() < end, "never written");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn it_keeps_the_names_the_settings_need_and_the_last_real_default() {
        let dir = std::env::temp_dir().join(format!("hm-known-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("microphones.json");
        let mut k = Known::load(&file);
        assert_eq!(k.last_default(), None);
        let mut cfg = Config {
            mic: Some("usb".into()),
            ..Config::default()
        };
        cfg.mic_prefs.insert("headset".into(), Default::default());
        let all = [
            ("usb", "Podcaster"),
            ("headset", "Jabra"),
            ("laptop", "Array"),
        ];
        k.note(&cfg, &sound(&all, Some("laptop")));
        assert_eq!(k.names().len(), 2, "{:?}", k.names());
        assert_eq!(k.last_default(), Some("laptop"));
        assert!(!k.usb_seen());
        written(&file, &k.kept);

        // The next run: the chosen one is unplugged, and Windows' default is
        // HushMic's own now.
        let mut k = Known::load(&file);
        let ours = Sound {
            usb_microphone: Some("Microphone (HushMic)".into()),
            ..sound(&[("laptop", "Array")], None)
        };
        k.note(&cfg, &ours);
        assert_eq!(k.names().get("usb").map(String::as_str), Some("Podcaster"));
        assert_eq!(k.last_default(), Some("laptop"));
        assert!(k.usb_seen());

        // What nobody speaks of any more is forgotten.
        cfg.mic = None;
        k.note(&cfg, &sound(&[], None));
        assert_eq!(k.names().keys().collect::<Vec<_>>(), ["headset"]);
        assert!(k.usb_seen(), "unplugged, and still known");
        written(&file, &k.kept);

        std::fs::write(&file, b"{ not json").unwrap();
        assert_eq!(Known::load(&file).kept, Kept::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
