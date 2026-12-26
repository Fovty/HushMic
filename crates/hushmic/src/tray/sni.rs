// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The tray icon on Linux: [`HushMicTray`] as a StatusNotifierItem.

// ksni menu literals already set every field; the trailing `..Default::default()`
// is kept intentionally as forward-compat across ksni versions.
#![allow(clippy::needless_update)]

use super::{Entry, HushMicTray, IconStyle, Radio, TrayCmd, TrayStatus};
use crate::diagnostics::EngineTier;
use crate::tr;
use ksni::menu::{RadioGroup, RadioItem, StandardItem, SubMenu};
use ksni::{MenuItem, Tray};

/// The name handed to the SNI host, for a status, a style and a sandbox.
///
/// Inside a Flatpak only app-ID-prefixed icon names are exported to the host
/// theme (~/.local/share/flatpak/exports/share/icons on the host
/// XDG_DATA_DIRS), so the host can resolve
/// `<app-id>-tray[-state]` and `<app-id>-mono[-state]-symbolic` but never the bare `hushmic-tray`
/// set — the manifest installs both ladders under the prefixed names only.
/// The pixmap fallback stays the safety net for hosts that resolve nothing.
fn sni_icon_name(status: TrayStatus, style: IconStyle, app_id: Option<&str>) -> String {
    let name = status.themed_icon_name(style);
    match app_id {
        Some(id) => {
            let suffix = name
                .strip_prefix("hushmic")
                .expect("tray icon names start with 'hushmic'");
            format!("{id}{suffix}")
        }
        None => name,
    }
}

impl Tray for HushMicTray {
    fn id(&self) -> String {
        "hushmic".into()
    }
    fn title(&self) -> String {
        match self.status {
            TrayStatus::Bypass => tr!("tray-title-bypass"),
            TrayStatus::Mute => tr!("tray-title-muted"),
            TrayStatus::Error => tr!("tray-title-attention"),
            TrayStatus::Active => match self.engine {
                Some(EngineTier::Passthrough) => tr!("tray-title-unfiltered"),
                Some(EngineTier::Light) if !self.engine_light_configured => {
                    tr!("tray-title-light")
                }
                _ => tr!("tray-title"),
            },
            TrayStatus::Off => tr!("tray-title"),
        }
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.tip(),
            ..Default::default()
        }
    }
    fn icon_name(&self) -> String {
        sni_icon_name(
            self.shown_status(),
            self.icon_style,
            crate::sandbox::flatpak_app_id(),
        )
    }
    fn icon_theme_path(&self) -> String {
        // Read per call, not cached: ksni re-queries on every property fetch
        // and the var is set once by the AppImage wrapper before launch.
        // Unset => empty string => the host falls back to the system theme.
        std::env::var("HUSHMIC_TRAY_THEME_DIR").unwrap_or_default()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        // Embedded copies of the coloured icons, for setups where the named
        // lookup cannot resolve (raw cargo-build runs without the installed
        // ladder, SNI hosts that ignore IconThemePath). These stay coloured
        // whatever `tray_icon` says: a pixmap is pixels, so nothing on the
        // host side could recolor a symbolic one for the panel it lands on.
        // Hosts prefer IconName whenever it resolves.
        crate::branding::tray_icon_rgba(self.shown_status().icon_name())
            .into_iter()
            .map(|(w, h, mut data)| {
                // RGBA -> the SNI spec's network-order ARGB32.
                for px in data.as_chunks_mut::<4>().0.iter_mut() {
                    px.rotate_right(1);
                }
                ksni::Icon {
                    width: w as i32,
                    height: h as i32,
                    data,
                }
            })
            // A switch of the desktop's light or dark style changes the
            // pixmaps by one clear pixel, so the host is told the icon
            // changed and draws the named one again in the panel's new
            // colours (Plasma kept the old colour until a restart).
            .chain(
                (self.extras.system_theme == Some(crate::appstate::Theme::Light)).then(|| {
                    ksni::Icon {
                        width: 1,
                        height: 1,
                        data: vec![0; 4],
                    }
                }),
            )
            .collect()
    }

    /// A left click, where the host sends Activate: the window.
    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.cmd_tx.send(TrayCmd::Open);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        self.entries().into_iter().map(item).collect()
    }
}

