// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! First run, three steps in the whole window (no rail): 1 · which
//! microphone HushMic cleans (with a live level of the chosen one), 2 ·
//! hear it work (Live's picture: the microphone's lane above, what apps
//! hear below), 3 · use it in your apps (the default-microphone
//! and login switches, and a line that says when an app uses HushMic).
//!
//! Never forces the state: in Bypass, Muted or Off step 2 says so and
//! offers the one control that changes it.

use eframe::egui::{self, pos2, vec2, Rect, Ui};

use super::status::{cleans, no_engine, runs, stopped};
use super::util::{self, child, rect, text_as, text_at, Speak};
use super::way_out::{self, Trouble};
use super::{Cx, Feed};
use crate::appstate::{Action, AppState, Mode, Page};
use crate::diagnostics::EngineTier;
use crate::miccheck::probe::{LevelProbe, ProbeState};
use crate::miccheck::types::{Command, EngineInfo, Phase as CheckPhase, Setup};
use crate::miccheck::MicCheck;
use crate::tr;
use crate::ui::fonts::Type;
use crate::ui::icons::{self, Icon};
use crate::ui::paint::live::LiveState;
use crate::ui::paint::spectro::{Sizes, Spectro};
use crate::ui::text;
use crate::ui::tokens::{radius, Palette};
use crate::ui::widgets::{self, Button, NoteKind, PickBy, PickChoice, StepState, Switch};
use hushmic_live::proto::Output;

const MAX_W: f32 = 600.0;
/// Step 2's lanes: their height, in a wide window and in a compact one.
const LANE: (f32, f32) = (112.0, 72.0);
/// While waiting for an app, ask the daemon to look again this often.
const REFRESH_SECS: f64 = 1.0;

pub struct FirstRunPage {
    feed: Feed,
    /// Step 2's picture, as Live's: the two lanes of what the Mic check
    /// backend hears.
    spectro: Spectro,
    step_shown: Option<u8>,
    last_refresh: f64,
    /// A screenshot scene: the end state at once, the columns stay put.
    scene: bool,
    level: f32,
    /// The chosen microphone's level, in the steps that listen to it
    /// ([`probes`]).
    probe: Option<LevelProbe>,
    /// What listening for that level found out about the microphone.
    heard: ProbeState,
    /// Screenshots and tests: what it finds out, without a microphone.
    posed: Option<ProbeState>,
    /// Step 2: the Mic check backend (the chain runs while it listens,
    /// even before an app uses HushMic). It holds the picture and the take
    /// "Play the last 10 seconds" plays.
    check: Option<Box<dyn super::replay::Source>>,
    check_info: Option<EngineInfo>,
    /// Step 1: a microphone reached with the arrow keys, sent once they
    /// have been still for [`ARROW_SETTLE`] (each change restarts the
    /// chain).
    arrowed: Option<(Option<String>, f64)>,
    /// Step 3 on Windows: the choice between the ways to the apps, as long
    /// as there is one, and what the note under it said last.
    ways: way_out::Choice,
    said: Option<way_out::Words>,
    /// Step 2: the control used while it had the focus (its id). The
    /// control that replaces it takes the focus, or Continue when none
    /// does, unless something else took it meanwhile.
    handover: Option<egui::Id>,
    /// Step 2 drew a control this pass.
    control_drawn: bool,
}

/// The arrow keys rest this long before the microphone they reached is
/// chosen.
const ARROW_SETTLE: f64 = 0.4;
/// Step 1's microphone list (the kit's pick group).
const MIC_PICKS: &str = "fr-mics";

impl FirstRunPage {
    pub fn new(feed: Feed) -> FirstRunPage {
        FirstRunPage {
            feed,
            spectro: Spectro::new(),
            step_shown: None,
            last_refresh: f64::NEG_INFINITY,
            scene: false,
            level: 0.0,
            probe: None,
            heard: ProbeState::Starting,
            posed: None,
            check: None,
            check_info: None,
            arrowed: None,
            ways: way_out::Choice::default(),
            said: None,
            handover: None,
            control_drawn: false,
        }
    }

    /// Tests: whether step 2's picture holds anything.
    #[cfg(test)]
    fn has_picture(&self) -> bool {
        !self.spectro.forgotten()
    }

    pub fn prefill(&mut self, cols: usize) {
        self.scene = cols > 0;
    }

    /// Screenshots and tests: step 1 found this out about the microphone.
    pub fn pose_heard(&mut self, now: ProbeState) {
        self.posed = Some(now);
    }

    pub fn hide(&mut self, link: &crate::window::Link) {
        self.let_go(link);
        self.spectro.forget();
        self.step_shown = None;
    }

    /// Leaving the step: the microphone (step 1) or the way to the apps
    /// (step 3) that the arrows reached is chosen now.
    fn flush_arrowed(&mut self, ctx: &egui::Context, cx: &mut Cx<'_>) {
        if let Some((name, _)) = self.arrowed.take() {
            choose_arrowed(ctx, cx, name);
        }
        self.ways.flush(cx.link);
    }

    /// The window is minimised: let go of the microphone, keep the step.
    pub fn let_go(&mut self, link: &crate::window::Link) {
        self.flush(link);
        self.drop_sources();
    }

    /// The window closes: the way to the apps that the arrow keys just
    /// reached is not lost.
    pub fn flush(&mut self, link: &crate::window::Link) {
        self.ways.flush(link);
    }

    /// Let go of the microphone (the level probe, the Mic check backend).
    fn drop_sources(&mut self) {
        self.drop_probe();
        self.drop_check();
    }

    fn drop_probe(&mut self) {
        self.probe = None;
        self.heard = ProbeState::Starting;
    }

    fn drop_check(&mut self) {
        if let Some(mut c) = self.check.take() {
            c.send(Command::Visible(false));
        }
        self.check_info = None;
    }

