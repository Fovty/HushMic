// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! What the tray icon shows and what its menu says and does, the same on
//! every system. On Linux the desktop draws it (`tray/sni.rs`), on Windows
//! the taskbar (`win/traylink.rs`).

use crate::appstate::{AppState, JobState, Mode, Phase};
use crate::config::{ActiveProfile, Config, TrayIcon};
use crate::controller::RunMode;
use crate::diagnostics::EngineTier;
use crate::pipewire::Source;
use crate::tr;
use std::sync::mpsc::Sender;

#[cfg(unix)]
mod sni;

#[derive(Debug)]
pub enum TrayCmd {
    /// `Some(mode)` = a chain-alive state (suppress / bypass / mute);
    /// `None` = Off, the existing tear-the-chain-down disable path.
    SetMode(Option<RunMode>),
    SelectMic(Option<String>),
    SetAttn(f32),
    /// "Open HushMic" (and a left click on the icon): the window.
    Open,
    /// "Show" on "3 recordings are ready.": the window, on Files.
    OpenFiles,
    Quit,
    /// "Quit HushMic" in the menu: quits, unless files are cleaning or an
    /// app uses HushMic, when the window asks first (a tray menu has no
    /// dialogs).
    AskQuit,
    /// "Turn off HushMic" in the menu: turns off, unless an app uses
    /// HushMic, when the window asks first.
    AskOff,
}

/// The tray's status line: shown on top of the menu only when something
/// is unusual (the mode radio says the normal states).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayNotice {
    /// Should run and does not (or PipeWire is unreachable).
    Attention,
    /// The watchdog is bringing the microphone back.
    Reconnecting,
    /// The chosen microphone (its display name) is not plugged in, and
    /// none stands in: apps hear nothing.
    Unplugged(String),
    /// The chosen microphone is not plugged in and another (the second
    /// name) stands in: apps hear it, cleaned.
    StandIn(String, String),
    /// The microphone (its display name) sends no sound to an app.
    Silent(String),
    /// The engine fell back to passthrough.
    Unfiltered,
    /// The engine fell back to the light model.
    Light,
}

/// The status line for a snapshot, if any; the most pressing one wins.
pub fn notice_for(s: &AppState) -> Option<TrayNotice> {
    if s.mode == Mode::Off {
        return None;
    }
    if !s.pipewire.reachable || s.engine.phase == Phase::Down {
        return Some(TrayNotice::Attention);
    }
    if s.engine.phase == Phase::Reconnecting {
        return Some(TrayNotice::Reconnecting);
    }
    if let Some(d) = s
        .mic
        .devices
        .iter()
        .find(|d| !d.present && s.mic.selected.as_deref() == Some(d.name.as_str()))
    {
        // a stand-in counts only when it is another microphone that is
        // there and has a name (as Live's)
        let standin = s
            .mic
            .active
            .as_deref()
            .filter(|a| s.mic.fallback && *a != d.name)
            .and_then(|a| s.mic.devices.iter().find(|x| x.name == a && x.present))
            .map(|x| x.description.clone())
            .filter(|x| !x.trim().is_empty());
        return Some(match standin {
            Some(other) => TrayNotice::StandIn(d.description.clone(), other),
            None => TrayNotice::Unplugged(d.description.clone()),
        });
    }
    if s.mic.silent {
        let mic = s
            .mic
            .active
            .as_deref()
            .and_then(|m| s.description_of(m))
            .unwrap_or_default()
            .to_string();
        return Some(TrayNotice::Silent(mic));
    }
    if s.mode != Mode::Suppress || s.engine.phase != Phase::Ready {
        return None;
    }
    match s.engine.tier {
        Some(EngineTier::Passthrough) => Some(TrayNotice::Unfiltered),
        Some(EngineTier::Light) if !s.engine.configured_light => Some(TrayNotice::Light),
        _ => None,
    }
}

