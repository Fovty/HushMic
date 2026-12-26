// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! A row's key where HushMic keeps the keys itself (Windows): set by
//! pressing it in a field that waits for it, changed, removed, and why some
//! keys can't be it.

use std::time::Duration;

use eframe::egui::{self, pos2, vec2, Rect, Stroke, StrokeKind, Ui};

use super::super::util::{child, rect, text_as, Speak};
use super::super::Cx;
use super::{action_part, row_copy, KeyPlace, DIAGRAM};
use crate::appstate::{Action, AppState, Keys};
use crate::shortcuts::keys::{Combo, Layout, Refusal};
use crate::shortcuts::Action as Shortcut;
use crate::tr;
use crate::ui::fonts::Type;
use crate::ui::icons::{self, Icon};
use crate::ui::motion::repaint_in;
use crate::ui::text;
use crate::ui::tokens::{radius, Palette};
use crate::ui::widgets::{self, Button};
use crate::window::keyboard::{layouts, Keyboard};

/// A change shows at once, and this long at most without the daemon's word.
const ANSWER_SECS: f64 = 2.0;
const TAB: u16 = 0x09;
const ESC: u16 = 0x1B;
const SPACE: u16 = 0x20;
const F4: u16 = 0x73;
/// The field that waits for keys.
const FIELD: egui::Vec2 = vec2(188.0, 32.0);
/// Between the controls of a key column.
const GAP: f32 = 8.0;

/// The four keys, while one is being set too.
#[derive(Default)]
pub struct Recorder {
    waiting: Option<Waiting>,
    sent: Option<Sent>,
    /// The row whose button takes the keyboard back.
    back: Option<Shortcut>,
}

/// A row that waits for its keys.
struct Waiting {
    action: Shortcut,
    /// From the field's first frame on, when it takes the keyboard.
    keyboard: Option<Keyboard>,
    /// Why the last keys can't be it.
    refused: Option<String>,
    /// It has what it waited for.
    last: Option<Last>,
    /// The words under the field that the page has scrolled to.
    in_view: String,
    /// Screenshots: it waits without the keyboard.
    posed: bool,
}

/// The keys a row's waiting ended with. The field stays until they are up:
/// what a held key repeats would reach the window, and there Ctrl+Q quits.
struct Last {
    /// The shortcut. None: Esc.
    keys: Option<String>,
    /// The key was seen to be up. What it repeated before may still be on
    /// its way to the window, for one more frame.
    up: bool,
}

/// A change the daemon has not answered yet.
struct Sent {
    action: Shortcut,
    keys: Keys,
    /// What its state said until then.
    was: Keys,
    at: f64,
}

/// The line under a row.
enum Said {
    /// Why its keys don't work, or can't be it.
    Wrong(String),
    /// What to know before keys are chosen.
    Note(String),
}

/// The column the rows keep for their keys, and whether it stands under the
/// action: the same for all four, so nothing moves when one is set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    key_w: f32,
    stacked: bool,
}

impl Recorder {
    /// The next keys are a row's: nothing else in the window may take them.
    pub fn recording(&self) -> bool {
        self.waiting.is_some()
    }

    /// The page goes: nothing waits for keys any more.
    pub fn stop(&mut self) {
        self.waiting = None;
        self.back = None;
    }

    /// The window is minimised: a row stops waiting, and has the keyboard
    /// when the window is back.
    pub fn pause(&mut self) {
        if let Some(w) = self.waiting.take() {
            self.back = Some(w.action);
        }
    }

    /// Screenshots: the row of `a` waits, after the keys `tried` if there
    /// were any.
    pub fn pose(&mut self, s: &AppState, a: Shortcut, tried: Option<&str>) {
        let keys = tried.and_then(|t| Combo::parse(t, &layouts()).ok());
        self.waiting = Some(Waiting {
            action: a,
            keyboard: None,
            refused: keys.and_then(|k| judge(k, a, s, &layouts()).err()),
            last: None,
            in_view: String::new(),
            posed: true,
        });
    }

    /// The change of `a` that is on its way, and how much longer it shows
    /// without the daemon's word.
    fn on_its_way(&self, s: &AppState, a: Shortcut, now: f64) -> Option<(&Keys, f64)> {
        let sent = self.sent.as_ref().filter(|sent| sent.action == a)?;
        let left = sent.at + ANSWER_SECS - now;
        (left > 0.0 && sent.was == known(s, a)).then_some((&sent.keys, left))
    }

    /// The key of `a`, a change that is on its way first.
    fn keys(&self, s: &AppState, a: Shortcut, now: f64) -> Keys {
        let coming = self.on_its_way(s, a, now);
        coming.map_or_else(|| known(s, a), |(keys, _)| keys.clone())
    }