    pub fn ui(&mut self, ui: &mut Ui, full: Rect, cx: &mut Cx<'_>) {
        let ctx = ui.ctx().clone();
        let pal = crate::ui::kit(&ctx).pal;
        let s = cx.state;
        let step = s.ui.first_run_step.unwrap_or(1).clamp(1, 3);
        if self.step_shown != Some(step) {
            self.drop_check();
            self.step_shown = Some(step);
            self.spectro.forget();
            self.handover = None;
            self.said = None;
        }
        self.tick_level(&ctx, s, step);
        self.control_drawn = false;
        if step == 3 && super::status::filtering(s) {
            cx.light.static_edge = true;
        }

        // ---- top: the steps and Skip
        let top_h = 16.0 + 32.0 + 16.0;
        let labels = [tr!("fr-step-mic"), tr!("fr-step-hear"), tr!("fr-step-apps")];
        let steps: Vec<(&str, StepState)> = labels
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let n = i as u8 + 1;
                let st = if n < step {
                    StepState::Done
                } else if n == step {
                    StepState::Current
                } else {
                    StepState::Ahead
                };
                (l.as_str(), st)
            })
            .collect();
        let mut c = child(
            ui,
            rect(
                full.left() + 24.0,
                full.top() + 16.0 + 6.0,
                full.width() - 48.0,
                20.0,
            ),
            "fr-steps",
        );
        let current = labels[usize::from(step - 1)].clone();
        let steps_name = tr!(
            "fr-steps-name",
            n = step,
            total = labels.len(),
            step = current
        );
        widgets::step_dots(&mut c, &steps_name, &steps, cx.compact);
        // Skip ends the setup from steps 1 and 2; the last step has Done
        // instead
        if step < 3 {
            let skip = tr!("fr-skip");
            let sb = Button::ghost(&skip).sm();
            let sw = sb.width(&ctx);
            if util::put(
                ui,
                rect(full.right() - 24.0 - sw, full.top() + 16.0, sw, 32.0),
                "fr-skip",
                sb,
            )
            .clicked()
            {
                self.flush_arrowed(&ctx, cx);
                finish(cx);
            }
        }

        // ---- the footer's place
        let foot_h = 16.0 + 40.0 + 16.0 + 1.0;
        let foot = Rect::from_min_max(pos2(full.left(), full.bottom() - foot_h), full.max);

        // ---- the step, centred, scrolling when the window is small
        let body = Rect::from_min_max(
            pos2(full.left(), full.top() + top_h),
            pos2(full.right(), foot.top()),
        );
        let mut bu = child(ui, body, ("fr-body", step));
        bu.set_clip_rect(body);
        let out = egui::ScrollArea::vertical()
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: false,
                ..egui::scroll_area::ScrollSource::ALL
            })
            .id_salt(("fr-scroll", step))
            .auto_shrink([false, false])
            .show(&mut bu, |ui| {
                let area = ui.max_rect();
                let (pt, px, pb) = if cx.compact {
                    (8.0, 24.0, 16.0)
                } else {
                    (16.0, 32.0, 24.0)
                };
                let w = (area.width() - 2.0 * px).min(MAX_W);
                let x = area.left() + ((area.width() - w) / 2.0).max(px);
                let y = area.top() + pt;
                let bottom = match step {
                    1 => self.step_mic(ui, cx, x, y, w),
                    2 => self.step_hear(ui, cx, x, y, w),
                    _ => self.step_apps(ui, cx, x, y, w),
                };
                util::reach(ui, area.min, area.width(), bottom + pb);
            });
        crate::ui::widgets::scroll::bar(&bu, &out, &labels[usize::from(step - 1)]);

        // ---- bottom: Back and Continue / Done (after the step: the
        // reading and Tab order is the step, then its buttons)
        ui.painter().rect_filled(
            Rect::from_min_size(foot.min, vec2(foot.width(), 1.0)),
            0.0,
            pal.line,
        );
        if step > 1 {
            let back = tr!("fr-back");
            let b = Button::ghost(&back);
            let bw = b.width(&ctx);
            let r = util::put(
                ui,
                rect(foot.left() + 24.0, foot.top() + 17.0, bw, 40.0),
                "fr-back",
                b,
            );
            tell_step(&ctx, &r, &steps_name);
            if r.clicked() {
                self.flush_arrowed(&ctx, cx);
                cx.send(Action::UiFirstRun(Some(step - 1)));
            }
        }
        let next = if step == 3 {
            tr!("fr-done")
        } else {
            tr!("fr-continue")
        };
        let b = if mends_first(s, step, self.heard) {
            Button::secondary(&next)
        } else {
            Button::primary(&next)
        };
        let bw = b.width(&ctx);
        // step 1, where Back sits later: someone here only for their
        // recordings goes straight to Files; the question goes when the
        // window is too narrow for it
        if step == 1 {
            let room = foot.width() - 48.0 - bw - 24.0;
            let go = tr!("fr-files-go");
            let ask = tr!("fr-files-only");
            let lw = text::layout(&ctx, &go, Type::LINK, pal.ink_muted, f32::INFINITY)
                .size()
                .x;
            let q = text::layout(&ctx, &ask, Type::CAP, pal.ink_subtle, f32::INFINITY);
            let y = foot.top() + 17.0 + 11.0;
            let mut x = foot.left() + 24.0;
            if q.size().x + 6.0 + lw <= room {
                let qw = q.size().x;
                text_at(ui, q, pos2(x, y));
                x += qw + 6.0;
            }
            let mut c = child(ui, rect(x, y, lw.min(room), 18.0), "fr-files-go");
            if widgets::link(&mut c, &go, false, true).clicked() {
                self.flush_arrowed(&ctx, cx);
                cx.send(Action::UiFirstRun(None));
                cx.goto = Some(Page::Files);
            }
        }
        let r = util::put(
            ui,
            rect(foot.right() - 24.0 - bw, foot.top() + 17.0, bw, 40.0),
            "fr-next",
            b,
        );
        tell_step(&ctx, &r, &steps_name);
        // step 2's control went (filtering now): its focus comes here
        if !self.control_drawn {
            if let Some(old) = self.handover.take() {
                util::take_focus(&r, old);
            }
        }
        if r.clicked() {
            self.flush_arrowed(&ctx, cx);
            if step == 3 {
                finish(cx);
            } else {
                cx.send(Action::UiFirstRun(Some(step + 1)));
            }
        }
    }

    // ---------------------------------------------------------------- 1 · microphone

    fn step_mic(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, x: f32, y: f32, w: f32) -> f32 {
        let ctx = ui.ctx().clone();
        let pal = crate::ui::kit(&ctx).pal;
        let s = cx.state;
        let mut y = text_as(
            ui,
            text::layout(&ctx, &tr!("fr-mic-title"), Type::H, pal.ink, w),
            pos2(x, y),
            Speak::LiveHeading(1),
        )
        .bottom()
            + 6.0;
        y = text_at(
            ui,
            text::layout(&ctx, &tr!("fr-mic-sub"), Type::SUB, pal.ink_muted, w),
            pos2(x, y),
        )
        .bottom()
            + 20.0;
        // Windows: what keeps HushMic from hearing it comes before the
        // choice, not under the list
        let deaf = super::live::deaf(s, self.heard);
        if let Some(words) = &deaf {
            y = words.note(ui, cx, NoteKind::Warn, rect(x, y, w, 400.0), true) + 20.0;
        }
        let default_now = s
            .mic
            .system_default
            .as_deref()
            .and_then(|d| s.description_of(d));
        let default_note = match default_now {
            None => tr!("fr-mic-default-none"),
            Some(now) => tr!("fr-mic-default-note", device = now.to_owned()),
        };
        let mut options: Vec<(Option<String>, String, String)> =
            vec![(None, tr!("live-system-default"), default_note)];
        for d in s.mic.devices.iter().filter(|d| d.present) {
            let note = if way_out::windows(s) {
                windows_device_note(&d.description)
            } else {
                device_note(&d.name, &d.description)
            };
            options.push((Some(d.name.clone()), d.description.clone(), note));
        }
        // this PipeWire can't record for the level: a note in its place
        let unsupported = self.heard == ProbeState::Unsupported;
        let live_capture = s.pipewire.live_capture != Some(false) && !unsupported;
        // the picks are one radio group ("1 of 4", one Tab stop, the arrows
        // move the highlight at once); the level follows it
        let mut group = crate::ui::widgets::a11y_children(
            ui,
            rect(x, y, w, 4000.0),
            egui::accesskit::Role::RadioGroup,
            &tr!("live-microphone"),
        );
        let selected = options
            .iter()
            .position(|o| o.0 == s.mic.selected)
            .unwrap_or(0);
        // each pick is its microphone (None: System default), so the
        // highlight follows the microphone when the list changes
        let keys: Vec<Option<String>> = options.iter().map(|o| o.0.clone()).collect();
        let mut picks =
            widgets::PickGroup::begin(&group, egui::Id::new(MIC_PICKS), &keys, selected);
        for (i, (_, label, note)) in options.iter().enumerate() {
            let ui = &mut group;
            let mut c = child(ui, rect(x, y, w, 200.0), ("fr-mic", i));
            picks.pick(&mut c, i, label, note);
            y = c.min_rect().bottom() + 8.0;
        }
        // a click, Space or Enter chooses at once; the arrows once they rest
        match picks.end(&group) {
            Some(PickChoice {
                index,
                by: PickBy::Activate,
            }) => {
                self.arrowed = None;
                if index != selected {
                    cx.send(Action::SelectMic(options[index].0.clone()));
                }
            }
            Some(PickChoice {
                index,
                by: PickBy::Arrow,
            }) => self.arrowed = Some((options[index].0.clone(), cx.now)),
            None => {}
        }
        if let Some((name, at)) = self.arrowed.clone() {
            let left = at + ARROW_SETTLE - cx.now;
            if left <= 0.0 {
                self.arrowed = None;
                choose_arrowed(&ctx, cx, name);
            } else {
                crate::ui::motion::repaint_in(&ctx, std::time::Duration::from_secs_f64(left));
            }
        }
        // the chosen microphone's live level in one fixed slot under the
        // list, so picking another never moves the page
        y += 4.0;
        if deaf.is_some() {
            return y - 12.0;
        }
        if live_capture {
            let mut c = child(ui, rect(x, y, w, 14.0), "fr-level");
            widgets::level_meter(&mut c, &tr!("fr-level"), self.level, 32, false);
            y += 14.0 + 6.0;
            y = text_at(
                ui,
                text::layout(&ctx, &tr!("fr-level-cap"), Type::CAP, pal.ink_subtle, w),
                pos2(x, y),
            )
            .bottom();
        } else {
            y = text_at(
                ui,
                text::layout(&ctx, &tr!("fr-level-old"), Type::CAP, pal.ink_subtle, w),
                pos2(x, y),
            )
            .bottom();
        }
        y += 20.0;
        // Windows: a missing way to the apps is step 3's to say
        if stopped(s) && way_out::trouble(s).is_none() {
            // HushMic can't work: what is wrong and what to do, in place
            // of the engine line
            return super::live::attention(ui, cx, self.heard, x, y + 8.0, w);
        }
        if s.mode != Mode::Off && way_out::trouble(s).is_some() {
            return y - 20.0;
        }
        let (line, dot) = if s.mode == Mode::Off {
            (tr!("fr-engine-off"), pal.line_strong)
        } else if runs(s) {
            (tr!("fr-engine-ready"), pal.accent)
        } else {
            (tr!("fr-engine-starting"), pal.line_strong)
        };
        ui.painter().circle_filled(pos2(x + 3.0, y + 9.0), 3.0, dot);
        text_at(
            ui,
            text::layout(&ctx, &line, Type::CAP, pal.ink_subtle, w - 14.0),
            pos2(x + 14.0, y),
        )
        .bottom()
    }

    /// The chosen microphone's level, and what listening for it found out.
    /// Step 2 goes on with step 1's: that is said at once there.
    fn tick_level(&mut self, ctx: &egui::Context, s: &AppState, step: u8) {
        if !probes(s, step) {
            self.drop_probe();
            return;
        }
        match self.feed {
            Feed::Demo => {
                // a still level, for mock windows
                self.level = 0.62;
                self.heard = heard(self.heard, self.posed.unwrap_or(ProbeState::Live(0.62)));
            }
            Feed::Meter => {
                let node = crate::miccheck::probe::target(s);
                if self
                    .probe
                    .as_ref()
                    .is_none_or(|p| p.node() != node.as_deref())
                {
                    self.probe = Some(LevelProbe::start(node, util::wake(ctx)));
                }
                let probe = self.probe.as_ref().expect("started above");
                self.level = probe.level().unwrap_or(0.0);
                self.heard = heard(self.heard, probe.state());
            }
        }
    }

    // ---------------------------------------------------------------- 2 · hear it work

    fn step_hear(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, x: f32, y: f32, w: f32) -> f32 {
        let s = cx.state;
        // Windows: a missing way to the apps is step 3's to say
        let stopped = stopped(s) && way_out::trouble(s).is_none();
        if stopped || super::live::deaf(s, self.heard).is_some() {
            // nothing to hear: what is wrong and what to do, and the
            // microphone stays closed
            self.drop_check();
            self.spectro.forget();
            return super::live::attention(ui, cx, self.heard, x, y, w);
        }
        let ctx = ui.ctx().clone();
        let kit = crate::ui::kit(&ctx);
        let pal = kit.pal;
        let target = hear_state(s);
        let sounding = matches!(
            target,
            LiveState::On | LiveState::Bypass | LiveState::Muted | LiveState::Unfiltered
        );
        // the window's lit top edge while HushMic filters, as on Live
        if cleans(s) {
            cx.light.static_edge = true;
        }
        // The backend listens (the chain runs for it) and holds the
        // picture; a scene opens on the end state, its take there.
        let take = if self.scene { SCENE_TAKE } else { 0 };
        let check = listen(
            &mut self.check,
            &mut self.check_info,
            self.feed,
            take,
            &ctx,
            s,
        );
        let v = check.view(cx.now);
        let moving = match check.picture() {
            Some(picture) => {
                let moving = self.spectro.sync(&ctx, &picture, cx.now);
                if !moving {
                    // still: the backend wakes the page when they move
                    picture.rest();
                }
                moving
            }
            None => {
                self.spectro.forget();
                false
            }
        };
        if moving {
            crate::ui::motion::moment_repaint(&ctx);
        } else if self.feed == Feed::Demo && sounding && !self.scene {
            // the demo's ten seconds go on with the frames
            crate::ui::motion::live_repaint(&ctx);
        }
        // a card with the two lanes in it, as Live's
        let lane = if cx.compact { LANE.1 } else { LANE.0 };
        let pad = super::live::CARD_PAD + 1.0;
        let fig = rect(x, y, w, Sizes::of(cx.compact, lane).height() + 2.0 * pad);
        let p = ui.painter().clone();
        p.add(widgets::card_fill_shape(fig, &pal));
        widgets::card_edge(&p, fig, &pal);
        let pic = fig.shrink(pad);
        let name = match target {
            LiveState::On => tr!("fr-hear-pic"),
            // outside filtering the picture says what Live's says
            _ => super::live::state_name(s),
        };
        let r = ui.interact(pic, ui.id().with("fr-picture"), egui::Sense::hover());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Image, true, &name));
        super::live::describe_mic(&ctx, r.id, s);
        let silent = v.level.verdict == crate::miccheck::LevelVerdict::NoSound;
        let (mut show, _) = super::live::lanes(&ctx, s, &v, silent, 0.0, pic.width(), cx.compact);
        show.lane = lane;
        // the microphone was chosen a step ago: here its name is a name
        show.mic.select = None;
        self.spectro.paint(&ctx, &p, pic, &show);
        let mut y = fig.bottom() + 20.0;

        // the words under it, and the one control that changes the state
        let (title, sub, control) = hear_copy(s);
        let control_w = control.as_ref().map_or(0.0, |c| c.width(&ctx));
        let side = control.is_some() && w - control_w - 24.0 >= 280.0;
        let tw = if side { w - control_w - 24.0 } else { w };
        let top = y;
        y = text_as(
            ui,
            text::layout(&ctx, &title, Type::H, pal.ink, tw),
            pos2(x, y),
            Speak::LiveHeading(1),
        )
        .bottom()
            + 6.0;
        let sb = text::layout(&ctx, &sub, Type::SUB, pal.ink_muted, tw);
        let sh = sb.size().y.max(40.0);
        text_at(ui, sb, pos2(x, y));
        y += sh;
        if let Some(c) = control {
            let (cxp, cyp) = if side {
                (x + w - control_w, top)
            } else {
                (x, y + 12.0)
            };
            let (used, r) = c.show(ui, rect(cxp, cyp, control_w, 40.0), s);
            self.control_drawn = true;
            // another control replaced the one used (Unmute, then the
            // switch while bypassed): the focus moves with it
            if let Some(old) = self.handover.filter(|old| *old != r.id) {
                util::take_focus(&r, old);
                self.handover = None;
            }
            if used {
                if r.has_focus() {
                    self.handover = Some(r.id);
                }
                cx.send(c.action(s));
            }
            if !side {
                y = cyp + 40.0;
            }
        }
        if sounding {
            y = self.play_button(ui, cx, x, y + 20.0);
        }
        y += 20.0;
        text_at(
            ui,
            text::layout(
                &ctx,
                &tr!("fr-hear-later-live"),
                Type::CAP,
                pal.ink_subtle,
                w,
            ),
            pos2(x, y),
        )
        .bottom()
    }

    /// "Play the last 10 seconds": the take, cleaned, through the
    /// speakers, once, or until Stop. Disabled until there is a take.
    /// Returns its bottom.
    fn play_button(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, x: f32, y: f32) -> f32 {
        let ctx = ui.ctx().clone();
        let s = cx.state;
        // a scene shows the end state: the take is there
        let take = if self.scene { SCENE_TAKE } else { 0 };
        let v = listen(
            &mut self.check,
            &mut self.check_info,
            self.feed,
            take,
            &ctx,
            s,
        )
        .view(cx.now);
        let playing = v.phase == CheckPhase::Replaying;
        let label = if playing {
            tr!("mic-stop")
        } else {
            tr!("fr-hear-play")
        };
        let b = Button::secondary(&label)
            .icon(if playing { Icon::Stop } else { Icon::Replay })
            .enabled(playing || v.can_replay);
        let bw = b.width(&ctx);
        let mut r = util::put(ui, rect(x, y, bw, 40.0), "fr-hear-play", b);
        if !playing && !v.can_replay {
            r = r.on_hover_text(tr!("mic-st-collecting"));
        }
        if r.clicked() {
            if let Some(c) = self.check.as_mut() {
                c.send(if playing {
                    Command::Stop
                } else {
                    Command::Replay
                });
            }
            ctx.request_repaint();
        }
        if playing {
            crate::ui::motion::live_repaint(&ctx);
        }
        y + 40.0
    }

    // ---------------------------------------------------------------- 3 · use it in your apps

    fn step_apps(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, x: f32, y: f32, w: f32) -> f32 {
        let ctx = ui.ctx().clone();
        let pal = crate::ui::kit(&ctx).pal;
        let s = cx.state;
        let mut y = text_as(
            ui,
            text::layout(&ctx, &tr!("fr-apps-title"), Type::H, pal.ink, w),
            pos2(x, y),
            Speak::LiveHeading(1),
        )
        .bottom()
            + 6.0;
        // Windows: first the way to the apps. How they use it comes in its
        // place, by itself, once it is there. Before both the engine: no
        // driver is worth installing while that can't run
        let trouble = way_out::trouble(s);
        let engine = no_engine(s).and_then(|_| super::live::deaf(s, self.heard));
        let below = |y: f32| rect(x, y + 10.0, w, 4000.0);
        if engine.is_some() || trouble.is_none() {
            self.said = None;
        }
        if let Some(words) = &engine {
            y = words.note(ui, cx, NoteKind::Warn, below(y), true) + 20.0;
        } else if let Some(t) = &trouble {
            // the choice between the two, then what the chosen one needs
            if t.leaves_a_choice() {
                y = self.ways.ui(ui, cx, &tr!("set-way-win"), below(y));
            }
            let note = below(y);
            y = way_out::note(ui, cx, t, note, true);
            let words = Some(t.words(s));
            if self.said != words {
                self.said = words;
                way_out::bring_in(ui, note.with_max_y(y));
            }
            y += 20.0;
        } else {
            let mic = way_out::windows(s).then(|| way_out::microphone(s));
            let sub = match &mic {
                Some(mic) => tr!("fr-apps-sub-win", device = mic.as_str()),
                None => tr!("fr-apps-sub"),
            };
            y = text_at(
                ui,
                text::layout(&ctx, &sub, Type::SUB, pal.ink_muted, w),
                pos2(x, y),
            )
            .bottom()
                + 20.0;
            y = example(ui, x, y, w, mic.as_deref(), &pal) + 20.0;
        }
        let mut c = child(ui, rect(x, y, w, 400.0), "fr-switches");
        widgets::group(&mut c, |g| {
            if s.apps.can_set_default {
                switch_row(
                    g,
                    &tr!("set-default-mic"),
                    &tr!("fr-apps-default-cap"),
                    s.apps.set_default,
                    |v| cx.send(Action::SetDefaultMic(v)),
                );
            }
            let caption = if super::settings::autostart_blocked(s) {
                let lead = tr!("set-autostart-blocked-win");
                format!("{lead} {}", tr!("set-autostart-blocked-body-win"))
            } else {
                String::new()
            };
            let label = super::settings::autostart_label(s);
            switch_row(g, &label, &caption, s.prefs.autostart, |v| {
                cx.send(Action::SetAutostart(v))
            });
        });
        y = c.min_rect().bottom() + 20.0;
        // the status line; while waiting, the daemon looks again each second
        let status = match s.apps.using.first() {
            Some(app) => {
                let line = match &app.name {
                    Some(n) => tr!("fr-apps-using", app = n.clone()),
                    None => tr!("fr-apps-using-anon"),
                };
                Some((line, pal.accent, pal.ink))
            }
            None => {
                if cx.now - self.last_refresh >= REFRESH_SECS {
                    self.last_refresh = cx.now;
                    cx.send(Action::Refresh);
                }
                crate::ui::motion::repaint_in(
                    &ctx,
                    std::time::Duration::from_secs_f64(REFRESH_SECS),
                );
                let waiting = match (&trouble, s.outputs.chosen) {
                    _ if engine.is_some() => None,
                    (None, _) => Some(tr!("fr-apps-waiting")),
                    // the note above says it all; only VB-CABLE the user
                    // installs without HushMic
                    (
                        Some(Trouble::Installing(_) | Trouble::Removing(_) | Trouble::Restart(_)),
                        _,
                    )
                    | (_, Output::UsbMic) => None,
                    (_, Output::VbCable) => Some(tr!("fr-apps-waiting-cable-win")),
                };
                waiting.map(|w| (w, pal.line_strong, pal.ink_muted))
            }
        };
        let Some((line, dot, color)) = status else {
            return y - 20.0;
        };
        ui.painter()
            .circle_filled(pos2(x + 4.0, y + 10.0), 4.0, dot);
        // read out when an app starts using HushMic
        text_as(
            ui,
            text::layout(&ctx, &line, Type::SUB, color, w - 16.0),
            pos2(x + 16.0, y),
            Speak::Live,
        )
        .bottom()
    }
}