/// What the tray shows from the window's snapshot: the status line and the
/// names the Microphone submenu needs beyond the device list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayExtras {
    pub notice: Option<TrayNotice>,
    /// What "System default" stands for (display name).
    pub default_name: Option<String>,
    /// The chosen microphone's display name while it is not plugged in.
    pub absent_name: Option<String>,
    /// Its place among the microphones (where it was last seen).
    pub absent_slot: Option<usize>,
    /// The name each microphone is listed by (node name, name): the
    /// snapshot's, so same-name microphones are numbered as in the window.
    pub mic_names: Vec<(String, String)>,
    /// Files cleaning or waiting to, on the Files page.
    pub cleaning: usize,
    /// The apps using HushMic, named for a sentence ("Zoom", "Zoom and
    /// Teams", "3 apps"); None: none.
    pub apps: Option<String>,
    /// The microphone HushMic cleans, by its display name.
    pub mic: Option<String>,
    /// The desktop's light or dark style as last seen: a switch makes the
    /// host draw the icon again in the panel's new colours.
    pub system_theme: Option<crate::appstate::Theme>,
}

impl TrayExtras {
    pub fn of(s: &AppState) -> Self {
        let name_of = |n: &str| {
            s.mic
                .devices
                .iter()
                .find(|d| d.name == n)
                .map(|d| d.description.clone())
        };
        let absent = s
            .mic
            .devices
            .iter()
            .position(|d| !d.present && s.mic.selected.as_deref() == Some(d.name.as_str()));
        TrayExtras {
            notice: notice_for(s),
            default_name: s.mic.system_default.as_deref().and_then(name_of),
            absent_name: absent.map(|i| s.mic.devices[i].description.clone()),
            absent_slot: absent,
            mic_names: s
                .mic
                .devices
                .iter()
                .map(|d| (d.name.clone(), d.description.clone()))
                .collect(),
            cleaning: s
                .files
                .jobs
                .iter()
                .filter(|j| matches!(j.state, JobState::Waiting | JobState::Cleaning))
                .count(),
            apps: (!s.apps.using.is_empty()).then(|| crate::notify::name_apps(s.apps.using.iter())),
            mic: s
                .mic
                .active
                .as_deref()
                .or(s.mic.selected.as_deref())
                .and_then(|m| s.description_of(m))
                .map(str::to_string),
            system_theme: s.desktop.system_theme,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrayStatus {
    Off,
    Active,
    /// Chain alive, filter bypassed (raw voice) — gray mic icon.
    Bypass,
    /// Chain alive, output muted — red slashed-mic icon (privacy state,
    /// must be visible at a glance).
    Mute,
    Error,
}

impl TrayStatus {
    pub fn icon_name(&self) -> &'static str {
        // The shipped icon set (packaging/tray/hicolor/**/status/): SNI hosts
        // resolve these from the system theme, or from icon_theme_path() when
        // HUSHMIC_TRAY_THEME_DIR points at a bundled copy (AppImage).
        match self {
            TrayStatus::Active => "hushmic-tray",
            TrayStatus::Off => "hushmic-tray-off",
            TrayStatus::Bypass => "hushmic-tray-bypass",
            TrayStatus::Mute => "hushmic-tray-mute",
            TrayStatus::Error => "hushmic-tray-error",
        }
    }

    /// The name handed to the SNI host for one icon style. The symbolic set
    /// carries the `-symbolic` suffix GTK reads to recolor the drawing, under
    /// a stem of its own (`hushmic-mono`): Plasma 6 draws `<name>-symbolic`
    /// in place of `<name>` whenever that file exists, so a shared stem would
    /// make the colored set unreachable there.
    pub fn themed_icon_name(&self, style: IconStyle) -> String {
        match style {
            IconStyle::Color => self.icon_name().to_string(),
            IconStyle::Symbolic => {
                let state = self
                    .icon_name()
                    .strip_prefix("hushmic-tray")
                    .expect("tray icon names start with 'hushmic-tray'");
                format!("hushmic-mono{state}-symbolic")
            }
        }
    }
}

/// The icon set actually in use, once `tray_icon = auto` has been resolved
/// against the desktop.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum IconStyle {
    #[default]
    Color,
    Symbolic,
}

/// Resolve the configured preference for one desktop. `desktop` is
/// XDG_CURRENT_DESKTOP as the session sets it: a colon-separated list in
/// whatever case the session chose, or None when it is unset.
///
/// KDE and GNOME are the two desktops that recolor symbolic icons for the
/// panel they are drawn on (KDE through the current-color-scheme stylesheet
/// the files carry, GTK through the `-symbolic` name), so `auto` asks for
/// the monochrome set there and keeps the coloured ladder everywhere else,
/// where a flat one-color glyph could come out invisible on its own panel.
/// The line is drawn by desktop name, not by capability: GNOME-based sessions
/// (Budgie:GNOME, ubuntu:GNOME) are in, other GTK trays that would recolor
/// (Cinnamon, XFCE, MATE) are deliberately left on the known-good colored set.
pub fn resolve_icon_style(pref: TrayIcon, desktop: Option<&str>) -> IconStyle {
    match pref {
        TrayIcon::Color => IconStyle::Color,
        TrayIcon::Symbolic => IconStyle::Symbolic,
        TrayIcon::Auto => {
            let themed = desktop.is_some_and(|d| {
                d.split(':')
                    .any(|e| e.eq_ignore_ascii_case("KDE") || e.eq_ignore_ascii_case("GNOME"))
            });
            if themed {
                IconStyle::Symbolic
            } else {
                IconStyle::Color
            }
        }
    }
}

/// The style for a config in THIS session (the env read `auto` needs).
/// Windows has no such variable and recolours no icon; what `auto` means
/// there goes by the taskbar (`win/icon.rs`).
pub fn icon_style_for(cfg: &Config) -> IconStyle {
    let desktop = match cfg!(windows) {
        true => None,
        false => std::env::var("XDG_CURRENT_DESKTOP").ok(),
    };
    resolve_icon_style(cfg.tray_icon, desktop.as_deref())
}

pub struct HushMicTray {
    pub cfg: Config,
    /// Whose strength the Strength radio shows and edits: the running
    /// chain's profile, not the defaults in `cfg`.
    pub profile: ActiveProfile,
    pub mics: Vec<Source>,
    pub cmd_tx: Sender<TrayCmd>,
    pub status: TrayStatus,
    /// The chain-alive processing mode (mirrors the Controller's). Only
    /// meaningful while `cfg.enabled`; the mode radio shows Off otherwise.
    pub mode: RunMode,
    /// The engine tier the chain reports (issue #14); shown in the title
    /// while suppressing, where a fallback is audible.
    pub engine: Option<EngineTier>,
    /// The running chain is on the light model by configuration (per-mic
    /// profile or global), so `light` is not a degradation.
    pub engine_light_configured: bool,
    /// `cfg.tray_icon` already resolved against the desktop, so the name
    /// this hands the host never depends on reading the environment inside
    /// a property call. The main loop refreshes it with the rest of the
    /// state, which is what makes `config set tray_icon` land at once.
    pub icon_style: IconStyle,
    /// The status line and the device names, from the window's snapshot;
    /// the main loop pushes them when they change.
    pub extras: TrayExtras,
}

/// The Strength submenu, weakest first: attenuation limits in dB (100 =
/// no limit). Labels come from [`strength_label`] (the message lookup
/// needs literal keys).
const STRENGTHS: &[f32] = &[6.0, 12.0, 24.0, 100.0];

fn strength_label(idx: usize) -> String {
    match idx {
        0 => tr!("tray-strength-gentle"),
        1 => tr!("tray-strength-medium"),
        2 => tr!("tray-strength-strong"),
        _ => tr!("tray-strength-maximum"),
    }
}

impl HushMicTray {
    /// The chain runs, suppressing, without its model: the icon says what
    /// the call hears (raw voice), as bypass does.
    fn unfiltered(&self) -> bool {
        self.status == TrayStatus::Active && self.engine == Some(EngineTier::Passthrough)
    }