    fn send(&mut self, cx: &Cx<'_>, a: Shortcut, keys: Option<String>) {
        self.sent = Some(Sent {
            action: a,
            keys: keys.clone().map_or(Keys::NotSet, Keys::Text),
            was: known(cx.state, a),
            at: cx.now,
        });
        cx.send(Action::SetShortcut(a, keys));
    }

    pub(super) fn fit(&self, ctx: &egui::Context, cx: &Cx<'_>, w: f32) -> Fit {
        let set = Button::secondary(&tr!("sc-set-win")).sm().width(ctx);
        let change = Button::secondary(&tr!("sc-change-win")).sm().width(ctx);
        let cancel = Button::ghost(&tr!("sc-cancel-win")).sm().width(ctx);
        let remove = Button::ghost("").xs().icon_only(Icon::Close).width(ctx);
        let key_w = Shortcut::ALL
            .iter()
            .map(|a| match text_of(&self.keys(cx.state, *a, cx.now)) {
                Some(t) => widgets::kbd_width(ctx, &named(t)) + 2.0 + remove + GAP + change,
                None => set,
            })
            .fold(FIELD.x + GAP + cancel, f32::max);
        Fit {
            key_w,
            stacked: cx.compact && w < DIAGRAM.x + key_w + 40.0 + 180.0,
        }
    }

    /// One row: the action, its diagram, its key with what changes it, and
    /// under them what is wrong with the key.
    pub(super) fn row(
        &mut self,
        ui: &mut Ui,
        cx: &mut Cx<'_>,
        a: Shortcut,
        fit: Fit,
        pal: &Palette,
    ) {
        let key_h = if fit.stacked { DIAGRAM.y } else { FIELD.y };
        let at = action_part(ui, a, vec2(fit.key_w, key_h), fit.stacked, pal);
        let waits = self.waiting.as_ref().is_some_and(|w| w.action == a);
        let said = if waits {
            self.field(ui, cx, a, &at, pal)
        } else {
            self.key(ui, cx, a, &at).map(Said::Wrong)
        };
        let mut all = at.row;
        if let Some(said) = said {
            let (icon, color, words) = match &said {
                Said::Wrong(words) => (Icon::Warn, pal.warn, words),
                Said::Note(words) => (Icon::Info, pal.ink_muted, words),
            };
            let o = all.left_bottom() + vec2(0.0, 8.0);
            let w = all.width() - 22.0;
            let b = text::layout(ui.ctx(), words, Type::CAP, pal.ink_muted, w);
            let mid = Type::CAP.line / 2.0;
            icons::paint(ui.painter(), icon, o + vec2(7.0, mid), 14.0, color);
            // read out when it appears: the keys were the user's try
            all.max.y = text_as(ui, b, o + vec2(22.0, 0.0), Speak::Live).bottom();
            // the field alone in view, at the window's lower edge, would
            // hide what is wrong with the keys
            let waiting = self.waiting.as_mut().filter(|w| w.action == a && !w.posed);
            if let Some(w) = waiting.filter(|w| w.in_view != *words) {
                ui.scroll_to_rect(all.expand2(vec2(0.0, 16.0)), None);
                w.in_view.clone_from(words);
            }
        }
        ui.advance_cursor_after_rect(all);
    }