fn item(e: Entry) -> MenuItem<HushMicTray> {
    match e {
        Entry::Note(label) => StandardItem {
            label,
            enabled: false,
            ..Default::default()
        }
        .into(),
        Entry::Separator => MenuItem::Separator,
        Entry::Command(label, pick) => StandardItem {
            label,
            activate: Box::new(move |t: &mut HushMicTray| t.pick(pick.clone())),
            ..Default::default()
        }
        .into(),
        Entry::Choice(r) => radio(r).into(),
        Entry::Submenu(label, r) => SubMenu {
            label,
            submenu: vec![radio(r).into()],
            ..Default::default()
        }
        .into(),
    }
}

fn radio(r: Radio) -> RadioGroup<HushMicTray> {
    // an index past the end checks no entry
    let selected = r.marked.unwrap_or(r.options.len());
    let (labels, picks): (Vec<_>, Vec<_>) = r.options.into_iter().unzip();
    RadioGroup {
        selected,
        select: Box::new(move |t: &mut HushMicTray, i| {
            if let Some(p) = picks.get(i) {
                t.pick(p.clone());
            }
        }),
        options: labels
            .into_iter()
            .map(|label| RadioItem {
                label,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{test_tray, tray_with_rx, ALL_STATUS};
    use super::super::{TrayExtras, TrayNotice, STRENGTHS};
    use super::*;
    use crate::config::ActiveProfile;
    use crate::controller::RunMode;
    use crate::pipewire::Source;

    #[test]
    fn inside_a_flatpak_both_ladders_use_the_app_id_prefix() {
        let id = "io.github.fovty.HushMic";
        assert_eq!(
            sni_icon_name(TrayStatus::Active, IconStyle::Symbolic, Some(id)),
            "io.github.fovty.HushMic-mono-symbolic"
        );
        assert_eq!(
            sni_icon_name(TrayStatus::Mute, IconStyle::Symbolic, Some(id)),
            "io.github.fovty.HushMic-mono-mute-symbolic"
        );
        assert_eq!(
            sni_icon_name(TrayStatus::Mute, IconStyle::Color, Some(id)),
            "io.github.fovty.HushMic-tray-mute"
        );
        // Outside a sandbox the name is handed over unchanged.
        for style in [IconStyle::Color, IconStyle::Symbolic] {
            for s in ALL_STATUS {
                assert_eq!(
                    sni_icon_name(s, style, None),
                    s.themed_icon_name(style),
                    "{s:?}/{style:?}"
                );
            }
        }
    }

    #[test]
    fn the_tray_hands_the_host_its_resolved_style() {
        let mut tray = test_tray();
        tray.status = TrayStatus::Active;
        assert_eq!(tray.icon_name(), "hushmic-tray");
        tray.icon_style = IconStyle::Symbolic;
        assert_eq!(tray.icon_name(), "hushmic-mono-symbolic");
        // The embedded pixmap fallback stays the coloured set either way.
        assert!(!tray.icon_pixmap().is_empty());
    }

    #[test]
    fn the_tooltip_says_the_state_the_apps_and_the_mic() {
        use crate::appstate::mock::{state, Scenario};
        let mut tray = test_tray();
        tray.status = TrayStatus::Active;
        let mut s = state(Scenario::OnInCall);
        s.apps.using.truncate(1);
        tray.extras = TrayExtras::of(&s);
        let app = s.apps.using[0].name.clone().unwrap();
        let mic = s
            .description_of(s.mic.active.as_deref().unwrap())
            .unwrap()
            .to_owned();
        assert_eq!(tray.tip(), format!("HushMic: on · {app} · {mic}"));
        tray.status = TrayStatus::Mute;
        assert!(tray.tip().starts_with("HushMic: muted · "));
        tray.status = TrayStatus::Bypass;
        assert!(tray.tip().starts_with("HushMic: noise suppression off · "));
        tray.status = TrayStatus::Off;
        assert_eq!(tray.tip(), "HushMic: off", "off: nothing else to say");
        // no app: the state and the mic
        tray.status = TrayStatus::Active;
        tray.extras.apps = None;
        assert_eq!(tray.tip(), format!("HushMic: on · {mic}"));
        assert_eq!(tray.tool_tip().title, tray.tip());
    }

    #[test]
    fn an_unplugged_or_silent_mic_badges_the_icon() {
        let mut tray = test_tray();
        tray.status = TrayStatus::Active;
        let on = tray.icon_name();
        for notice in [
            TrayNotice::Unplugged("RODE NT-USB".into()),
            TrayNotice::Silent("RODE NT-USB".into()),
        ] {
            tray.extras.notice = Some(notice.clone());
            assert_eq!(tray.shown_status(), TrayStatus::Error, "{notice:?}");
            assert_ne!(tray.icon_name(), on);
            // the title still says the state; the status line says why
            assert_eq!(tray.title(), "HushMic");
        }
        // another microphone stands in: the calls are clean, no red
        tray.extras.notice = Some(TrayNotice::StandIn("RODE NT-USB".into(), "Jabra".into()));
        assert_eq!(tray.shown_status(), TrayStatus::Active);
        assert_eq!(tray.icon_name(), on);
        assert_eq!(
            tray.status_text().unwrap(),
            "RODE NT-USB unplugged · using Jabra"
        );
        // off stays off
        tray.status = TrayStatus::Off;
        assert_eq!(tray.shown_status(), TrayStatus::Off);
        // a light model or reconnecting is no badge
        tray.status = TrayStatus::Active;
        tray.extras.notice = Some(TrayNotice::Light);
        assert_eq!(tray.shown_status(), TrayStatus::Active);
    }

    #[test]
    fn a_theme_switch_tells_the_host_the_icon_changed() {
        use crate::appstate::Theme;
        let mut tray = test_tray();
        tray.status = TrayStatus::Active;
        tray.extras.system_theme = Some(Theme::Dark);
        let dark = tray.icon_pixmap();
        tray.extras.system_theme = Some(Theme::Light);
        let light = tray.icon_pixmap();
        assert_ne!(
            dark.iter().map(|i| (i.width, i.height)).collect::<Vec<_>>(),
            light
                .iter()
                .map(|i| (i.width, i.height))
                .collect::<Vec<_>>(),
            "the pixmaps differ, so ksni sends NewIcon"
        );
        // the drawn ones are the same
        assert_eq!(dark.len() + 1, light.len());
    }

    #[test]
    fn title_reflects_status() {
        let mut tray = test_tray();
        for (status, want) in [
            (TrayStatus::Active, "HushMic"),
            (TrayStatus::Off, "HushMic"),
            (TrayStatus::Bypass, "HushMic (noise suppression off)"),
            (TrayStatus::Mute, "HushMic (muted)"),
            (TrayStatus::Error, "HushMic (needs attention)"),
        ] {
            tray.status = status;
            assert_eq!(tray.title(), want, "{status:?}");
        }
        // The engine tier shows only while suppressing, and a light tier
        // only when the quality model was asked for.
        tray.status = TrayStatus::Active;
        tray.engine = Some(EngineTier::Light);
        assert_eq!(tray.title(), "HushMic (light model)");
        tray.engine = Some(EngineTier::Passthrough);
        assert_eq!(tray.title(), "HushMic (noise suppression paused)");
        tray.status = TrayStatus::Mute;
        assert_eq!(tray.title(), "HushMic (muted)");
        tray.status = TrayStatus::Active;
        tray.engine = Some(EngineTier::Light);
        tray.engine_light_configured = true;
        assert_eq!(tray.title(), "HushMic");
    }

    /// Unfiltered for now: the call hears raw voice, so the icon is the
    /// bypass one, in the name and in the pixmaps.
    #[test]
    fn an_unfiltered_chain_shows_the_bypass_icon() {
        let mut tray = test_tray();
        tray.status = TrayStatus::Active;
        tray.engine = Some(EngineTier::Passthrough);
        assert_eq!(tray.icon_name(), "hushmic-tray-bypass");
        assert_eq!(
            tray.icon_pixmap().len(),
            crate::branding::tray_icon_rgba("hushmic-tray-bypass").len()
        );
        tray.engine = Some(EngineTier::Quality);
        assert_eq!(tray.icon_name(), "hushmic-tray");
        // Muted stays muted whatever the engine does.
        tray.status = TrayStatus::Mute;
        tray.engine = Some(EngineTier::Passthrough);
        assert_eq!(tray.icon_name(), "hushmic-tray-mute");
    }

    fn submenu<'a>(menu: &'a [MenuItem<HushMicTray>], label: &str) -> &'a RadioGroup<HushMicTray> {
        let sub = menu
            .iter()
            .find_map(|i| match i {
                MenuItem::SubMenu(s) if s.label == label => Some(s),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} submenu"));
        match sub.submenu.first() {
            Some(MenuItem::RadioGroup(g)) => g,
            _ => panic!("{label} submenu must hold a radio group"),
        }
    }

    fn labels(g: &RadioGroup<HushMicTray>) -> Vec<String> {
        g.options.iter().map(|o| o.label.clone()).collect()
    }

    /// The defaults say 24 dB, the RODE profile in effect says maximum —
    /// the radio must show the profile.
    #[test]
    fn strength_shows_the_active_profile_weakest_first() {
        let mut tray = test_tray();
        tray.cfg.attn_limit = 24.0;
        tray.profile = ActiveProfile {
            device: Some("alsa_input.test".into()),
            saved: true,
            model: "dpdfnet8_48khz_hr".into(),
            attn_limit: 100.0,
            noise_gate: false,
            noise_gate_level: -60.0,
            raw: false,
        };
        let menu = tray.menu();
        let g = submenu(&menu, "Strength");
        assert_eq!(labels(g), ["Gentle", "Medium", "Strong", "Maximum"]);
        assert_eq!(g.selected, 3);
        tray.profile.attn_limit = 6.0;
        assert_eq!(submenu(&tray.menu(), "Strength").selected, 0);
        // A strength set elsewhere matches no entry: none is checked.
        tray.profile.attn_limit = 18.0;
        assert_eq!(submenu(&tray.menu(), "Strength").selected, STRENGTHS.len());
    }

    #[test]
    fn a_strength_click_updates_the_profile_shown_not_the_defaults() {
        let (mut tray, rx) = tray_with_rx();
        let defaults = tray.cfg.attn_limit;
        let menu = tray.menu();
        (submenu(&menu, "Strength").select)(&mut tray, 2);
        assert_eq!(tray.profile.attn_limit, 24.0);
        assert_eq!(tray.cfg.attn_limit, defaults);
        assert!(matches!(rx.try_recv(), Ok(TrayCmd::SetAttn(v)) if v == 24.0));
        assert!(rx.try_recv().is_err(), "exactly one command per activation");
    }

    fn mode_radio(menu: &[MenuItem<HushMicTray>]) -> &RadioGroup<HushMicTray> {
        menu.iter()
            .find_map(|i| match i {
                MenuItem::RadioGroup(g) => Some(g),
                _ => None,
            })
            .expect("the mode radio sits in the top level")
    }

    #[test]
    fn mode_radio_labels_and_selection() {
        let mut tray = test_tray(); // Config::default() is enabled
        let menu = tray.menu();
        let g = mode_radio(&menu);
        assert_eq!(
            labels(g),
            [
                "Noise suppression",
                "Noise suppression off",
                "Mute",
                "Turn off HushMic"
            ]
        );
        assert_eq!(g.selected, 0, "enabled + Suppress selects the first entry");

        tray.mode = RunMode::Bypass;
        assert_eq!(mode_radio(&tray.menu()).selected, 1);
        tray.mode = RunMode::Mute;
        assert_eq!(mode_radio(&tray.menu()).selected, 2);

        // Disabled wins over whatever mode is remembered.
        tray.cfg.enabled = false;
        assert_eq!(mode_radio(&tray.menu()).selected, 3);
    }

    #[test]
    fn mode_radio_select_sends_commands() {
        let (mut tray, rx) = tray_with_rx();
        tray.status = TrayStatus::Active;
        let menu = tray.menu();
        let g = mode_radio(&menu);

        (g.select)(&mut tray, 2);
        assert!(matches!(
            rx.try_recv(),
            Ok(TrayCmd::SetMode(Some(RunMode::Mute)))
        ));
        assert!(tray.cfg.enabled, "mute is a chain-alive state");
        assert_eq!(tray.mode, RunMode::Mute, "optimistic local state update");

        (g.select)(&mut tray, 3);
        assert!(matches!(rx.try_recv(), Ok(TrayCmd::AskOff)));
        // the daemon may ask first (an app uses HushMic): Off shows once
        // it happens
        assert!(tray.cfg.enabled, "no optimistic Off");
        tray.cfg.enabled = false;

        // From Off, picking a chain-alive state re-enables with that mode.
        (g.select)(&mut tray, 1);
        assert!(matches!(
            rx.try_recv(),
            Ok(TrayCmd::SetMode(Some(RunMode::Bypass)))
        ));
        assert!(tray.cfg.enabled);
        assert!(rx.try_recv().is_err(), "exactly one command per activation");
    }

    #[test]
    fn icon_theme_path_follows_the_env_var() {
        // Set + unset probed inside ONE test: the var is process-global and
        // the test harness runs tests on parallel threads.
        let tray = test_tray();
        std::env::remove_var("HUSHMIC_TRAY_THEME_DIR");
        assert_eq!(tray.icon_theme_path(), "");
        std::env::set_var("HUSHMIC_TRAY_THEME_DIR", "/opt/hushmic/icons");
        assert_eq!(tray.icon_theme_path(), "/opt/hushmic/icons");
        std::env::remove_var("HUSHMIC_TRAY_THEME_DIR");
        assert_eq!(tray.icon_theme_path(), "");
    }

    #[test]
    fn the_microphone_submenu_names_the_default_and_an_absent_choice() {
        let mut tray = test_tray();
        assert_eq!(
            labels(submenu(&tray.menu(), "Microphone")),
            ["System default", "Test Mic"]
        );
        tray.extras.default_name = Some("Built-in Audio".into());
        assert_eq!(
            labels(submenu(&tray.menu(), "Microphone"))[0],
            "System default (Built-in Audio)"
        );
        // The chosen mic is unplugged: an extra entry, selected, by its
        // display name once the snapshot knows it, else by node name.
        tray.cfg.mic = Some("alsa_input.rode".into());
        let menu = tray.menu();
        let g = submenu(&menu, "Microphone");
        assert_eq!(labels(g).last().unwrap(), "alsa_input.rode · unplugged");
        assert_eq!(g.selected, 2);
        tray.extras.absent_name = Some("RODE NT-USB".into());
        assert_eq!(
            labels(submenu(&tray.menu(), "Microphone")).last().unwrap(),
            "RODE NT-USB · unplugged"
        );
        // Seen first in the list last time: it keeps that place.
        tray.extras.absent_slot = Some(0);
        let menu = tray.menu();
        let g = submenu(&menu, "Microphone");
        assert_eq!(
            labels(g),
            [
                "System default (Built-in Audio)",
                "RODE NT-USB · unplugged",
                "Test Mic"
            ]
        );
        assert_eq!(g.selected, 1);
        tray.extras.absent_slot = None;
        // A present mic gets no extra entry.
        tray.cfg.mic = Some("alsa_input.test".into());
        let menu = tray.menu();
        let g = submenu(&menu, "Microphone");
        assert_eq!(g.options.len(), 2);
        assert_eq!(g.selected, 1);
    }

    #[test]
    fn picking_a_microphone_sends_it_and_the_absent_entry_does_nothing() {
        let (mut tray, rx) = tray_with_rx();
        tray.cfg.mic = Some("alsa_input.rode".into());
        let menu = tray.menu();
        let g = submenu(&menu, "Microphone");
        (g.select)(&mut tray, 2);
        assert!(
            rx.try_recv().is_err(),
            "the unplugged entry is already chosen"
        );
        (g.select)(&mut tray, 1);
        assert!(matches!(rx.try_recv(), Ok(TrayCmd::SelectMic(Some(m))) if m == "alsa_input.test"));
        (g.select)(&mut tray, 0);
        assert!(matches!(rx.try_recv(), Ok(TrayCmd::SelectMic(None))));
        assert_eq!(tray.cfg.mic, None);
        // The unplugged entry in its own place, before "Test Mic".
        tray.cfg.mic = Some("alsa_input.rode".into());
        tray.extras.absent_slot = Some(0);
        let menu = tray.menu();
        let g = submenu(&menu, "Microphone");
        (g.select)(&mut tray, 1);
        assert!(rx.try_recv().is_err(), "already chosen");
        (g.select)(&mut tray, 2);
        assert!(matches!(rx.try_recv(), Ok(TrayCmd::SelectMic(Some(m))) if m == "alsa_input.test"));
    }

    /// The menu's top level: (status line,) Open HushMic, the modes, the
    /// two submenus, Quit.
    fn layout(menu: &[MenuItem<HushMicTray>]) -> Vec<Vec<String>> {
        let mut groups: Vec<Vec<String>> = vec![vec![]];
        for item in menu {
            let g = groups.last_mut().unwrap();
            match item {
                MenuItem::Separator => groups.push(vec![]),
                MenuItem::Standard(s) => g.push(s.label.clone()),
                MenuItem::Checkmark(c) => g.push(c.label.clone()),
                MenuItem::SubMenu(m) => g.push(format!("{} ▸", m.label)),
                MenuItem::RadioGroup(r) => g.extend(labels(r)),
            }
        }
        groups
    }

    #[test]
    fn the_menu_has_its_groups_in_order() {
        let menu = test_tray().menu();
        assert_eq!(
            layout(&menu),
            [
                vec!["Open HushMic"],
                vec![
                    "Noise suppression",
                    "Noise suppression off",
                    "Mute",
                    "Turn off HushMic"
                ],
                vec!["Microphone ▸", "Strength ▸"],
                vec!["Quit HushMic"],
            ]
        );
    }

    #[test]
    fn the_status_line_shows_only_when_something_is_unusual() {
        let mut tray = test_tray();
        for (notice, text) in [
            (TrayNotice::Attention, "Needs attention"),
            (TrayNotice::Reconnecting, "Reconnecting…"),
            (
                TrayNotice::Unplugged("RODE NT-USB".into()),
                "RODE NT-USB unplugged",
            ),
            (TrayNotice::Unfiltered, "Noise suppression paused for now"),
            (TrayNotice::Light, "Using Light for now"),
        ] {
            tray.extras.notice = Some(notice);
            let menu = tray.menu();
            let MenuItem::Standard(line) = &menu[0] else {
                panic!("the status line comes first")
            };
            assert_eq!(line.label, text);
            assert!(!line.enabled, "a line to read, not a command");
            assert!(matches!(menu[1], MenuItem::Separator));
            assert_eq!(layout(&menu)[1], ["Open HushMic"]);
        }
        tray.extras.notice = None;
        assert_eq!(layout(&tray.menu())[0], ["Open HushMic"]);
        // Files cleaning: a line of its own, under any other.
        tray.extras.cleaning = 2;
        assert_eq!(layout(&tray.menu())[0], ["Cleaning 2 files…"]);
        tray.extras.cleaning = 1;
        tray.extras.notice = Some(TrayNotice::Reconnecting);
        let menu = tray.menu();
        assert_eq!(layout(&menu)[0], ["Reconnecting…", "Cleaning 1 file…"]);
        assert_eq!(layout(&menu)[1], ["Open HushMic"]);
    }

    #[test]
    fn open_and_a_left_click_ask_for_the_window_and_quit_quits() {
        let (mut tray, rx) = tray_with_rx();
        let menu = tray.menu();
        let item = |label: &str| {
            menu.iter()
                .find_map(|i| match i {
                    MenuItem::Standard(s) if s.label == label => Some(s),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{label}"))
        };
        (item("Open HushMic").activate)(&mut tray);
        assert!(matches!(rx.try_recv(), Ok(TrayCmd::Open)));
        tray.activate(0, 0);
        assert!(matches!(rx.try_recv(), Ok(TrayCmd::Open)));
        (item("Quit HushMic").activate)(&mut tray);
        assert!(matches!(rx.try_recv(), Ok(TrayCmd::AskQuit)));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn the_microphone_submenu_uses_the_snapshot_names() {
        let mut tray = test_tray();
        tray.mics.push(Source {
            name: "alsa_input.other".into(),
            description: "Test Mic".into(),
        });
        // Before the first snapshot: PipeWire's names.
        assert_eq!(
            labels(submenu(&tray.menu(), "Microphone")),
            ["System default", "Test Mic", "Test Mic"]
        );
        tray.extras.mic_names = vec![
            ("alsa_input.other".into(), "Test Mic (2)".into()),
            ("alsa_input.test".into(), "Test Mic".into()),
        ];
        assert_eq!(
            labels(submenu(&tray.menu(), "Microphone")),
            ["System default", "Test Mic", "Test Mic (2)"]
        );
    }
}