/// Back and Continue (or Done) carry the step ("Step 2 of 3: Hear it
/// work") as their description: they keep the focus across a step change,
/// and a screen reader's word on the focused button cut off the step
/// title's own announcement (step 2 to 3 said only "Done").
fn tell_step(ctx: &egui::Context, r: &egui::Response, steps_name: &str) {
    let d = steps_name.to_owned();
    crate::ui::widgets::a11y(ctx, r.id, |n| n.set_description(d));
}

/// A scene's demo take: columns enough for its replay to be ready.
const SCENE_TAKE: usize = 180;

/// The backend that keeps the chain listening on first-run step 2 and
/// holds the last 10 seconds (in a mock window the demo take, `take`
/// columns in).
fn listen<'a>(
    check: &'a mut Option<Box<dyn super::replay::Source>>,
    check_info: &mut Option<EngineInfo>,
    feed: Feed,
    take: usize,
    ctx: &egui::Context,
    s: &AppState,
) -> &'a mut Box<dyn super::replay::Source> {
    let info = super::replay::engine_info(s);
    let check = check.get_or_insert_with(|| match feed {
        Feed::Demo => Box::new(super::replay::DemoCheck::new(info.clone(), take, None).once()),
        Feed::Meter => Box::new(MicCheck::start(
            Setup {
                info: info.clone(),
                columns: true,
                // "Play the last 10 seconds" plays them once
                once: true,
            },
            util::wake(ctx),
        )),
    });
    if check_info.as_ref() != Some(&info) {
        if check_info.is_some() {
            check.send(Command::Engine(info.clone()));
        }
        *check_info = Some(info);
    }
    check
}

/// Done, or Skip on steps 1 and 2: first run is over, Live opens.
fn finish(cx: &mut Cx<'_>) {
    cx.send(Action::UiFirstRun(None));
    cx.goto = Some(Page::Live);
}

/// The microphone the arrows reached, once they rest: chosen if it is
/// still there (it may have been unplugged in the meantime), else the
/// highlight goes back to the chosen one.
fn choose_arrowed(ctx: &egui::Context, cx: &mut Cx<'_>, name: Option<String>) {
    let s = cx.state;
    if name == s.mic.selected {
        return;
    }
    let present = name
        .as_deref()
        .is_none_or(|n| s.mic.devices.iter().any(|d| d.name == n && d.present));
    if present {
        cx.send(Action::SelectMic(name));
    } else {
        crate::ui::widgets::PickGroup::snap(ctx, egui::Id::new(MIC_PICKS));
    }
}

/// What step 2's picture shows.
fn hear_state(s: &AppState) -> LiveState {
    if s.mode == Mode::Off {
        return LiveState::Off;
    }
    if !runs(s) {
        return LiveState::Starting;
    }
    match s.mode {
        Mode::Bypass => LiveState::Bypass,
        Mode::Mute => LiveState::Muted,
        // the adaptive engine stepped down to passthrough: nothing filters
        // (as Live; Light for now still filters)
        _ if s.engine.tier == Some(EngineTier::Passthrough) => LiveState::Unfiltered,
        _ => LiveState::On,
    }
}

/// The one control step 2 offers outside filtering.
enum Control {
    Switch(String),
    Unmute(String),
    TurnOn(String),
}

impl Control {
    fn width(&self, ctx: &egui::Context) -> f32 {
        match self {
            Control::Switch(l) => {
                crate::ui::widgets::switch::TRACK.x + 12.0 + text::width(ctx, l, Type::SWITCH)
            }
            Control::Unmute(l) => Button::secondary(l).width(ctx),
            Control::TurnOn(l) => Button::primary(l).width(ctx),
        }
    }

