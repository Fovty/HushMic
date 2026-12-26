// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! A threshold on a level scale (Settings' noise gate): a track with the
//! sound's level as its bar and the threshold as the knob on it. The bar is
//! in the accent while it reaches the knob, grey while it stays under it.
//! A slider to the keyboard and to screen readers: the arrows move it by a
//! step, Page Up and Down by five, Home and End to its ends.

use eframe::egui::accesskit::{Action, ActionData};
use eframe::egui::{
    self, pos2, vec2, Key, Rect, Response, Sense, Stroke, StrokeKind, Ui, WidgetInfo, WidgetType,
};

use super::{a11y, focus_ring, shows_focus};

const KNOB: f32 = 8.0;
const TRACK_H: f32 = 8.0;
pub const HEIGHT: f32 = 24.0;

/// What the user did with it in this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Moved {
    /// The value changed.
    pub changed: bool,
    /// The pointer holds the knob.
    pub held: bool,
}

/// `value` within `range` (whole steps), `level` on the same scale (None:
/// nothing to show), `said` the value in words.
pub fn threshold(
    ui: &mut Ui,
    name: &str,
    value: &mut i32,
    range: (i32, i32),
    level: Option<f32>,
    said: impl Fn(i32) -> String,
) -> (Response, Moved) {
    let kit = super::super::kit(ui.ctx());
    let pal = kit.pal;
    let (lo, hi) = range;
    let (rect, resp) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::click_and_drag());
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), TRACK_H));
    // the knob stays inside the track's ends
    let (x0, x1) = (track.left() + KNOB, track.right() - KNOB);
    let at = |v: f32| x0 + ((v - lo as f32) / (hi - lo) as f32).clamp(0.0, 1.0) * (x1 - x0);
    let was = *value;

    let held = resp.is_pointer_button_down_on();
    if let Some(p) = resp.interact_pointer_pos().filter(|_| held) {
        if resp.drag_started() || !resp.dragged() {
            resp.request_focus();
        }
        let k = ((p.x - x0) / (x1 - x0)).clamp(0.0, 1.0);
        *value = lo + (k * (hi - lo) as f32).round() as i32;
    }
    if resp.has_focus() {
        // a slider's keys move the knob, never the focus
        let filter = egui::EventFilter {
            horizontal_arrows: true,
            vertical_arrows: true,
            ..Default::default()
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, filter));
        ui.ctx().input_mut(|i| {
            let mut n = |k| i.count_and_consume_key(egui::Modifiers::NONE, k) as i32;
            let up = n(Key::ArrowRight) + n(Key::ArrowUp) + 5 * n(Key::PageUp);
            let down = n(Key::ArrowLeft) + n(Key::ArrowDown) + 5 * n(Key::PageDown);
            *value = (*value + up - down).clamp(lo, hi);
            if n(Key::Home) > 0 {
                *value = lo;
            }
            if n(Key::End) > 0 {
                *value = hi;
            }
        });
    }
    // what a screen reader asks for, focused or not
    ui.ctx().input(|i| {
        let n = |a| i.num_accesskit_action_requests(resp.id, a) as i32;
        *value += n(Action::Increment) - n(Action::Decrement);
        for r in i.accesskit_action_requests(resp.id, Action::SetValue) {
            if let Some(ActionData::NumericValue(v)) = r.data {
                *value = v.round() as i32;
            }
        }
        *value = (*value).clamp(lo, hi);
    });

    let v = *value;
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Slider, true, name));
    a11y(ui.ctx(), resp.id, |n| {
        n.set_value(said(v));
        n.set_numeric_value(f64::from(v));
        n.set_min_numeric_value(f64::from(lo));
        n.set_max_numeric_value(f64::from(hi));
        n.set_numeric_value_step(1.0);
        for a in [Action::SetValue, Action::Increment, Action::Decrement] {
            n.add_action(a);
        }
    });
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let r = TRACK_H / 2.0;
        p.rect(
            track,
            r,
            pal.line,
            Stroke::new(1.0_f32, pal.line_strong),
            StrokeKind::Inside,
        );
        if let Some(l) = level.filter(|l| *l > lo as f32) {
            let bar = Rect::from_min_max(track.min, pos2(at(l), track.bottom()));
            let c = if l >= v as f32 {
                pal.accent
            } else {
                pal.ink_subtle
            };
            p.rect_filled(bar, r, c);
        }
        let c = pos2(at(v as f32), track.center().y);
        // a gap of the card's own colour keeps the knob apart from the bar
        p.circle_filled(c, KNOB + 2.0, super::backdrop(ui));
        p.circle_filled(c, KNOB, pal.ink);
        if shows_focus(&kit, &resp) {
            focus_ring(
                p,
                Rect::from_center_size(c, vec2(16.0, 16.0)),
                KNOB,
                pal.focus_ring(),
            );
        }
        if resp.hovered() || held {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }
    let moved = Moved {
        changed: *value != was,
        held,
    };
    (resp, moved)
}