    pub(crate) fn shown_status(&self) -> TrayStatus {
        if self.unfiltered() {
            return TrayStatus::Bypass;
        }
        // the attention badge (red) only while apps hear nothing: an
        // unplugged microphone with none standing in, or a silent one. A
        // stand-in keeps the calls clean: no badge, the status line says it.
        let badge = matches!(
            self.extras.notice,
            Some(TrayNotice::Unplugged(_) | TrayNotice::Silent(_))
        );
        if badge && self.status != TrayStatus::Off {
            TrayStatus::Error
        } else {
            self.status
        }
    }

    /// The tooltip: "HushMic: on · Zoom · Jabra headset", the state, who
    /// uses it, and the microphone.
    pub(crate) fn tip(&self) -> String {
        let state = match self.status {
            TrayStatus::Off => tr!("tray-tip-off"),
            TrayStatus::Mute => tr!("tray-tip-muted"),
            TrayStatus::Bypass => tr!("tray-tip-bypass"),
            TrayStatus::Error => tr!("tray-tip-attention"),
            TrayStatus::Active if self.unfiltered() => tr!("tray-tip-unfiltered"),
            TrayStatus::Active => tr!("tray-tip-on"),
        };
        let mut parts = vec![tr!("tray-tip", state = state)];
        if self.status != TrayStatus::Off {
            parts.extend(self.extras.apps.clone());
            parts.extend(self.extras.mic.clone());
        }
        parts.join(" · ")
    }