    /// The key as it is, with Remove and Change, or Set key. Returns what is
    /// wrong with it.
    fn key(&mut self, ui: &mut Ui, cx: &Cx<'_>, a: Shortcut, at: &KeyPlace) -> Option<String> {
        let ctx = ui.ctx().clone();
        let (action, _) = row_copy(a);
        let keys = self.keys(cx.state, a, cx.now);
        if let Some((_, left)) = self.on_its_way(cx.state, a, cx.now) {
            // a daemon that refuses it says nothing
            repaint_in(&ctx, Duration::from_secs_f64(left));
        }
        let text = text_of(&keys).map(named);
        let text = text.as_deref();
        let (label, name) = match text {
            Some(_) => (
                tr!("sc-change-win"),
                tr!("sc-change-name-win", action = action.as_str()),
            ),
            None => (
                tr!("sc-set-win"),
                tr!("sc-set-name-win", action = action.as_str()),
            ),
        };
        let mut right = at.right;
        let set = Button::secondary(&label).sm();
        let set_at = rect(right - set.width(&ctx), at.cy - 16.0, set.width(&ctx), 32.0);
        if let Some(t) = text {
            let label = tr!("sc-remove-name-win", action = action.as_str());
            let remove = Button::ghost(&label).xs().icon_only(Icon::Close);
            let remove_w = remove.width(&ctx);
            let remove_at = rect(set_at.left() - GAP - remove_w, at.cy - 14.0, remove_w, 28.0);
            let chip_w = widgets::kbd_width(&ctx, t);
            let chip_at = rect(remove_at.left() - 2.0 - chip_w, at.cy - 13.0, chip_w, 26.0);
            widgets::kbd(&mut child(ui, chip_at, ("sc-key", a.id())), t);
            let r = child(ui, remove_at, ("sc-remove", a.id())).add(remove);
            if r.on_hover_text(tr!("sc-remove-win")).clicked() {
                self.send(cx, a, None);
                self.back = Some(a);
            }
            right = chip_at.left();
        }
        debug_assert!(right >= at.row.left(), "{a:?}: the key column overflows");
        let r = child(ui, set_at, ("sc-set", a.id())).add(set);
        widgets::a11y(&ctx, r.id, |n| {
            n.set_label(name);
            if let Some(t) = text {
                n.set_description(t);
            }
        });
        if self.back == Some(a) {
            self.back = None;
            r.request_focus();
        }
        if r.clicked() {
            self.waiting = Some(Waiting {
                action: a,
                keyboard: None,
                refused: None,
                last: None,
                in_view: String::new(),
                posed: false,
            });
            ctx.request_repaint();
        }
        match keys {
            Keys::Taken(t) => Some(tr!("sc-taken-win", keys = named(&t))),
            _ => None,
        }
    }

    /// The field that waits for keys, with the modifiers held so far, and
    /// Cancel for the pointer. Returns what to say under it.
    fn field(
        &mut self,
        ui: &mut Ui,
        cx: &Cx<'_>,
        a: Shortcut,
        at: &KeyPlace,
        pal: &Palette,
    ) -> Option<Said> {
        let ctx = ui.ctx().clone();
        let label = tr!("sc-cancel-win");
        let cancel = Button::ghost(&label).sm();
        let cancel_w = cancel.width(&ctx);
        let cancel_at = rect(at.right - cancel_w, at.cy - 16.0, cancel_w, 32.0);
        let field = Rect::from_min_size(
            pos2(cancel_at.left() - GAP - FIELD.x, at.cy - FIELD.y / 2.0),
            FIELD,
        );
        let id = ui.id().with(("sc-field", a.id()));
        let r = ui.interact(field, id, egui::Sense::focusable_noninteractive());
        let w = self.waiting.as_mut()?;
        if w.keyboard.is_none() && !w.posed {
            r.request_focus();
            w.keyboard = Some(Keyboard::watch(&ctx));
        }
        ctx.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            )
        });
        let look = w
            .keyboard
            .as_ref()
            .map(|k| k.look(&ctx))
            .unwrap_or_default();
        ctx.input_mut(|i| i.events.retain(|e| !is_key(e)));

        let got = w.last.as_ref().and_then(|l| l.keys.clone());
        let more = if got.is_some() { "" } else { "+…" };
        let keys = named(&got.unwrap_or_else(|| look.held.held().join("+")));
        let shown = if keys.is_empty() {
            text::layout_elided(
                &ctx,
                &tr!("sc-recording-win"),
                Type::CAP,
                pal.ink_muted,
                FIELD.x - 20.0,
            )
        } else {
            let keys = format!("{keys}{more}");
            text::layout_elided(&ctx, &keys, Type::MONO, pal.ink, FIELD.x - 20.0)
        };
        let p = ui.painter();
        let edge = Stroke::new(1.0_f32, pal.line_strong);
        p.rect(
            field,
            radius::SM,
            pal.surface_raised,
            edge,
            StrokeKind::Inside,
        );
        // whatever brought it up: this is where the keys go
        widgets::focus_ring(p, field, radius::SM, pal.focus_ring());
        shown.paint_centered_y(p, field.left() + 10.0, field.center().y);
        let (action, _) = row_copy(a);
        let name = tr!("sc-recording-name-win", action = action);
        r.widget_info(|| egui::WidgetInfo {
            label: Some(name.clone()),
            current_text_value: Some(keys.clone()),
            ..egui::WidgetInfo::new(egui::WidgetType::TextEdit)
        });

        let said = match &w.refused {
            Some(why) => Said::Wrong(why.clone()),
            None => Said::Note(tr!("sc-recording-note-win")),
        };
        let cancelled = child(ui, cancel_at, ("sc-cancel", a.id()))
            .add(cancel)
            .clicked();
        let esc = Combo {
            key: ESC,
            ..Combo::default()
        };
        let through = w.last.as_ref().is_some_and(|l| l.up);
        let ends = |keys| Some(Last { keys, up: false });
        // a frame that nothing else asks for
        let mut next = look.pressed.is_some();
        if cancelled || through {
            self.waiting = None;
            self.back = Some(a);
            next = true;
        } else if !(w.posed || r.has_focus()) {
            // a click elsewhere, or a question over the page. Or another
            // window is in front: the row has the keyboard when this one is
            // back
            self.waiting = None;
            self.back = (!ctx.input(|i| i.focused)).then_some(a);
            next = true;
        } else if let Some(last) = &mut w.last {
            last.up = !look.down;
            next |= last.up;
        } else if let Some(keys) = look.pressed.filter(|k| !leaves(k)) {
            if keys == esc {
                w.last = ends(None);
            } else {
                match judge(keys, a, cx.state, &layouts()) {
                    Ok(text) => {
                        w.refused = None;
                        w.last = ends(Some(text.clone()));
                        if known(cx.state, a) != Keys::Text(text.clone()) {
                            self.send(cx, a, Some(text));
                        }
                    }
                    Err(why) => w.refused = Some(why),
                }
            }
        }
        if next {
            ctx.request_repaint();
        }
        Some(said)
    }
}