    /// Draw; true when used.
    fn show(&self, ui: &mut Ui, r: Rect, _s: &AppState) -> (bool, egui::Response) {
        match self {
            Control::Switch(l) => {
                let mut on = false;
                let r = util::put(
                    ui,
                    // top-aligned with the title
                    Rect::from_min_size(r.min, vec2(r.width(), 24.0)),
                    "fr-switch",
                    Switch::new(&mut on).label(l),
                );
                (r.changed(), r)
            }
            Control::Unmute(l) => {
                let r = util::put(ui, r, "fr-unmute", Button::secondary(l));
                (r.clicked(), r)
            }
            Control::TurnOn(l) => {
                let r = util::put(ui, r, "fr-turn-on", Button::primary(l));
                (r.clicked(), r)
            }
        }
    }

    fn action(&self, s: &AppState) -> Action {
        match self {
            Control::Switch(_) => Action::SetMode(Mode::Suppress),
            Control::Unmute(_) => Action::SetMode(s.unmute_to),
            Control::TurnOn(_) => Action::SetMode(Mode::Suppress),
        }
    }
}

fn hear_copy(s: &AppState) -> (String, String, Option<Control>) {
    if s.mode == Mode::Off {
        return (
            tr!("live-title-off"),
            tr!("fr-hear-off-sub"),
            Some(Control::TurnOn(tr!("live-turn-on"))),
        );
    }
    if !runs(s) {
        return (tr!("live-title-starting"), tr!("live-sub-starting"), None);
    }
    match s.mode {
        Mode::Bypass => (
            tr!("live-title-bypass"),
            tr!("fr-hear-bypass-sub"),
            Some(Control::Switch(tr!("live-switch"))),
        ),
        Mode::Mute => (
            tr!("fr-hear-muted-title"),
            tr!("fr-hear-muted-sub"),
            Some(Control::Unmute(tr!("live-unmute"))),
        ),
        _ if s.engine.tier == Some(EngineTier::Passthrough) => (
            tr!("live-title-unfiltered"),
            tr!("fr-hear-unfiltered-sub"),
            None,
        ),
        _ => (tr!("fr-hear-title"), tr!("fr-hear-sub"), None),
    }
}

/// What kind of microphone a device is, from its PipeWire name.
pub fn device_note(node: &str, description: &str) -> String {
    let n = node.to_lowercase();
    let d = description.to_lowercase();
    if n.starts_with("bluez") {
        tr!("fr-mic-bluetooth")
    } else if d.contains("headset") || n.contains("headset") {
        tr!("fr-mic-headset")
    } else if n.contains(".usb-") || n.contains("usb") {
        tr!("fr-mic-usb")
    } else if n.contains(".pci-") || n.contains("platform-") || d.contains("built-in") {
        tr!("fr-mic-builtin")
    } else {
        tr!("fr-mic-other")
    }
}

/// What listening to the chosen microphone says `now`, after `before`.
/// Windows keeps every microphone from HushMic or none: that stands while
/// the next one the user picks is tried, or its note would blink.
fn heard(before: ProbeState, now: ProbeState) -> ProbeState {
    match (before, now) {
        (ProbeState::Denied, ProbeState::Starting) => before,
        _ => now,
    }
}

/// Whether `step` listens to the microphone itself: for the level step 1
/// shows, and on Windows as long as there is no way to the apps, when the
/// daemon can't tell that another program has the microphone.
fn probes(s: &AppState, step: u8) -> bool {
    match step {
        1 => true,
        2 => s.mode != Mode::Off && way_out::trouble(s).is_some(),
        _ => false,
    }
}

/// Windows: `step` says what is wrong and has the button that mends it.
/// That one is white then, not the footer's.
fn mends_first(s: &AppState, step: u8, heard: ProbeState) -> bool {
    let words = if step == 3 && no_engine(s).is_none() {
        way_out::trouble(s).map(|t| t.words(s))
    } else {
        super::live::deaf(s, heard)
    };
    words.is_some_and(|w| w.button.is_some())
}

/// What kind of microphone a device is on Windows, where only the name
/// says it: "Microphone Array (Realtek(R) Audio)" is the computer's own.
/// The words around the device's name are in the user's language, so what
/// this doesn't know is just a microphone. The computer's own sound chip
/// has "Line In" and "Stereo Mix" too: there, only what says microphone is
/// one.
fn windows_device_note(name: &str) -> String {
    let n = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
    let what = n.split(" (").next().unwrap_or_default();
    let says_microphone = || {
        ["mic", "mik", "мик", "мік"]
            .iter()
            .any(|w| what.contains(w))
    };
    if has(&["bluetooth", "hands-free", "airpods"]) {
        tr!("fr-mic-bluetooth")
    } else if has(&["headset"]) {
        tr!("fr-mic-headset")
    } else if has(&["usb"]) {
        tr!("fr-mic-usb")
    } else if has(&["array"]) {
        tr!("fr-mic-builtin")
    } else if has(&[
        "realtek",
        "intel® smart sound",
        "intel(r) smart sound",
        "high definition audio",
    ]) {
        if says_microphone() {
            tr!("fr-mic-builtin")
        } else {
            tr!("fr-mic-input-win")
        }
    } else {
        tr!("fr-mic-other")
    }
}

/// Step 3's picture of a call app's microphone setting: a flat, small
/// illustration with its caption, "In Zoom it looks like this", drawn
/// so that nothing in it looks like a control (no field border, a quiet
/// chevron), and read as one picture. `mic`: the name the microphone
/// has there on Windows, whose field is as long as it needs, up to
/// `max` in all.
fn example(ui: &mut Ui, x: f32, y: f32, max: f32, mic: Option<&str>, pal: &Palette) -> f32 {
    let ctx = ui.ctx().clone();
    let p = ui.painter().clone();
    let shown = mic.unwrap_or("HushMic");
    // the field: 10 before the name, the chevron's 28 after it
    let inner = (text::width(&ctx, shown, Type::CAP.medium()).ceil() + 38.0)
        .min(max - 2.0 * 14.0)
        .max(220.0);
    let w = inner + 2.0 * 14.0;
    let e = text::layout(
        &ctx,
        &tr!("fr-apps-example"),
        Type::EYEBROW,
        pal.ink_subtle,
        inner,
    );
    let m = text::layout(
        &ctx,
        &tr!("live-microphone"),
        Type::CAP,
        pal.ink_muted,
        inner,
    );
    let v = text::layout_elided(&ctx, shown, Type::CAP.medium(), pal.ink, inner - 38.0);
    let h = 12.0 + e.size().y + 6.0 + m.size().y + 6.0 + 28.0 + 12.0;
    let r = rect(x, y, w, h);
    p.rect_filled(r, radius::MD, pal.surface_raised);
    let mut yy = y + 12.0;
    e.paint(&p, pos2(x + 14.0, yy));
    yy += e.size().y + 6.0;
    m.paint(&p, pos2(x + 14.0, yy));
    yy += m.size().y + 6.0;
    let field = rect(x + 14.0, yy, inner, 28.0);
    p.rect_filled(field, radius::SM, pal.surface_hover);
    v.paint_centered_y(&p, field.left() + 10.0, field.center().y);
    icons::paint(
        &p,
        Icon::Chevron,
        pos2(field.right() - 14.0, field.center().y),
        14.0,
        pal.ink_subtle,
    );
    let cap = text::layout(
        &ctx,
        &tr!("fr-apps-example-cap"),
        Type::CAP,
        pal.ink_subtle,
        2.0 * w,
    );
    let cap_y = r.bottom() + 6.0;
    let cap_bottom = cap_y + cap.size().y;
    cap.paint(&p, pos2(x, cap_y));
    // one picture for screen readers: its caption and what it shows
    let all = Rect::from_min_max(r.min, pos2(r.right().max(x + cap.size().x), cap_bottom));
    let name = match mic {
        Some(mic) => tr!("fr-apps-example-name-win", device = mic),
        None => tr!("fr-apps-example-name"),
    };
    let resp = ui.interact(all, ui.id().with("fr-apps-example"), egui::Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Image, true, &name));
    cap_bottom
}