    fn status_text(&self) -> Option<String> {
        Some(match self.extras.notice.as_ref()? {
            TrayNotice::Attention => tr!("tray-status-attention"),
            TrayNotice::Reconnecting => tr!("tray-status-reconnecting"),
            TrayNotice::Unplugged(device) => tr!("tray-status-unplugged", device = device.as_str()),
            TrayNotice::StandIn(device, other) => tr!(
                "tray-status-standin",
                device = device.as_str(),
                standin = other.as_str()
            ),
            TrayNotice::Silent(mic) if mic.is_empty() => {
                tr!("tray-status-silent", mic = tr!("notify-your-mic"))
            }
            TrayNotice::Silent(mic) => tr!("tray-status-silent", mic = mic.as_str()),
            TrayNotice::Unfiltered => tr!("tray-status-unfiltered"),
            TrayNotice::Light => tr!("tray-status-light"),
        })
    }
}

/// A line of the menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// To read, not to click.
    Note(String),
    Separator,
    Command(String, Pick),
    Choice(Radio),
    Submenu(String, Radio),
}

/// Entries of which one is checked.
#[derive(Clone, Debug, PartialEq)]
pub struct Radio {
    pub options: Vec<(String, Pick)>,
    /// None: none of them (a strength set elsewhere).
    pub marked: Option<usize>,
}

/// What a click on an entry does ([`HushMicTray::pick`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    Open,
    Mode(RunMode),
    Off,
    /// None: the system's default.
    Mic(Option<String>),
    /// The chosen microphone while it is not plugged in: chosen already,
    /// nothing to change.
    AbsentMic,
    Strength(f32),
    Quit,
}

impl HushMicTray {
    /// The menu as it is now: (a status line,) Open HushMic, the modes, the
    /// two submenus, Quit.
    pub fn entries(&self) -> Vec<Entry> {
        // The status line: only while something is unusual (the mode
        // radio already says the usual states).
        let cleaning = (self.extras.cleaning > 0)
            .then(|| tr!("tray-status-cleaning", count = self.extras.cleaning));
        let mut entries: Vec<Entry> = self
            .status_text()
            .into_iter()
            .chain(cleaning)
            .map(Entry::Note)
            .collect();
        if !entries.is_empty() {
            entries.push(Entry::Separator);
        }
        entries.extend([
            Entry::Command(tr!("tray-open"), Pick::Open),
            Entry::Separator,
            Entry::Choice(self.modes()),
            Entry::Separator,
            Entry::Submenu(tr!("tray-microphone"), self.microphones()),
            Entry::Submenu(tr!("tray-strength-menu"), self.strengths()),
            Entry::Separator,
            Entry::Command(tr!("tray-quit-hushmic"), Pick::Quit),
        ]);
        entries
    }

    fn modes(&self) -> Radio {
        let marked = match self.mode {
            _ if !self.cfg.enabled => 3,
            RunMode::Suppress => 0,
            RunMode::Bypass => 1,
            RunMode::Mute => 2,
        };
        Radio {
            options: vec![
                (tr!("tray-mode-suppress"), Pick::Mode(RunMode::Suppress)),
                (tr!("tray-mode-bypass"), Pick::Mode(RunMode::Bypass)),
                (tr!("tray-mode-mute"), Pick::Mode(RunMode::Mute)),
                (tr!("tray-mode-off"), Pick::Off),
            ],
            marked: Some(marked),
        }
    }