/// The key of `a` as the daemon has it.
fn known(s: &AppState, a: Shortcut) -> Keys {
    let k = s.shortcuts.keys.iter().find(|k| k.action == a);
    k.map(|k| k.keys.clone()).unwrap_or_default()
}

fn text_of(keys: &Keys) -> Option<&str> {
    match keys {
        Keys::Text(t) | Keys::Taken(t) if !t.trim().is_empty() => Some(t),
        _ => None,
    }
}

/// "Ctrl+Alt+M" with the names the keys have in the window's language. The
/// settings and the command line keep the English ones.
fn named(keys: &str) -> String {
    if keys.is_empty() {
        return String::new();
    }
    let words = keys.split('+').map(|key| tr!("sc-key-win", key = key));
    words.collect::<Vec<_>>().join("+")
}

/// What a key pressed anywhere in the window comes as.
fn is_key(e: &egui::Event) -> bool {
    use egui::Event::*;
    matches!(e, Key { .. } | Text(_) | Copy | Cut | Paste(_))
}

/// The keys that lead to another window, open this one's menu or close it.
/// Windows does that while a row waits too, so they are not meant for it.
fn leaves(k: &Combo) -> bool {
    match k.key {
        TAB => k.alt || k.win,
        ESC => k.ctrl || k.alt || k.win,
        F4 | SPACE => k.alt && !k.ctrl && !k.win,
        _ => false,
    }
}