fn switch_row(
    g: &mut widgets::GroupUi<'_>,
    label: &str,
    caption: &str,
    on: bool,
    send: impl FnOnce(bool),
) {
    let mut v = on;
    let mut changed = false;
    g.row(|ui| {
        let ctx = ui.ctx().clone();
        let pal = crate::ui::kit(&ctx).pal;
        let w = ui.available_width();
        let tw = w - 44.0 - 12.0;
        let lb = text::layout(&ctx, label, Type::LABEL, pal.ink, tw);
        let cb = (!caption.is_empty())
            .then(|| text::layout(&ctx, caption, Type::CAP, pal.ink_subtle, tw));
        let th = lb.size().y + cb.as_ref().map_or(0.0, |c| 2.0 + c.size().y);
        let o = ui.cursor().min;
        // the row keeps the switch's 29 px box; the track is centred
        let rh = th.max(29.0);
        let r = util::paint_at(ui, lb, pos2(o.x, o.y + (rh - th) / 2.0));
        // the switch (named by the label) before the caption that explains
        // it, in the reading order
        changed = util::put(
            ui,
            rect(o.x + w - 44.0, o.y + (rh - 24.0) / 2.0, 44.0, 24.0),
            ("fr-sw", label),
            Switch::new(&mut v).name(label),
        )
        .changed();
        if let Some(cb) = cb {
            text_at(ui, cb, pos2(o.x, r.bottom() + 2.0));
        }
        ui.advance_cursor_after_rect(Rect::from_min_size(o, vec2(w, rh)));
    });
    if changed {
        send(v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appstate::mock::{apply, settle, state, Scenario, Windows};
    use crate::pages::testing;
    use egui_kittest::kittest::{NodeT, Queryable};
    use hushmic_live::proto::{Job, Setup, SetupFault};

    /// `s` with `way` as the way out that is chosen.
    fn through(mut s: AppState, way: Output) -> AppState {
        apply(&mut s, &Action::SetOutput(way));
        s
    }

    /// Step `step` on a fresh PC, where neither way out is installed.
    fn fresh(step: u8, way: Output) -> AppState {
        let at = match step {
            1 => Windows::FirstRunFresh1,
            2 => Windows::FirstRunFresh2,
            _ => Windows::FirstRunFresh3,
        };
        through(state(Scenario::Windows(at)), way)
    }

    /// Step `step` with `way` installed.
    fn ready(step: u8, way: Output) -> AppState {
        let mut s = fresh(step, way);
        s.outputs.cable_bundled = true;
        apply(&mut s, &Action::SetupOutput(way));
        settle(&mut s);
        s
    }

    #[test]
    fn the_steps_move_with_continue_back_skip_and_done() {
        let mut w = testing::scenario(Scenario::FirstRun1, Page::FirstRun);
        assert!(w
            .harness
            .query_by_label("Which microphone should HushMic clean?")
            .is_some());
        w.harness.get_by_label("Continue").click();
        w.harness.run_steps(2);
        // Skip on step 2 ends the setup, as on step 1
        w.harness.get_by_label("Skip").click();
        w.harness.run_steps(2);
        let steps: Vec<Action> = w
            .link
            .sent()
            .into_iter()
            .filter(|a| matches!(a, Action::UiFirstRun(_)))
            .collect();
        assert_eq!(
            steps,
            vec![Action::UiFirstRun(Some(2)), Action::UiFirstRun(None)]
        );
        let mut w = testing::scenario(Scenario::FirstRun1, Page::FirstRun);
        w.harness.get_by_label("Skip").click();
        w.harness.run_steps(2);
        assert!(w.link.sent().starts_with(&[Action::UiFirstRun(None)]));

        // here only for recordings, step 1 goes straight to Files
        let mut w = testing::scenario(Scenario::FirstRun1, Page::FirstRun);
        assert!(w
            .harness
            .query_by_label("Only here to clean recordings?")
            .is_some());
        w.harness.get_by_label("Go to Files").click();
        w.harness.run_steps(2);
        assert!(w.link.sent().starts_with(&[Action::UiFirstRun(None)]));
        assert_eq!(*w.page.borrow(), Page::Files);

        let mut w = testing::scenario(Scenario::FirstRun3, Page::FirstRun);
        assert!(w.harness.query_by_label("Skip").is_none(), "Done ends it");
        assert!(
            w.harness.query_by_label("Go to Files").is_none(),
            "step 1 only"
        );
        w.harness.get_by_label("Back").click();
        w.harness.run_steps(2);
        w.harness.get_by_label("Done").click();
        w.harness.run_steps(2);
        let sent: Vec<Action> = w
            .link
            .sent()
            .into_iter()
            .filter(|a| *a != Action::Refresh)
            .collect();
        assert_eq!(sent[0], Action::UiFirstRun(Some(2)));
        assert!(sent.contains(&Action::UiFirstRun(None)));
        assert_eq!(*w.page.borrow(), Page::Live);
    }

    #[test]
    fn step_one_picks_the_microphone() {
        let mut w = testing::scenario(Scenario::FirstRun1, Page::FirstRun);
        w.harness.get_by_label("RODE NT-USB").click();
        w.harness.run_steps(2);
        let rode = state(Scenario::FirstRun1)
            .mic
            .devices
            .iter()
            .find(|d| d.description == "RODE NT-USB")
            .unwrap()
            .name
            .clone();
        assert_eq!(w.link.sent(), vec![Action::SelectMic(Some(rode))]);
        // old PipeWire: no level, and says why
        let w = testing::scenario(Scenario::FirstRunOldPipewire, Page::FirstRun);
        assert!(w
            .harness
            .query_by_label("The level shows on newer PipeWire versions. HushMic works either way.")
            .is_some());
    }

    #[test]
    fn step_two_plays_the_last_ten_seconds() {
        crate::i18n::pin_english();
        let mut w = testing::window(
            state(Scenario::FirstRun2),
            Page::FirstRun,
            egui::vec2(960.0, 640.0),
        );
        w.harness.run_steps(2);
        let play = "Play the last 10 seconds";
        assert!(
            w.harness.get_by_label(play).accesskit_node().is_disabled(),
            "nothing to play yet"
        );
        // the take fills (2 s of the demo clip)
        w.harness.run_steps(180);
        assert!(!w.harness.get_by_label(play).accesskit_node().is_disabled());
        w.harness.get_by_label(play).click();
        w.harness.run_steps(3);
        assert!(w.harness.query_by_label(play).is_none());
        w.harness.get_by_label("Stop").click();
        w.harness.run_steps(3);
        assert!(w.harness.query_by_label(play).is_some(), "stopped");
        // it plays the 10 seconds once, with no loop
        w.harness.get_by_label(play).click();
        w.harness.run_steps(3);
        assert!(w.harness.query_by_label(play).is_none());
        // 11 s at the harness's 250 ms frames
        w.harness.run_steps(44);
        assert!(w.harness.query_by_label(play).is_some(), "played once");
        // outside filtering there is no button: step 2 offers the control
        // that changes the state
        let mut s = state(Scenario::FirstRun2);
        s.mode = Mode::Off;
        let w = testing::window(s, Page::FirstRun, egui::vec2(960.0, 640.0));
        assert!(w.harness.query_by_label(play).is_none());
    }

    #[test]
    fn a_step_two_scene_shows_play_ready() {
        // the screenshots open on step 2's end state: the take is there
        crate::i18n::pin_english();
        for size in [egui::vec2(960.0, 640.0), egui::vec2(720.0, 520.0)] {
            let mut w = testing::with_setup(
                crate::window::Link::recording(state(Scenario::FirstRun2)),
                Page::FirstRun,
                size,
                |p| p.prefill(180),
            );
            w.harness.run_steps(2);
            let play = w.harness.get_by_label("Play the last 10 seconds");
            assert!(!play.accesskit_node().is_disabled(), "{size:?}");
        }
    }

    /// Step 2 shows Live's picture, the two lanes of what the backend
    /// hears, and lets go of it with the step.
    #[test]
    fn step_two_holds_lives_picture_and_lets_go_of_it() {
        crate::i18n::pin_english();
        let ctx = egui::Context::default();
        let mut pages = crate::pages::Pages::new(&ctx, crate::pages::Feed::Demo);
        pages.no_launch();
        pages.prefill(180);
        let link = crate::window::Link::recording(state(Scenario::FirstRun2));
        let frame = |pages: &mut crate::pages::Pages, mut page: Page, t: f64| {
            let input = egui::RawInput {
                time: Some(t),
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960.0, 640.0),
                )),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| pages.show(ctx, &link, &mut page));
        };
        assert!(!pages.first_run.has_picture());
        frame(&mut pages, Page::FirstRun, 1.0);
        assert!(pages.first_run.has_picture());
        frame(&mut pages, Page::Settings, 1.1);
        assert!(!pages.first_run.has_picture());
        assert!(pages.first_run.check.is_none(), "the microphone is let go");
    }

    #[test]
    fn step_two_never_forces_the_state() {
        crate::i18n::pin_english();
        let mut s = state(Scenario::FirstRun2);
        s.mode = Mode::Bypass;
        let mut w = testing::window(s, Page::FirstRun, egui::vec2(960.0, 640.0));
        w.harness.run_steps(10);
        // nothing was sent by itself
        assert!(!w
            .link
            .sent()
            .iter()
            .any(|a| matches!(a, Action::SetMode(_))));
        w.harness.get_by_label("Noise suppression").click();
        w.harness.run_steps(2);
        assert!(w.link.sent().contains(&Action::SetMode(Mode::Suppress)));

        let mut s = state(Scenario::FirstRun2);
        s.mode = Mode::Mute;
        let back = s.unmute_to;
        let mut w = testing::window(s, Page::FirstRun, egui::vec2(960.0, 640.0));
        w.harness.get_by_label("Unmute").click();
        w.harness.run_steps(2);
        assert!(w.link.sent().contains(&Action::SetMode(back)));
    }

    #[test]
    fn step_two_tells_screen_readers_the_mic_its_picture_names() {
        let w = testing::scenario(Scenario::FirstRun2, Page::FirstRun);
        let name = tr!("fr-hear-pic");
        let pic = testing::by_role(&w.harness, &name, testing::Role::Image);
        let mic = super::super::live::picture_mic(&state(Scenario::FirstRun2));
        assert_eq!(
            pic.accesskit_node().description().as_deref(),
            Some(tr!("live-pic-mic", mic = mic).as_str())
        );
    }

    #[test]
    fn the_arrows_choose_a_microphone_once_they_rest() {
        let st = state(Scenario::FirstRun1);
        let present: Vec<String> = st
            .mic
            .devices
            .iter()
            .filter(|d| d.present)
            .map(|d| d.name.clone())
            .collect();
        assert!(st.mic.selected.is_none() && present.len() >= 3);
        let mut w = testing::at_60hz(st, Page::FirstRun, egui::vec2(960.0, 900.0));
        w.harness.get_by_label("System default").focus();
        w.harness.run_steps(2);
        // three quick Downs: the highlight runs ahead, nothing is sent yet
        for _ in 0..3 {
            w.harness.key_press(egui::Key::ArrowDown);
            w.harness.run_steps(2);
        }
        assert!(w.link.sent().is_empty(), "{:?}", w.link.sent());
        // once they rest (0.4 s): one change, to the third microphone
        w.harness.run_steps(40);
        assert_eq!(
            w.link.sent(),
            vec![Action::SelectMic(Some(present[2].clone()))]
        );
    }

    #[test]
    fn the_keyboard_follows_step_two_from_unmute_to_continue() {
        let mut s = state(Scenario::FirstRun2);
        s.mode = Mode::Mute;
        s.unmute_to = Mode::Bypass;
        let mut w = testing::mock_window(s, Page::FirstRun, egui::vec2(960.0, 900.0));
        w.harness.get_by_label("Unmute").focus();
        w.harness.run_steps(2);
        // Unmute returns to bypass: the switch replaces it and takes the keyboard
        w.harness.key_press(egui::Key::Enter);
        w.harness.run_steps(3);
        assert_eq!(w.link.state().unwrap().mode, Mode::Bypass);
        let switch = testing::by_role(&w.harness, "Noise suppression", testing::Role::CheckBox);
        assert!(switch.is_focused());
        // the switch turns filtering on and goes: Continue is next
        w.harness.key_press(egui::Key::Space);
        w.harness.run_steps(3);
        assert_eq!(w.link.state().unwrap().mode, Mode::Suppress);
        assert!(w.harness.get_by_label("Continue").is_focused());
    }

    #[test]
    fn the_highlight_stays_on_its_microphone_when_one_above_it_goes() {
        let st = state(Scenario::FirstRun1);
        let present: Vec<String> = st
            .mic
            .devices
            .iter()
            .filter(|d| d.present)
            .map(|d| d.name.clone())
            .collect();
        assert!(st.mic.selected.is_none() && present.len() >= 3);
        // the first microphone leaves: every one below it moves up a place
        let mut gone = st.clone();
        gone.mic.devices.retain(|d| d.name != present[0]);
        let mut w = testing::switched(vec![st, gone], Page::FirstRun, egui::vec2(960.0, 900.0));
        w.harness.get_by_label("System default").focus();
        w.harness.run_steps(2);
        for _ in 0..2 {
            w.harness.key_press(egui::Key::ArrowDown);
            w.harness.run_steps(2);
        }
        w.at.set(1);
        w.harness.run_steps(2);
        // Space before the arrows rest: the highlighted pick is still the
        // second microphone, not the one now in its place
        w.harness.key_press(egui::Key::Space);
        w.harness.run_steps(2);
        assert!(w.links[0].sent().is_empty(), "{:?}", w.links[0].sent());
        assert_eq!(
            w.links[1].sent(),
            vec![Action::SelectMic(Some(present[1].clone()))]
        );
    }

    #[test]
    fn an_arrowed_microphone_unplugged_before_it_settles_is_not_chosen() {
        let st = state(Scenario::FirstRun1);
        let present = st
            .mic
            .devices
            .iter()
            .find(|d| d.present)
            .unwrap()
            .name
            .clone();
        for (name, sent) in [
            ("alsa_input.unplugged".to_string(), false),
            (present.clone(), true),
        ] {
            let n = name.clone();
            let mut w = testing::with_setup(
                crate::window::Link::recording(st.clone()),
                Page::FirstRun,
                egui::vec2(960.0, 900.0),
                move |ps| ps.first_run.arrowed = Some((Some(n.clone()), 0.0)),
            );
            w.harness.run_steps(6);
            let want = if sent {
                vec![Action::SelectMic(Some(name))]
            } else {
                vec![]
            };
            assert_eq!(w.link.sent(), want);
        }
    }

    #[test]
    fn a_click_chooses_a_microphone_at_once() {
        let st = state(Scenario::FirstRun1);
        let first = st.mic.devices.iter().find(|d| d.present).unwrap().clone();
        let mut w = testing::window(st, Page::FirstRun, egui::vec2(960.0, 900.0));
        w.harness.get_by_label(&first.description).click();
        w.harness.run_steps(1);
        assert_eq!(w.link.sent(), vec![Action::SelectMic(Some(first.name))]);
    }

    #[test]
    fn the_microphone_picks_are_one_radio_group() {
        use egui_kittest::kittest::NodeT;
        let w = testing::scenario(Scenario::FirstRun1, Page::FirstRun);
        let group = testing::by_role(&w.harness, "Microphone", testing::Role::RadioGroup);
        let radios = group
            .accesskit_node()
            .children()
            .flat_map(|c| std::iter::once(c).chain(c.children()))
            .filter(|c| c.role() == testing::Role::RadioButton)
            .count();
        let present = state(Scenario::FirstRun1)
            .mic
            .devices
            .iter()
            .filter(|d| d.present)
            .count();
        assert_eq!(radios, present + 1, "System default and each microphone");
        // each card's second line is its description
        let default = testing::by_role(&w.harness, "System default", testing::Role::RadioButton);
        assert!(
            default
                .accesskit_node()
                .description()
                .is_some_and(|d| d.contains("Now: ")),
            "{:?}",
            default.accesskit_node().description()
        );
    }

    #[test]
    fn the_focused_footer_button_carries_the_step() {
        // Continue becomes Done in the same frame, and the screen
        // reader's word on the focus cut the step's announcement off; the
        // button that keeps the focus says the step
        let mut w = testing::mock_window(
            state(Scenario::FirstRun2),
            Page::FirstRun,
            egui::vec2(960.0, 900.0),
        );
        w.harness.run_steps(4);
        let described = |w: &testing::Window, label: &str| {
            w.harness.get_by_label(label).accesskit_node().description()
        };
        assert_eq!(
            described(&w, "Continue").as_deref(),
            Some("Step 2 of 3: Hear it work")
        );
        assert_eq!(
            described(&w, "Back").as_deref(),
            Some("Step 2 of 3: Hear it work")
        );
        w.harness.get_by_label("Continue").focus();
        w.harness.run_steps(1);
        w.harness.key_press(egui::Key::Enter);
        w.harness.run_steps(2);
        assert_eq!(w.link.state().unwrap().ui.first_run_step, Some(3));
        assert!(w.harness.get_by_label("Done").is_focused());
        assert_eq!(
            described(&w, "Done").as_deref(),
            Some("Step 3 of 3: Use it in your apps")
        );
    }

    #[test]
    fn step_two_over_a_passthrough_engine_says_unfiltered() {
        let mut s = state(Scenario::FirstRun2);
        s.engine.tier = Some(EngineTier::Passthrough);
        assert_eq!(hear_state(&s), LiveState::Unfiltered);
        let mut w = testing::window(s.clone(), Page::FirstRun, egui::vec2(960.0, 900.0));
        for _ in 0..10 {
            w.harness.run_steps(1);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(w
            .harness
            .query_by_label("Noise suppression paused for now.")
            .is_some());
        assert!(w
            .harness
            .query_by_label("Talk, then type or tap the desk.")
            .is_none());
        let name = super::super::live::state_name(&s);
        testing::by_role(&w.harness, &name, testing::Role::Image);
        // Light for now still filters
        s.engine.tier = Some(EngineTier::Light);
        assert_eq!(hear_state(&s), LiveState::On);
    }

    #[test]
    fn stopped_says_what_is_wrong_in_the_steps() {
        for sc in [Scenario::NeedsAttention, Scenario::PipewireUnreachable] {
            for step in [1, 2] {
                let mut s = state(sc);
                s.ui.first_run_step = Some(step);
                let mut w = testing::window(s, Page::FirstRun, egui::vec2(960.0, 900.0));
                assert!(
                    w.harness.query_by_label("Try again").is_some(),
                    "{sc:?} step {step}"
                );
                w.harness.get_by_label("Try again").click();
                w.harness.run_steps(2);
                assert!(w.link.sent().contains(&Action::Retry), "{sc:?} step {step}");
            }
        }
    }

    #[test]
    fn picking_a_microphone_never_moves_step_one() {
        crate::i18n::pin_english();
        let rect_of = |w: &testing::Window, label: &str| w.harness.get_by_label(label).rect();
        let mut w = testing::scenario(Scenario::FirstRun1, Page::FirstRun);
        w.harness.run_steps(2);
        let level = rect_of(&w, "Level");
        let picks: Vec<String> =
            testing::by_role(&w.harness, "Microphone", testing::Role::RadioGroup)
                .accesskit_node()
                .children()
                .flat_map(|c| std::iter::once(c).chain(c.children()))
                .filter(|c| c.role() == testing::Role::RadioButton)
                .filter_map(|c| c.label())
                .collect();
        assert!(picks.len() >= 2, "{picks:?}");
        let last = picks.last().unwrap().clone();
        let at = rect_of(&w, &last);
        w.harness.get_by_label(&last).click();
        w.harness.run_steps(3);
        assert_eq!(rect_of(&w, "Level"), level, "the level stays in its slot");
        assert_eq!(rect_of(&w, &last), at, "the list stays put");
    }

    #[test]
    fn step_three_shows_zoom_as_a_picture_and_names_the_call_apps() {
        crate::i18n::pin_english();
        let w = testing::scenario(Scenario::FirstRun3, Page::FirstRun);
        let pic = w
            .harness
            .get_by_label("In Zoom it looks like this: Microphone, HushMic.");
        assert_eq!(pic.accesskit_node().role(), egui::accesskit::Role::Image);
        assert!(w
            .harness
            .query_by_label_contains("Zoom, Google Meet, Teams")
            .is_some());
        assert!(w
            .harness
            .query_by_label_contains("Turn this on if you’re not sure. Zoom, Meet and Teams")
            .is_some());
        // nothing in the picture is a control
        assert!(w.harness.query_by_label("HushMic").is_none());
    }

    #[test]
    fn step_three_switches_and_waits_for_an_app() {
        let mut w = testing::scenario(Scenario::FirstRun3, Page::FirstRun);
        // read out when it changes, the step's title too
        let waiting = w.harness.get_by_label("Waiting for an app to use HushMic…");
        assert_eq!(
            waiting.accesskit_node().live(),
            egui::accesskit::Live::Polite
        );
        assert_eq!(
            w.harness
                .get_by_role(egui::accesskit::Role::Heading)
                .accesskit_node()
                .live(),
            egui::accesskit::Live::Polite
        );
        assert!(w.link.sent().contains(&Action::Refresh));
        w.harness
            .get_by_label("Use HushMic as the default microphone")
            .click();
        w.harness.run_steps(2);
        w.harness
            .get_by_label("Start HushMic when you log in")
            .click();
        w.harness.run_steps(2);
        let sent = w.link.sent();
        assert!(sent.contains(&Action::SetDefaultMic(true)));
        assert!(sent.contains(&Action::SetAutostart(true)));
        let w = testing::scenario(Scenario::FirstRun3Connected, Page::FirstRun);
        assert!(w
            .harness
            .query_by_label("Firefox is using HushMic.")
            .is_some());
    }

    /// Windows: choosing the microphone and hearing the difference work
    /// before there is a way to the apps.
    #[test]
    fn the_first_two_steps_need_no_way_out() {
        let at = |s| testing::window(s, Page::FirstRun, egui::vec2(960.0, 640.0));
        for way in [Output::UsbMic, Output::VbCable] {
            for (s, ready) in [(fresh(1, way), false), (ready(1, way), true)] {
                let w = at(s);
                assert!(w.harness.query_by_label("Level").is_some());
                let line = "HushMic is ready in the background.";
                let said = w.harness.query_by_label(line).is_some();
                assert_eq!(said, ready, "{way:?}");
            }
            let mut w = at(fresh(2, way));
            w.harness.run_steps(4);
            for wrong in ["Try again", "Install", "Get VB-CABLE"] {
                assert!(
                    w.harness.query_by_label_contains(wrong).is_none(),
                    "{way:?}: {wrong}"
                );
            }
            assert_eq!(hear_state(&fresh(2, way)), LiveState::On);
            assert!(w.light().static_edge, "the picture is a cleaned one");
            // the sound process has only just begun: no meter yet, and
            // nothing is wrong with it
            let mut s = fresh(2, way);
            s.engine.meter = None;
            let w = at(s);
            assert!(w.harness.query_by_label("Try again").is_none());
            testing::by_role(&w.harness, "Starting.", testing::Role::Heading);
        }
    }

    /// Neither a microphone nor a way out helps an engine that can't run:
    /// each step says that, nobody waits for anything, and no step sends the
    /// user for a driver.
    #[test]
    fn no_step_sends_for_a_driver_the_engine_has_no_use_for() {
        let processor = "HushMic can’t run on this processor.";
        let engine = "The HushMic engine isn’t running.";
        let steps = [
            (Windows::FirstRunProcessor1, 1),
            (Windows::FirstRunProcessor2, 2),
            (Windows::FirstRunProcessor3, 3),
        ];
        for ((at, step), way) in steps
            .into_iter()
            .flat_map(|s| [Output::UsbMic, Output::VbCable].map(|way| (s, way)))
        {
            let at = through(state(Scenario::Windows(at)), way);
            // a start that failed, without a fault of its own
            let mut failed = fresh(step, way);
            failed.engine.error = Some("no model file".into());
            for (s, says) in [(at, processor), (failed, engine)] {
                for size in [egui::vec2(960.0, 640.0), egui::vec2(720.0, 520.0)] {
                    let w = testing::window(s.clone(), Page::FirstRun, size);
                    let shown = |words| w.harness.query_by_label_contains(words).is_some();
                    assert!(shown(says), "step {step}");
                    for no in [
                        "HushMic microphone",
                        "VB-CABLE",
                        "starting",
                        "Waiting",
                        "Level",
                        "pick",
                        "Talk",
                    ] {
                        assert!(!shown(no), "step {step}: {no}");
                    }
                }
                assert!(!mends_first(&s, step, ProbeState::Starting));
            }
        }
    }

    /// Step 2 has nothing to hear while the microphone is kept from HushMic.
    /// The way to the apps, which is missing too, is still step 3's to say.
    #[test]
    fn step_two_says_what_keeps_the_microphone() {
        let shows = |s, heard| {
            let size = egui::vec2(960.0, 640.0);
            let pose = move |p: &mut crate::pages::Pages| p.first_run.pose_heard(heard);
            let link = crate::window::Link::recording(s);
            let w = testing::with_setup(link, Page::FirstRun, size, pose);
            let shown = [
                "Open privacy settings",
                "Another app has taken",
                "Talk",
                "installed",
            ]
            .map(|words| w.harness.query_by_label_contains(words).is_some());
            (shown, w.light().static_edge)
        };
        for way in [Output::UsbMic, Output::VbCable] {
            let missing = || fresh(2, way);
            let fine = ProbeState::Live(0.4);
            assert_eq!(
                shows(missing(), fine),
                ([false, false, true, false], true),
                "{way:?}"
            );
            // the daemon knows it
            let denied = through(state(Scenario::Windows(Windows::FirstRunDenied2)), way);
            assert_eq!(
                shows(denied.clone(), ProbeState::Starting),
                ([true, false, false, false], false),
                "{way:?}"
            );
            assert!(mends_first(&denied, 2, ProbeState::Starting));
            // or the page's own listening
            assert_eq!(
                shows(missing(), ProbeState::Denied),
                ([true, false, false, false], false),
                "{way:?}"
            );
            assert_eq!(
                shows(missing(), ProbeState::Busy),
                ([false, true, false, false], false),
                "{way:?}"
            );
        }
    }

    /// The page opens the microphone where it shows the level or can't ask
    /// the daemon, and says in step 2 at once what it found out in step 1.
    #[test]
    fn listening_goes_on_from_step_one_to_step_two() {
        let listens = |s: &AppState| [1, 2, 3].map(|step| probes(s, step));
        assert_eq!(
            listens(&state(Scenario::FirstRun2)),
            [true, false, false],
            "Linux"
        );
        for way in [Output::UsbMic, Output::VbCable] {
            let (missing, there) = (fresh(2, way), ready(2, way));
            assert_eq!(listens(&missing), [true, true, false], "{way:?}");
            assert_eq!(listens(&there), [true, false, false], "{way:?}");
            let mut off = missing.clone();
            off.mode = Mode::Off;
            assert_eq!(listens(&off), [true, false, false], "{way:?}");

            let ctx = egui::Context::default();
            let mut page = FirstRunPage::new(Feed::Demo);
            page.pose_heard(ProbeState::Denied);
            page.tick_level(&ctx, &missing, 1);
            page.pose_heard(ProbeState::Starting);
            page.tick_level(&ctx, &missing, 2);
            assert_eq!(page.heard, ProbeState::Denied);
            page.tick_level(&ctx, &there, 2);
            assert_eq!(page.heard, ProbeState::Starting, "the daemon knows");
        }
    }

    /// Step 1 says when Windows keeps the microphone, above the list, with
    /// the way to its settings; there is no level to show then.
    #[test]
    fn step_one_says_that_windows_keeps_the_microphone() {
        for size in [egui::vec2(960.0, 640.0), egui::vec2(720.0, 520.0)] {
            let s = state(Scenario::Windows(Windows::FirstRunDenied1));
            let w = testing::window(s, Page::FirstRun, size);
            let button = w.harness.get_by_label("Open privacy settings").rect();
            let first = testing::by_role(&w.harness, "System default", testing::Role::RadioButton);
            assert!(button.bottom() < first.rect().top(), "{size:?}");
            assert!(w.harness.query_by_label("Level").is_none(), "{size:?}");
        }
        // that button leads, not the footer's
        let at = |w| state(Scenario::Windows(w));
        let mends = |s: &AppState, step| mends_first(s, step, ProbeState::Starting);
        assert!(mends(&at(Windows::FirstRunDenied1), 1));
        for way in [Output::UsbMic, Output::VbCable] {
            assert!(!mends(&fresh(1, way), 1), "{way:?}");
            assert!(mends(&fresh(3, way), 3), "{way:?}");
        }
        assert!(!mends(&at(Windows::FirstRunSetup), 3));
        assert!(!mends(&state(Scenario::PipewireUnreachable), 2));
    }

    /// While the way to the apps is missing, the daemon talks about nothing
    /// else. What keeps the microphone shut then is found out by step 1
    /// itself.
    #[test]
    fn step_one_hears_for_itself_that_a_microphone_is_kept() {
        let s = || fresh(1, Output::UsbMic);
        let shows = |heard| {
            let size = egui::vec2(720.0, 520.0);
            let pose = move |p: &mut crate::pages::Pages| p.first_run.pose_heard(heard);
            let link = crate::window::Link::recording(s());
            let w = testing::with_setup(link, Page::FirstRun, size, pose);
            ["Open privacy settings", "Another app has taken", "Level"]
                .map(|words| w.harness.query_by_label_contains(words).is_some())
        };
        assert_eq!(shows(ProbeState::Denied), [true, false, false]);
        assert_eq!(shows(ProbeState::Busy), [false, true, false]);
        for fine in [
            ProbeState::Starting,
            ProbeState::Live(0.4),
            ProbeState::Unavailable,
        ] {
            assert_eq!(shows(fine), [false, false, true], "{fine:?}");
        }
        assert!(mends_first(&s(), 1, ProbeState::Denied));
        assert!(!mends_first(&s(), 1, ProbeState::Busy));
        // the daemon knows more about it: who has it
        let taken = state(Scenario::Windows(Windows::MicTaken));
        let words = crate::pages::live::deaf(&taken, ProbeState::Busy).unwrap();
        assert!(words.lead.starts_with("Audacity has taken"), "{words:?}");
        // on Linux nobody keeps a microphone from it
        let linux = state(Scenario::FirstRun1);
        assert_eq!(
            crate::pages::live::deaf(&linux, ProbeState::Live(0.4)),
            None
        );
    }

    /// Another microphone picked is another try, and Windows says no to that
    /// one too: the note doesn't go away and come back.
    #[test]
    fn a_refusal_stands_until_a_microphone_is_heard() {
        use ProbeState::*;
        assert_eq!(heard(Denied, Starting), Denied);
        assert_eq!(heard(Denied, Live(0.0)), Live(0.0));
        assert_eq!(heard(Denied, Unavailable), Unavailable);
        assert_eq!(heard(Busy, Starting), Starting, "that was the other one");
    }

    /// Step 3 names the microphone as other programs list it, and draws it
    /// like that.
    #[test]
    fn step_three_names_the_microphone_to_pick_on_windows() {
        for (way, mic) in [
            (Output::UsbMic, "Microphone (HushMic)"),
            (Output::VbCable, "CABLE Output (VB-Audio Virtual Cable)"),
        ] {
            let w = testing::window(ready(3, way), Page::FirstRun, egui::vec2(960.0, 640.0));
            let pick = format!("pick {mic} as the microphone.");
            assert!(w.harness.query_by_label_contains(&pick).is_some(), "{mic}");
            let picture = format!("In Zoom it looks like this: Microphone, {mic}.");
            let picture = testing::by_role(&w.harness, &picture, testing::Role::Image).rect();
            // whole: the field is as long as the name
            let name = text::width(&w.harness.ctx, mic, Type::CAP.medium());
            assert!(picture.width() >= name + 38.0 + 28.0, "{picture:?}");
            // the default microphone stays the user's own
            let default = "Use HushMic as the default microphone";
            assert!(w.harness.query_by_label(default).is_none());
            assert!(w
                .harness
                .query_by_label("Start HushMic when you sign in")
                .is_some());
        }
        let mut s = ready(3, Output::UsbMic);
        s.outputs.microphone = Some("Mikrofon (HushMic)".into());
        let w = testing::window(s, Page::FirstRun, egui::vec2(960.0, 640.0));
        let pick = "pick Mikrofon (HushMic) as the microphone.";
        assert!(w.harness.query_by_label_contains(pick).is_some());
    }

    const USB: &str = "HushMic microphone (recommended)";
    const CABLE: &str = "VB-CABLE";

    /// Step 3's card of the way out `name`.
    fn way<'a>(h: &'a egui_kittest::Harness<'static>, name: &'a str) -> egui_kittest::Node<'a> {
        testing::by_role(h, "Microphone for your apps", testing::Role::RadioGroup)
            .get_by_label(name)
    }

    /// Without a way to the apps step 3 sets it up first, with the step's
    /// one white button, and goes on by itself when it is there.
    #[test]
    fn step_three_sets_up_the_way_out_and_goes_on_by_itself() {
        for (way, name, waits, button, mic) in [
            (
                Output::UsbMic,
                "the HushMic microphone",
                None,
                "Install microphone",
                "Microphone (HushMic)",
            ),
            (
                Output::VbCable,
                "VB-CABLE",
                Some("Waiting for VB-CABLE…"),
                "Install VB-CABLE",
                "CABLE Output (VB-Audio Virtual Cable)",
            ),
        ] {
            let mut missing = fresh(3, way);
            missing.outputs.cable_bundled = true;
            let mut runs = missing.clone();
            apply(&mut runs, &Action::SetupOutput(way));
            let mut declined = missing.clone();
            declined.outputs.setup = Setup::Failed {
                job: Job::Install,
                output: way,
                why: SetupFault::Declined,
            };
            let mut w = testing::switched(
                vec![missing, runs, declined, ready(3, way)],
                Page::FirstRun,
                egui::vec2(720.0, 520.0),
            );
            w.harness.run_steps(4);
            let shows = |w: &testing::Switched, words: &str| {
                w.harness.query_by_label_contains(words).is_some()
            };
            let choice = |w: &testing::Switched| {
                let role = testing::Role::RadioGroup;
                let name = "Microphone for your apps";
                w.harness.query_by_role_and_label(role, name).is_some()
            };
            assert!(choice(&w) && shows(&w, "isn’t installed"), "{way:?}");
            let waiting = waits.unwrap_or("Waiting");
            assert_eq!(shows(&w, waiting), waits.is_some(), "{way:?}");
            assert!(!shows(&w, "as the microphone."), "{way:?}");
            w.harness.get_by_label(button).click();
            w.harness.run_steps(2);
            assert!(w.links[0].sent().contains(&Action::SetupOutput(way)));
            // while it runs there is nothing to press, and one line says so
            w.at.set(1);
            w.harness.run_steps(2);
            assert!(choice(&w) && shows(&w, &format!("Installing {name}…")));
            assert!(!shows(&w, button) && !shows(&w, "Waiting for"));
            // declined: once more
            w.at.set(2);
            w.harness.run_steps(2);
            assert!(shows(&w, "got a No") && shows(&w, button), "{way:?}");
            // there: how the apps use it, and nobody is asked
            w.at.set(3);
            w.harness.run_steps(2);
            assert!(!choice(&w) && !shows(&w, "isn’t installed"), "{way:?}");
            assert!(shows(&w, &format!("pick {mic}")), "{way:?}");
            assert!(shows(&w, "Waiting for an app to use HushMic…"));
        }
    }

    /// Which way to the apps is asked where it is set up. The HushMic
    /// microphone stands first and is chosen; what the chosen one needs is
    /// under the two.
    #[test]
    fn step_three_offers_both_ways_out() {
        let size = egui::vec2(720.0, 520.0);
        let mut w = testing::mock_window(fresh(3, Output::default()), Page::FirstRun, size);
        let on = |w: &testing::Window, name: &str| {
            let toggled = way(&w.harness, name).accesskit_node().toggled();
            toggled == Some(egui::accesskit::Toggled::True)
        };
        let has = |w: &testing::Window, words: &str| w.harness.query_by_label(words).is_some();
        let (usb, cable) = (way(&w.harness, USB).rect(), way(&w.harness, CABLE).rect());
        let install = w.harness.get_by_label("Install microphone").rect();
        assert!(usb.bottom() < cable.top() && cable.bottom() < install.top());
        assert!(on(&w, USB) && !on(&w, CABLE) && !has(&w, "Get VB-CABLE"));

        way(&w.harness, CABLE).click();
        w.harness.run_steps(4);
        assert_eq!(w.link.state().unwrap().outputs.chosen, Output::VbCable);
        assert!(on(&w, CABLE) && has(&w, "Get VB-CABLE") && has(&w, "Waiting for VB-CABLE…"));
        assert!(!on(&w, USB) && !has(&w, "Install microphone"));

        way(&w.harness, USB).click();
        w.harness.run_steps(4);
        w.harness.get_by_label("Install microphone").click();
        w.harness.run_steps(2);
        let now = w.link.state().unwrap();
        let (job, output) = (Job::Install, Output::UsbMic);
        assert_eq!(now.outputs.setup, Setup::Running { job, output });
    }

    /// There is a choice until the chosen way is installed as it should be,
    /// and when it doesn't start. What else it needs is told without one.
    #[test]
    fn step_three_asks_as_long_as_the_other_way_out_helps() {
        for (at, asks) in [
            (Windows::UsbMissing, true),
            (Windows::UsbOld, true),
            (Windows::UsbNew, true),
            (Windows::UsbSwitchedOff, true),
            (Windows::UsbStuck, true),
            (Windows::UsbRemoval, false),
            (Windows::UsbRestart, false),
            (Windows::UsbMicOff, false),
            (Windows::UsbOutputFailed, true),
            (Windows::InCall, false),
            (Windows::CableMissing, true),
            (Windows::CableOld, true),
            (Windows::CableSwitchedOff, true),
            (Windows::CableStuck, true),
            (Windows::CableRestart, false),
            (Windows::CableTaken, false),
            (Windows::CableOutputFailed, true),
            (Windows::CableInCall, false),
            // the engine first: it is no use yet to choose
            (Windows::ProcessorNoUsb, false),
        ] {
            let mut s = state(Scenario::Windows(at));
            s.ui.first_run_step = Some(3);
            let w = testing::window(s, Page::FirstRun, egui::vec2(960.0, 640.0));
            let role = testing::Role::RadioGroup;
            let name = "Microphone for your apps";
            let asked = w.harness.query_by_role_and_label(role, name).is_some();
            assert_eq!(asked, asks, "{at:?}");
        }
    }

    /// One click on the button is all most people need here: it is in view
    /// in every window, whatever the choice, and after a No to Windows. In
    /// a window of the usual sizes the step stands still.
    #[test]
    fn step_three_shows_the_button_in_every_window() {
        for (width, height, whole) in [
            (960.0, 640.0, true),
            (720.0, 520.0, true),
            // small screens and large text
            (821.0, 421.0, false),
            (608.0, 440.0, false),
            (696.0, 298.0, false),
            (320.0, 520.0, false),
        ] {
            let size = egui::vec2(width, height);
            let mut w = testing::mock_window(fresh(3, Output::UsbMic), Page::FirstRun, size);
            let shown = |w: &testing::Window, button: &str| {
                let r = w.harness.get_by_label(button).rect();
                let title = w.harness.get_by_label("Use HushMic in your apps.").rect();
                // between the steps above and the buttons below
                assert!(r.top() >= 64.0 && r.bottom() <= height - 73.0, "{r} {size}");
                assert!(!whole || title.top() >= 64.0, "{title} {size}");
            };
            w.harness.run_steps(6);
            shown(&w, "Install microphone");
            way(&w.harness, CABLE).click_accesskit();
            w.harness.run_steps(6);
            shown(&w, "Get VB-CABLE");
            way(&w.harness, USB).click_accesskit();
            w.harness.run_steps(6);
            shown(&w, "Install microphone");
            // the arrows too, though the card has the keyboard
            way(&w.harness, USB).focus();
            w.harness.run_steps(6);
            w.harness.key_press(egui::Key::ArrowDown);
            w.harness.run_steps(6);
            assert!(way(&w.harness, CABLE).is_focused());
            shown(&w, "Get VB-CABLE");

            // looking at the switch below, then Windows gets a No
            let mut runs = fresh(3, Output::UsbMic);
            apply(&mut runs, &Action::SetupOutput(Output::UsbMic));
            let mut declined = runs.clone();
            declined.outputs.setup = Setup::Failed {
                job: Job::Install,
                output: Output::UsbMic,
                why: SetupFault::Declined,
            };
            let mut w = testing::switched(vec![runs, declined], Page::FirstRun, size);
            w.harness.run_steps(40);
            w.at.set(1);
            w.harness.run_steps(40);
            let r = w.harness.get_by_label("Install microphone").rect();
            assert!(r.top() >= 64.0 && r.bottom() <= height - 73.0, "{r} {size}");
        }
    }

    /// The two are one Tab stop, then come the button, the switch and the
    /// footer. The arrows choose once they rest, for each change opens
    /// another device.
    #[test]
    fn step_three_works_from_the_keyboard() {
        let at_3 = || fresh(3, Output::UsbMic);
        let size = egui::vec2(960.0, 640.0);
        let mut w = testing::at_60hz(at_3(), Page::FirstRun, size);
        way(&w.harness, USB).focus();
        w.harness.run_steps(2);
        for next in [
            "Install microphone",
            "Start HushMic when you sign in",
            "Back",
            "Done",
        ] {
            w.harness.key_press(egui::Key::Tab);
            w.harness.run_steps(2);
            assert!(w.harness.get_by_label(next).is_focused(), "{next}");
        }

        let sent = |w: &testing::Window| {
            let mut sent = w.link.sent();
            sent.retain(|a| *a != Action::Refresh);
            sent
        };
        let down = |w: &mut testing::Window| {
            way(&w.harness, USB).focus();
            w.harness.run_steps(2);
            w.harness.key_press(egui::Key::ArrowDown);
            w.harness.run_steps(2);
            assert!(way(&w.harness, CABLE).is_focused());
            assert_eq!(sent(w), vec![], "not on every key");
        };
        let chosen = Action::SetOutput(Output::VbCable);
        let mut w = testing::at_60hz(at_3(), Page::FirstRun, size);
        down(&mut w);
        w.harness.run_steps(40);
        assert_eq!(sent(&w), vec![chosen.clone()]);

        // who leaves before that has chosen all the same
        for (button, goes) in [("Back", Some(2)), ("Done", None)] {
            let mut w = testing::at_60hz(at_3(), Page::FirstRun, size);
            down(&mut w);
            w.harness.get_by_label(button).click();
            w.harness.run_steps(2);
            let want = [chosen.clone(), Action::UiFirstRun(goes)];
            assert_eq!(sent(&w)[..2], want, "{button}");
        }
        let mut w = testing::at_60hz(at_3(), Page::FirstRun, size);
        down(&mut w);
        testing::minimise(&mut w.harness, true);
        assert_eq!(sent(&w), vec![chosen.clone()]);
        let mut w = testing::at_60hz(at_3(), Page::FirstRun, size);
        down(&mut w);
        let input = w.harness.input_mut();
        let root = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        root.events.push(egui::ViewportEvent::Close);
        w.harness.run_steps(2);
        assert_eq!(sent(&w), vec![chosen]);
    }

    /// While a setup runs, the way out it is for stays: the cards take no
    /// click and no key, and what the arrows reached just before is dropped.
    #[test]
    fn step_three_keeps_the_way_out_while_a_setup_runs() {
        let missing = fresh(3, Output::UsbMic);
        let mut runs = missing.clone();
        apply(&mut runs, &Action::SetupOutput(Output::UsbMic));
        let states = vec![missing, runs];
        let mut w = testing::switched(states, Page::FirstRun, egui::vec2(720.0, 520.0));
        way(&w.harness, USB).focus();
        w.harness.run_steps(2);
        w.harness.key_press(egui::Key::ArrowDown);
        w.harness.run_steps(2);
        w.at.set(1);
        w.harness.run_steps(40);
        for name in [USB, CABLE] {
            assert!(way(&w.harness, name).accesskit_node().is_disabled());
            assert!(!way(&w.harness, name).is_focused());
        }
        let on = way(&w.harness, USB).accesskit_node().toggled();
        assert_eq!(on, Some(egui::accesskit::Toggled::True));
        way(&w.harness, CABLE).click();
        w.harness.run_steps(40);
        let sent: Vec<Action> = w.links.iter().flat_map(|l| l.sent()).collect();
        let sets = |a: &Action| matches!(a, Action::SetOutput(_));
        assert!(!sent.iter().any(sets), "{sent:?}");
    }

    /// On Windows only a device's name says what it is.
    #[test]
    fn device_kinds_read_from_the_name_windows_gives() {
        crate::i18n::pin_english();
        for (name, kind) in [
            ("Microphone (RODE NT-USB)", "USB microphone"),
            (
                "Microphone Array (Realtek(R) Audio)",
                "Your computer’s microphone",
            ),
            (
                "Mikrofonarray (Intel® Smart Sound Technologie)",
                "Your computer’s microphone",
            ),
            ("Headset Microphone (USB Headset)", "Headset microphone"),
            (
                "Headset (WH-1000XM4 Hands-Free AG Audio)",
                "Bluetooth microphone",
            ),
            ("Mikrofon (Yeti X)", "Microphone"),
            (
                "Мікрофон (High Definition Audio Device)",
                "Your computer’s microphone",
            ),
            (
                "Line In (Realtek Semiconductor Corp.)",
                "Your computer’s audio input",
            ),
            (
                "Stereo Mix (Realtek(R) Audio)",
                "Your computer’s audio input",
            ),
        ] {
            assert_eq!(windows_device_note(name), kind, "{name}");
        }
    }

    #[test]
    fn device_kinds_read_from_the_node_name() {
        crate::i18n::pin_english();
        assert_eq!(
            device_note(
                "alsa_input.usb-RODE_Microphones_RODE_NT-USB-00.analog-stereo",
                "RODE NT-USB"
            ),
            "USB microphone"
        );
        assert_eq!(
            device_note(
                "alsa_input.pci-0000_00_1f.3.analog-stereo",
                "Built-in Audio"
            ),
            "Your computer’s microphone"
        );
        assert_eq!(
            device_note(
                "alsa_input.usb-Generic_USB_Headset-00.mono-fallback",
                "USB Headset"
            ),
            "Headset microphone"
        );
        assert_eq!(
            device_note("bluez_input.AA_BB", "WH-1000XM4"),
            "Bluetooth microphone"
        );
    }
}