    /// "System default", then each real microphone.
    fn microphones(&self) -> Radio {
        let default = match &self.extras.default_name {
            Some(device) => tr!("tray-system-default-named", device = device.as_str()),
            None => tr!("tray-system-default"),
        };
        let mut options = vec![(default, Pick::Mic(None))];
        options.extend(self.mics.iter().map(|m| {
            let label = self
                .extras
                .mic_names
                .iter()
                .find(|(name, _)| *name == m.name)
                .map_or_else(|| m.description.clone(), |(_, shown)| shown.clone());
            (label, Pick::Mic(Some(m.name.clone())))
        }));
        let marked = match &self.cfg.mic {
            None => 0,
            Some(name) => match self.mics.iter().position(|m| &m.name == name) {
                Some(i) => i + 1,
                // A configured mic that is currently absent (unplugged USB
                // device) must not be displayed as "System default": the
                // rendered conf still pins target.object to it. Show it
                // truthfully as an extra, selected entry, where it was last
                // seen (else last).
                None => {
                    let slot = self.extras.absent_slot.unwrap_or(self.mics.len());
                    let at = 1 + slot.min(self.mics.len());
                    let device = self.extras.absent_name.as_deref().unwrap_or(name);
                    let label = tr!("tray-mic-absent", device = device);
                    options.insert(at, (label, Pick::AbsentMic));
                    at
                }
            },
        };
        Radio {
            options,
            marked: Some(marked),
        }
    }

    fn strengths(&self) -> Radio {
        Radio {
            options: STRENGTHS
                .iter()
                .enumerate()
                .map(|(i, v)| (strength_label(i), Pick::Strength(*v)))
                .collect(),
            // A strength set elsewhere (18 dB from the CLI) checks none.
            marked: STRENGTHS
                .iter()
                .position(|v| (*v - self.profile.attn_limit).abs() < 0.5),
        }
    }