/// Whether `keys` can be the shortcut for `a`: their text, or why not.
fn judge(
    keys: Combo,
    a: Shortcut,
    s: &AppState,
    layouts: &[impl Layout],
) -> Result<String, String> {
    let text = keys.text(layouts).ok_or_else(|| tr!("sc-unknown-win"))?;
    keys.allowed_for(a, layouts).map_err(|why| match why {
        Refusal::Types(c) => tr!("sc-types-win", keys = named(&text), char = c.to_string()),
        Refusal::NeedsModifier => tr!("sc-not-allowed-win"),
        Refusal::NoHold => tr!("sc-no-hold-win"),
        _ => tr!("sc-unknown-win"),
    })?;
    let has = |other: &Shortcut| {
        let theirs = known(s, *other);
        text_of(&theirs).is_some_and(|t| Combo::parse(t, layouts) == Ok(keys))
    };
    match Shortcut::ALL.iter().find(|o| **o != a && has(o)) {
        Some(other) => {
            let (action, _) = row_copy(*other);
            Err(tr!("sc-doubled-win", keys = named(&text), action = action))
        }
        None => Ok(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appstate::mock::{state, Scenario, Windows};
    use crate::appstate::Page;
    use crate::pages::testing::{self, Window};
    use crate::shortcuts::keys::tests::{GERMAN, US};
    use crate::window::Link;
    use eframe::egui::{Key, Modifiers};
    use egui_kittest::kittest::{NodeT, Queryable};

    const FIELD_OF_MUTE: &str = "Press the keys for Toggle mute. Esc cancels.";
    const NOTE: &str = "No other app gets these keys while HushMic runs.";
    const CTRL_ALT: Modifiers = Modifiers {
        ctrl: true,
        alt: true,
        command: true,
        ..Modifiers::NONE
    };

    /// Shortcuts on 60 Hz frames, scrolled to.
    fn open_with(link: Link, size: egui::Vec2) -> Window {
        crate::i18n::pin_english();
        let mut w = testing::at_60hz_with(link, Page::Shortcuts, size, |_| {});
        w.harness.run_steps(60);
        w
    }

    /// The same on a daemon that does what it is told.
    fn open(on: Windows) -> Window {
        let link = Link::mock(state(Scenario::Windows(on)), || {});
        open_with(link, vec2(960.0, 640.0))
    }

    /// The key goes down (or its repeat comes), or up.
    fn key(w: &mut Window, held: Modifiers, key: Key, pressed: bool) {
        let input = w.harness.input_mut();
        input.modifiers = held;
        input.events.push(egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: held,
        });
        w.harness.step();
    }

    /// Down with the modifiers, and up again.
    fn press(w: &mut Window, held: Modifiers, k: Key) {
        key(w, held, k, true);
        key(w, held, k, false);
        w.harness.input_mut().modifiers = Modifiers::NONE;
        w.harness.run_steps(3);
    }

    /// What the window asked of the system in the last frame, and when it
    /// wants the next one.
    fn asked(w: &Window) -> (Vec<egui::ViewportCommand>, Duration) {
        let out = &w.harness.output().viewport_output[&egui::ViewportId::ROOT];
        (out.commands.clone(), out.repaint_delay)
    }

    fn click(w: &mut Window, label: &str) {
        w.harness.get_by_label(label).click();
        w.harness.run_steps(4);
    }

    fn shown(w: &Window, label: &str) -> bool {
        w.harness.query_by_label(label).is_some()
    }

    fn focused(w: &Window, label: &str) -> bool {
        let node = w.harness.get_by_label(label);
        node.accesskit_node().is_focused()
    }

    /// What was sent, without the window's reports on itself.
    fn sent(w: &Window) -> Vec<Action> {
        let own = |a: &Action| matches!(a, Action::SetShortcut(..));
        w.link.sent().into_iter().filter(own).collect()
    }

    fn set(a: Shortcut, keys: Option<&str>) -> Action {
        Action::SetShortcut(a, keys.map(Into::into))
    }

    #[test]
    fn a_key_is_set_changed_and_removed() {
        let mut w = open(Windows::KeysNone);
        click(&mut w, "Set key for Toggle mute");
        assert!(focused(&w, FIELD_OF_MUTE));
        assert!(shown(&w, NOTE) && shown(&w, "Cancel"));
        press(&mut w, CTRL_ALT, Key::M);
        let mute = Shortcut::ToggleMute;
        assert_eq!(sent(&w), [set(mute, Some("Ctrl+Alt+M"))]);
        assert!(shown(&w, "Ctrl+Alt+M") && !shown(&w, NOTE));
        // the keyboard goes on from the row
        assert!(focused(&w, "Change key for Toggle mute"));

        // Enter presses the button, and is not the key
        press(&mut w, Modifiers::NONE, Key::Enter);
        assert!(focused(&w, FIELD_OF_MUTE));
        press(&mut w, CTRL_ALT, Key::ArrowLeft);
        assert_eq!(sent(&w).last(), Some(&set(mute, Some("Ctrl+Alt+Left"))));

        // the same keys again change nothing
        let before = sent(&w).len();
        click(&mut w, "Change key for Toggle mute");
        press(&mut w, CTRL_ALT, Key::ArrowLeft);
        assert!(!shown(&w, FIELD_OF_MUTE));
        assert_eq!(sent(&w).len(), before);

        click(&mut w, "Remove key for Toggle mute");
        assert_eq!(sent(&w).last(), Some(&set(mute, None)));
        assert!(!shown(&w, "Remove key for Toggle mute"));
        assert!(focused(&w, "Set key for Toggle mute"));
    }

    /// Also for a row at the window's lower edge.
    #[test]
    fn the_words_under_the_field_are_in_view_with_it() {
        let link = Link::mock(state(Scenario::Windows(Windows::KeysNone)), || {});
        let mut w = testing::at_60hz_with(link, Page::Settings, vec2(960.0, 640.0), |_| {});
        w.harness.run_steps(60);
        let bottom = |w: &Window, label: &str| w.harness.get_by_label(label).rect().bottom();
        let set = "Set key for Push to talk";
        assert!(
            bottom(&w, set) > 640.0,
            "the row is below the edge at first"
        );
        w.harness.get_by_label(set).click_accesskit();
        w.harness.run_steps(60);
        assert!(bottom(&w, NOTE) < 640.0, "{}", bottom(&w, NOTE));
        press(&mut w, Modifiers::NONE, Key::K);
        w.harness.run_steps(60);
        let why = "Add Ctrl, Alt or the Windows key, or use a key such as Scroll Lock or F13.";
        assert!(bottom(&w, why) < 640.0, "{}", bottom(&w, why));
    }

    #[test]
    fn it_stops_waiting_without_a_key() {
        let mut w = open(Windows::KeysNone);
        let start = |w: &mut Window| {
            click(w, "Set key for Toggle mute");
            assert!(shown(w, FIELD_OF_MUTE));
        };
        // Esc and Cancel give the keyboard back to the row
        start(&mut w);
        press(&mut w, Modifiers::NONE, Key::Escape);
        assert!(!shown(&w, FIELD_OF_MUTE));
        assert!(focused(&w, "Set key for Toggle mute"));
        start(&mut w);
        click(&mut w, "Cancel");
        assert!(!shown(&w, FIELD_OF_MUTE));
        // another row's button: that one waits
        start(&mut w);
        click(&mut w, "Set key for Push to talk");
        assert!(!shown(&w, FIELD_OF_MUTE));
        assert!(shown(&w, "Press the keys for Push to talk. Esc cancels."));
        // a click beside it
        for pressed in [true, false] {
            w.harness
                .input_mut()
                .events
                .push(egui::Event::PointerButton {
                    pos: egui::pos2(900.0, 40.0),
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
            w.harness.run_steps(2);
        }
        assert!(!shown(&w, "Press the keys for Push to talk. Esc cancels."));
        // and the row doesn't take the keyboard back from what was clicked
        assert!(!focused(&w, "Set key for Push to talk"));
        // another page
        start(&mut w);
        *w.page.borrow_mut() = Page::Live;
        w.harness.run_steps(3);
        *w.page.borrow_mut() = Page::Shortcuts;
        w.harness.run_steps(60);
        assert!(!shown(&w, FIELD_OF_MUTE));
        assert_eq!(sent(&w), []);
    }

    /// Another window comes to the front: what is typed there is not for the
    /// row, which has the keyboard when this window is back. The same when it
    /// was minimised.
    #[test]
    fn it_waits_only_in_the_window_in_front() {
        let mut w = open(Windows::KeysNone);
        click(&mut w, "Set key for Toggle mute");
        w.harness.input_mut().focused = false;
        w.harness.step();
        press(&mut w, CTRL_ALT, Key::M);
        assert!(!shown(&w, FIELD_OF_MUTE));
        assert_eq!(sent(&w), []);
        w.harness.input_mut().focused = true;
        w.harness.run_steps(3);
        assert!(focused(&w, "Set key for Toggle mute"));

        press(&mut w, Modifiers::NONE, Key::Enter);
        assert!(focused(&w, FIELD_OF_MUTE));
        testing::minimise(&mut w.harness, true);
        testing::minimise(&mut w.harness, false);
        assert!(focused(&w, "Set key for Toggle mute"));
    }

    /// The window's own keys, and those that move the focus.
    #[test]
    fn a_waiting_row_has_every_key() {
        let mut w = open(Windows::KeysNone);
        click(&mut w, "Set key for Toggle mute");
        for key in [Key::Tab, Key::ArrowDown, Key::Enter, Key::Space] {
            press(&mut w, Modifiers::NONE, key);
            assert!(focused(&w, FIELD_OF_MUTE), "{key:?}");
        }
        press(&mut w, Modifiers::CTRL | Modifiers::COMMAND, Key::Q);
        assert_eq!(
            sent(&w),
            [set(Shortcut::ToggleMute, Some("Ctrl+Q"))],
            "Ctrl+Q is a key like any other here"
        );
        assert!(!w.link.sent().contains(&Action::Quit));
    }

    /// What a held key repeats is not for the window: Ctrl+Q would quit
    /// HushMic, Ctrl+W close the window, Ctrl+Tab and Esc take the keyboard
    /// away from the row, Enter press the button that has it then, and
    /// Ctrl+Minus make the page smaller.
    #[test]
    fn a_held_key_is_the_rows_until_it_is_up() {
        const CTRL: Modifiers = Modifiers {
            ctrl: true,
            command: true,
            ..Modifiers::NONE
        };
        let mut w = open(Windows::KeysNone);
        let at = w.harness.get_by_label("Toggle mute").rect();
        let mut button = "Set key for Toggle mute";
        let mut all = Vec::new();
        for (held, k, text) in [
            (Modifiers::NONE, Key::Escape, ""),
            (CTRL, Key::Q, "Ctrl+Q"),
            (CTRL, Key::W, "Ctrl+W"),
            (CTRL, Key::Tab, "Ctrl+Tab"),
            (CTRL, Key::Enter, "Ctrl+Enter"),
            (CTRL, Key::Minus, "Ctrl+Minus"),
            (CTRL_ALT, Key::End, "Ctrl+Alt+End"),
        ] {
            click(&mut w, button);
            for _ in 0..8 {
                key(&mut w, held, k, true);
                assert!(focused(&w, FIELD_OF_MUTE), "{k:?}");
                assert_eq!(asked(&w).0, [], "{k:?}");
            }
            // the field shows what it got
            let field = w.harness.get_by_label(FIELD_OF_MUTE);
            let value = field.accesskit_node().value();
            assert_eq!(value.unwrap_or_default(), text);
            assert!(!shown(&w, "Quit HushMic?"), "{k:?}");
            assert_eq!(w.harness.ctx.zoom_factor(), 1.0, "{k:?}");
            key(&mut w, held, k, false);
            w.harness.input_mut().modifiers = Modifiers::NONE;
            w.harness.run_steps(3);
            assert!(!shown(&w, FIELD_OF_MUTE), "{k:?}");
            // once, and nothing else but it
            if !text.is_empty() {
                button = "Change key for Toggle mute";
                all.push(set(Shortcut::ToggleMute, Some(text)));
            }
            assert_eq!(sent(&w), all);
            assert!(focused(&w, button), "{k:?}");
            assert_eq!(w.harness.get_by_label("Toggle mute").rect(), at);
            assert!(!w.link.sent().contains(&Action::Quit), "{k:?}");
        }
    }

    #[test]
    fn keys_windows_leaves_the_window_with_are_not_taken() {
        let mut w = open(Windows::KeysNone);
        click(&mut w, "Set key for Toggle mute");
        let shift = Modifiers::SHIFT;
        for (held, key) in [
            (Modifiers::ALT, Key::Tab),
            (Modifiers::ALT | shift, Key::Tab),
            (CTRL_ALT, Key::Tab),
            (Modifiers::ALT, Key::Escape),
            (Modifiers::CTRL, Key::Escape),
            (Modifiers::CTRL | shift, Key::Escape),
            (Modifiers::ALT, Key::F4),
            (Modifiers::ALT, Key::Space),
        ] {
            press(&mut w, held, key);
            assert!(focused(&w, FIELD_OF_MUTE), "{held:?} {key:?}");
            assert!(shown(&w, NOTE), "{held:?} {key:?}");
        }
        assert_eq!(sent(&w), []);
        press(&mut w, CTRL_ALT, Key::Space);
        assert_eq!(
            sent(&w),
            [set(Shortcut::ToggleMute, Some("Ctrl+Alt+Space"))]
        );
    }

    #[test]
    fn keys_that_cant_be_it_say_why() {
        let mut w = open(Windows::InCall);
        click(&mut w, "Set key for Push to mute");
        let field = "Press the keys for Push to mute. Esc cancels.";
        for (held, key, why) in [
            (
                Modifiers::NONE,
                Key::M,
                "Add Ctrl, Alt or the Windows key, or use a key such as Scroll Lock or F13.",
            ),
            (
                CTRL_ALT,
                Key::M,
                "Ctrl+Alt+M is already set for Toggle mute.",
            ),
            (
                CTRL_ALT,
                Key::Q,
                "Ctrl+Alt+Q types @ on your keyboard. Choose other keys.",
            ),
            (
                Modifiers::CTRL,
                Key::F25,
                "HushMic can’t use this key. Choose another one.",
            ),
        ] {
            press(&mut w, held, key);
            assert!(shown(&w, why), "{key:?}");
            assert!(focused(&w, field), "{key:?}: it goes on waiting");
            assert!(!shown(&w, NOTE));
        }
        assert_eq!(sent(&w), []);
        // the next try can be the right one
        press(&mut w, Modifiers::NONE, Key::F13);
        assert_eq!(sent(&w), [set(Shortcut::PushToMute, Some("F13"))]);
    }

    #[test]
    fn the_keyboard_and_the_action_have_a_say() {
        crate::i18n::pin_english();
        let s = state(Scenario::Windows(Windows::KeysNone));
        let keys = |ctrl, alt, key: u8| Combo {
            ctrl,
            alt,
            key: key.into(),
            ..Combo::default()
        };
        let at = keys(true, true, b'Q');
        let mute = Shortcut::ToggleMute;
        assert_eq!(
            judge(at, mute, &s, &[GERMAN]),
            Err("Ctrl+Alt+Q types @ on your keyboard. Choose other keys.".into())
        );
        assert_eq!(judge(at, mute, &s, &[US]), Ok("Ctrl+Alt+Q".into()));
        // one of two keyboards is enough
        assert!(judge(at, mute, &s, &[US, GERMAN]).is_err());
        // Pause ends as soon as it is pressed
        let pause = keys(false, false, 0x13);
        assert_eq!(judge(pause, mute, &s, &[US]), Ok("Pause".into()));
        assert_eq!(
            judge(pause, Shortcut::PushToTalk, &s, &[US]),
            Err("Pause can’t be held down. Choose another key.".into())
        );
        let alone = keys(true, false, b'Q');
        assert_eq!(judge(alone, mute, &s, &[GERMAN]), Ok("Ctrl+Q".into()));
    }

    #[test]
    fn taken_keys_say_so_and_can_be_tried_again() {
        let mut w = open(Windows::KeysTaken);
        let taken = "Another app already uses Ctrl+Alt+B. Choose other keys.";
        assert!(shown(&w, taken) && shown(&w, "Ctrl+Alt+B"));
        click(&mut w, "Change key for Toggle noise suppression");
        assert!(!shown(&w, taken));
        press(&mut w, CTRL_ALT, Key::B);
        assert_eq!(
            sent(&w),
            [set(Shortcut::ToggleBypass, Some("Ctrl+Alt+B"))],
            "the other app may be gone"
        );
    }

    /// The daemon that never answers: the old key comes back, and nothing
    /// has to move in the window for that.
    #[test]
    fn a_change_shows_at_once_and_not_for_ever() {
        let link = Link::recording(state(Scenario::Windows(Windows::KeysNone)));
        let mut w = open_with(link, vec2(960.0, 640.0));
        let rests = asked(&w).1;
        click(&mut w, "Set key for Toggle mute");
        press(&mut w, CTRL_ALT, Key::M);
        w.harness.run_steps(60);
        assert!(shown(&w, "Ctrl+Alt+M"));
        let next = asked(&w).1.as_secs_f64();
        assert!(next < ANSWER_SECS - 0.9, "{next}");
        w.harness.run_steps(60);
        assert!(!shown(&w, "Ctrl+Alt+M"));
        assert!(shown(&w, "Set key for Toggle mute"));
        w.harness.run_steps(30);
        assert_eq!(asked(&w).1, rests, "it asks for no more frames");
    }

    /// What the daemon says counts, also before the change has shown for
    /// long: another program has these keys.
    #[test]
    fn the_daemons_answer_takes_the_changes_place() {
        let none = state(Scenario::Windows(Windows::KeysNone));
        let mut answer = none.clone();
        answer.shortcuts.keys[0].keys = Keys::Taken("Ctrl+Alt+M".into());
        assert_eq!(answer.shortcuts.keys[0].action, Shortcut::ToggleMute);
        let size = vec2(960.0, 640.0);
        let mut w = testing::switched(vec![none, answer], Page::Shortcuts, size);
        w.harness.run_steps(60);
        w.harness.get_by_label("Set key for Toggle mute").click();
        w.harness.run_steps(4);
        for pressed in [true, false] {
            let input = w.harness.input_mut();
            input.modifiers = CTRL_ALT;
            input.events.push(egui::Event::Key {
                key: Key::M,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: CTRL_ALT,
            });
            w.harness.run_steps(3);
        }
        let why = "Another app already uses Ctrl+Alt+M. Choose other keys.";
        assert!(w.harness.query_by_label("Ctrl+Alt+M").is_some());
        assert!(w.harness.query_by_label(why).is_none());
        w.at.set(1);
        w.harness.run_steps(2);
        assert!(w.harness.query_by_label(why).is_some());
    }

    /// Setting a key moves nothing but what stands under its row.
    #[test]
    fn the_rows_keep_their_columns() {
        for size in [vec2(960.0, 640.0), vec2(720.0, 520.0)] {
            let link = Link::mock(state(Scenario::Windows(Windows::KeysNone)), || {});
            let mut w = open_with(link, size);
            let name = |w: &Window| w.harness.get_by_label("Toggle mute").rect();
            let button = |w: &Window, label: &str| w.harness.get_by_label(label).rect();
            let (at, first) = (name(&w), button(&w, "Set key for Toggle mute"));
            click(&mut w, "Set key for Toggle mute");
            assert_eq!(name(&w), at, "{size:?}");
            let field = button(&w, FIELD_OF_MUTE);
            assert!(
                (field.center().y - first.center().y).abs() < 0.6,
                "{size:?}"
            );
            press(&mut w, CTRL_ALT, Key::M);
            assert_eq!(name(&w), at, "{size:?}");
            let change = button(&w, "Change key for Toggle mute");
            assert!((change.right() - first.right()).abs() < 0.6, "{size:?}");
            assert!((change.center().y - first.center().y).abs() < 0.6);
        }
    }
}