    /// A click on an entry. What it changes shows at once; the main loop
    /// pushes the authoritative state back.
    pub fn pick(&mut self, pick: Pick) {
        let cmd = match pick {
            Pick::AbsentMic => return,
            Pick::Open => TrayCmd::Open,
            Pick::Mode(m) => {
                self.cfg.enabled = true;
                self.mode = m;
                TrayCmd::SetMode(Some(m))
            }
            // Off may be asked about first (an app uses HushMic): it shows
            // once it happens.
            Pick::Off => TrayCmd::AskOff,
            Pick::Mic(mic) => {
                self.cfg.mic = mic.clone();
                TrayCmd::SelectMic(mic)
            }
            Pick::Strength(v) => {
                self.profile.attn_limit = v;
                TrayCmd::SetAttn(v)
            }
            Pick::Quit => TrayCmd::AskQuit,
        };
        let _ = self.cmd_tx.send(cmd);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn status_icons_distinct() {
        use super::TrayStatus::*;
        // Exact names: the PNG ladder under packaging/tray/hicolor/ ships
        // files with precisely these stems.
        assert_eq!(Active.icon_name(), "hushmic-tray");
        assert_eq!(Off.icon_name(), "hushmic-tray-off");
        assert_eq!(Error.icon_name(), "hushmic-tray-error");
        assert_eq!(Bypass.icon_name(), "hushmic-tray-bypass");
        assert_eq!(Mute.icon_name(), "hushmic-tray-mute");
        let all = [Off, Active, Bypass, Mute, Error];
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a.icon_name(), b.icon_name(), "{a:?} vs {b:?}");
            }
            assert!(
                a.icon_name().starts_with("hushmic-tray"),
                "{a:?} icon must come from the shipped hushmic-tray set"
            );
        }
    }

    /// Every status, in one list, for the name tests.
    pub const ALL_STATUS: [TrayStatus; 5] = [
        TrayStatus::Off,
        TrayStatus::Active,
        TrayStatus::Bypass,
        TrayStatus::Mute,
        TrayStatus::Error,
    ];

    #[test]
    fn the_symbolic_set_on_disk_is_complete_and_recolorable() {
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/tray/hicolor");
        for dir in [
            "16x16", "16x16@2", "22x22", "22x22@2", "24x24", "24x24@2", "scalable",
        ] {
            for s in ALL_STATUS {
                let name = s.themed_icon_name(IconStyle::Symbolic);
                let path = root.join(dir).join("status").join(format!("{name}.svg"));
                let svg = std::fs::read_to_string(&path)
                    .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                // KDE swaps this stylesheet, GTK fills every path: no strokes,
                // no hardcoded fills.
                assert!(
                    svg.contains(r#"id="current-color-scheme""#),
                    "{}",
                    path.display()
                );
                assert!(svg.contains(".ColorScheme-Text"), "{}", path.display());
                assert!(!svg.contains("stroke"), "{}", path.display());
                let paths = svg.matches("<path ").count();
                assert!(paths > 0, "{}", path.display());
                assert_eq!(
                    svg.matches(r#"fill="currentColor""#).count(),
                    paths,
                    "{}",
                    path.display()
                );
                // GTK keys red on the `error` class: the error badge and the
                // mute slash carry it, nothing else.
                assert_eq!(
                    svg.contains(r#"class="ColorScheme-NegativeText error""#),
                    matches!(s, TrayStatus::Error | TrayStatus::Mute),
                    "{}",
                    path.display()
                );
            }
        }
    }

    #[test]
    fn symbolic_names_keep_the_state_under_their_own_stem() {
        use super::TrayStatus::*;
        // Exact names: the shipped SVG set carries precisely these stems
        // (the_symbolic_set_on_disk_is_complete_and_recolorable holds it to that).
        assert_eq!(
            Active.themed_icon_name(IconStyle::Symbolic),
            "hushmic-mono-symbolic"
        );
        assert_eq!(
            Off.themed_icon_name(IconStyle::Symbolic),
            "hushmic-mono-off-symbolic"
        );
        assert_eq!(
            Bypass.themed_icon_name(IconStyle::Symbolic),
            "hushmic-mono-bypass-symbolic"
        );
        assert_eq!(
            Mute.themed_icon_name(IconStyle::Symbolic),
            "hushmic-mono-mute-symbolic"
        );
        assert_eq!(
            Error.themed_icon_name(IconStyle::Symbolic),
            "hushmic-mono-error-symbolic"
        );
        // Colour keeps the ladder's own name, which is also the key the
        // embedded pixmaps are looked up by.
        for s in ALL_STATUS {
            assert_eq!(s.themed_icon_name(IconStyle::Color), s.icon_name(), "{s:?}");
        }
    }

    #[test]
    fn every_status_name_stays_distinct_in_both_styles() {
        let mut seen: Vec<String> = Vec::new();
        for style in [IconStyle::Color, IconStyle::Symbolic] {
            for s in ALL_STATUS {
                let n = s.themed_icon_name(style);
                assert!(n.starts_with("hushmic-"), "{s:?}/{style:?}: {n}");
                // Plasma 6 swaps in `<name>-symbolic` when it exists, so no
                // symbolic name may be a color name plus the suffix.
                assert!(
                    !seen.contains(&n.trim_end_matches("-symbolic").to_string()),
                    "{n} shadows a color name"
                );
                assert!(!seen.contains(&n), "duplicate name {n} ({s:?}/{style:?})");
                seen.push(n);
            }
        }
        assert_eq!(seen.len(), 10);
    }

    #[test]
    fn auto_follows_the_desktop_and_the_two_words_pin_it() {
        use super::IconStyle::*;
        for (desktop, want) in [
            (Some("KDE"), Symbolic),
            (Some("kde"), Symbolic),
            (Some("ubuntu:GNOME"), Symbolic),
            (Some("GNOME-Classic:GNOME"), Symbolic),
            (Some("Budgie:GNOME"), Symbolic),
            (Some("X-Cinnamon"), Color),
            (Some("XFCE"), Color),
            (Some("sway"), Color),
            (Some(""), Color),
            (None, Color),
        ] {
            assert_eq!(
                resolve_icon_style(TrayIcon::Auto, desktop),
                want,
                "{desktop:?}"
            );
            // The explicit words ignore the desktop entirely.
            assert_eq!(resolve_icon_style(TrayIcon::Color, desktop), Color);
            assert_eq!(resolve_icon_style(TrayIcon::Symbolic, desktop), Symbolic);
        }
    }

    pub fn test_tray() -> HushMicTray {
        tray_with_rx().0
    }

    pub fn tray_with_rx() -> (HushMicTray, std::sync::mpsc::Receiver<TrayCmd>) {
        // Labels are asserted in English; pin the catalog before the
        // process-global loader initializes lazily.
        crate::i18n::pin_english();
        let (tx, rx) = std::sync::mpsc::channel();
        let tray = HushMicTray {
            cfg: Config::default(),
            profile: Config::default().profile_for(None),
            mics: vec![Source {
                name: "alsa_input.test".into(),
                description: "Test Mic".into(),
            }],
            cmd_tx: tx,
            status: TrayStatus::Off,
            mode: RunMode::Suppress,
            engine: None,
            engine_light_configured: false,
            icon_style: IconStyle::Color,
            extras: TrayExtras::default(),
        };
        (tray, rx)
    }

    /// The groups of the menu, a submenu by its name.
    fn layout(tray: &HushMicTray) -> Vec<Vec<String>> {
        let labels = |r: Radio| r.options.into_iter().map(|(l, _)| l);
        let mut groups = vec![vec![]];
        for e in tray.entries() {
            let g = groups.last_mut().unwrap();
            match e {
                Entry::Separator => groups.push(vec![]),
                Entry::Note(l) => g.push(format!("({l})")),
                Entry::Command(l, _) => g.push(l),
                Entry::Choice(r) => g.extend(labels(r)),
                Entry::Submenu(l, r) => g.push(format!("{l}: {}", labels(r).count())),
            }
        }
        groups
    }

    #[test]
    fn the_menu_is_the_same_on_every_system() {
        let mut tray = test_tray();
        let usual = [
            vec!["Open HushMic"],
            vec![
                "Noise suppression",
                "Noise suppression off",
                "Mute",
                "Turn off HushMic",
            ],
            vec!["Microphone: 2", "Strength: 4"],
            vec!["Quit HushMic"],
        ];
        assert_eq!(layout(&tray), usual);
        tray.extras.notice = Some(TrayNotice::Reconnecting);
        tray.extras.cleaning = 2;
        let with_lines = layout(&tray);
        assert_eq!(with_lines[0], ["(Reconnecting…)", "(Cleaning 2 files…)"]);
        assert_eq!(with_lines[1..], usual);
    }

    #[test]
    fn a_pick_shows_at_once_and_goes_to_the_main_loop() {
        let (mut tray, rx) = tray_with_rx();
        tray.pick(Pick::Mode(RunMode::Mute));
        assert_eq!(tray.modes().marked, Some(2));
        assert!(matches!(
            rx.try_recv(),
            Ok(TrayCmd::SetMode(Some(RunMode::Mute)))
        ));
        // the window may ask first: the mark stays until it happens
        tray.pick(Pick::Off);
        assert_eq!(tray.modes().marked, Some(2));
        assert!(matches!(rx.try_recv(), Ok(TrayCmd::AskOff)));
        tray.pick(Pick::Mic(Some("alsa_input.test".into())));
        assert_eq!(tray.microphones().marked, Some(1));
        assert!(matches!(rx.try_recv(), Ok(TrayCmd::SelectMic(Some(m))) if m == "alsa_input.test"));
        tray.pick(Pick::Mic(None));
        assert_eq!(tray.microphones().marked, Some(0));
        assert!(matches!(rx.try_recv(), Ok(TrayCmd::SelectMic(None))));
        tray.pick(Pick::Strength(12.0));
        assert_eq!(tray.strengths().marked, Some(1));
        assert!(matches!(rx.try_recv(), Ok(TrayCmd::SetAttn(v)) if v == 12.0));
        tray.pick(Pick::Open);
        assert!(matches!(rx.try_recv(), Ok(TrayCmd::Open)));
        tray.pick(Pick::Quit);
        assert!(matches!(rx.try_recv(), Ok(TrayCmd::AskQuit)));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn an_unplugged_choice_is_listed_marked_and_does_nothing() {
        let (mut tray, rx) = tray_with_rx();
        tray.cfg.mic = Some("alsa_input.rode".into());
        tray.extras.absent_name = Some("RODE NT-USB".into());
        for (slot, at) in [(None, 2), (Some(0), 1), (Some(9), 2)] {
            tray.extras.absent_slot = slot;
            let r = tray.microphones();
            assert_eq!(r.marked, Some(at), "{slot:?}");
            assert_eq!(
                r.options[at],
                ("RODE NT-USB · unplugged".into(), Pick::AbsentMic)
            );
        }
        tray.pick(Pick::AbsentMic);
        assert!(rx.try_recv().is_err());
        assert_eq!(tray.cfg.mic.as_deref(), Some("alsa_input.rode"));
        // a strength from elsewhere marks none
        tray.profile.attn_limit = 18.0;
        assert_eq!(tray.strengths().marked, None);
    }

    #[test]
    fn the_status_line_follows_the_snapshot() {
        use crate::appstate::mock::{state, Scenario};
        for (scenario, want) in [
            (Scenario::OnInCall, None),
            (Scenario::Bypass, None),
            (Scenario::Muted, None),
            (Scenario::Starting, None),
            (Scenario::Off, None),
            (Scenario::LightForNow, Some(TrayNotice::Light)),
            (Scenario::UnfilteredForNow, Some(TrayNotice::Unfiltered)),
            (Scenario::Reconnecting, Some(TrayNotice::Reconnecting)),
            (Scenario::NeedsAttention, Some(TrayNotice::Attention)),
            (Scenario::PipewireUnreachable, Some(TrayNotice::Attention)),
            (
                Scenario::MicUnplugged,
                Some(TrayNotice::StandIn(
                    "RODE NT-USB".into(),
                    "Built-in Audio".into(),
                )),
            ),
        ] {
            assert_eq!(notice_for(&state(scenario)), want, "{scenario:?}");
        }
        // The daemon heard 10 s of silence from a present mic.
        let mut s = state(Scenario::OnInCall);
        s.mic.silent = true;
        let mic = s.description_of(s.mic.active.as_deref().unwrap()).unwrap();
        assert_eq!(notice_for(&s), Some(TrayNotice::Silent(mic.to_string())));
        s.mode = Mode::Off;
        assert_eq!(notice_for(&s), None, "off: nothing to say");
        // An unplugged mic says that instead.
        let mut s = state(Scenario::MicUnplugged);
        s.mic.silent = true;
        assert!(matches!(notice_for(&s), Some(TrayNotice::StandIn(..))));
        // With none standing in (the daemon's fallback names nobody, or
        // the chosen one), apps hear nothing.
        for active in [None, s.mic.selected.clone()] {
            let mut s = state(Scenario::MicUnplugged);
            s.mic.active = active;
            assert_eq!(
                notice_for(&s),
                Some(TrayNotice::Unplugged("RODE NT-USB".into()))
            );
        }
        // A fallback in bypass is not audible as one: no line.
        let mut s = state(Scenario::UnfilteredForNow);
        s.mode = Mode::Bypass;
        assert_eq!(notice_for(&s), None);
        // Light by choice is not a fallback.
        let mut s = state(Scenario::LightForNow);
        s.engine.configured_light = true;
        assert_eq!(notice_for(&s), None);
    }

    #[test]
    fn the_extras_name_the_default_and_the_absent_mic() {
        use crate::appstate::mock::{state, Scenario};
        let x = TrayExtras::of(&state(Scenario::OnInCall));
        assert_eq!(x.notice, None);
        assert_eq!(x.default_name.as_deref(), Some("Built-in Audio"));
        assert_eq!(x.absent_name, None);
        let x = TrayExtras::of(&state(Scenario::MicUnplugged));
        assert_eq!(x.absent_name.as_deref(), Some("RODE NT-USB"));
        assert_eq!(x.absent_slot, Some(0), "first, where it was");
        // Without PipeWire nothing is known by name.
        let x = TrayExtras::of(&state(Scenario::PipewireUnreachable));
        assert_eq!(x.default_name, None);
    }
}
