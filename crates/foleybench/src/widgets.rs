//! Small controls used all over the app.

use crate::theme::{Theme, body, medium, mix, mono};
use egui::{Align2, Color32, CursorIcon, DragValue, Key, Pos2, Rect, Response, Role, Sense, Shape, Stroke, Ui, WidgetInfo, pos2, vec2};
use foley_core::{MIN_DB, gain_to_db};
use foley_dsp::Param;

/// A square button with an icon. The text is shown as a tooltip and read out
/// by screen readers.
pub fn icon(ui: &mut Ui, t: &Theme, glyph: &str, hint: &str, on: bool) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(26.0, 24.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), on, hint));
    if ui.is_rect_visible(r) {
        let (fill, text) = match (on, resp.hovered() || resp.has_focus()) {
            (true, _) => (t.accent, t.on_accent),
            (false, true) => (t.hover, t.text),
            _ => (Color32::TRANSPARENT, if ui.is_enabled() { t.dim } else { t.line }),
        };
        ui.painter().rect_filled(r, 5, fill);
        if resp.has_focus() {
            ui.painter().rect_stroke(r, 5, Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
        }
        ui.painter().text(r.center(), Align2::CENTER_CENTER, glyph, body(16.0), text);
    }
    resp.on_hover_text(hint)
}

/// A letter that is lit when on, such as M and S.
pub fn letter(ui: &mut Ui, t: &Theme, text: &str, hint: &str, on: bool, color: Color32) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(20.0, 18.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, hint));
    let fill = if on {
        color
    } else if resp.hovered() {
        t.hover
    } else {
        t.raised
    };
    ui.painter().rect_filled(r, 4, fill);
    let ink = if on { if t.dark { t.deep } else { Color32::WHITE } } else { t.dim };
    ui.painter().text(r.center(), Align2::CENTER_CENTER, text, medium(11.0), ink);
    resp.on_hover_text(hint)
}

/// Reads `-3`, `+2`, `-inf` and small sums such as `-3-1.5`.
pub fn parse_db(text: &str) -> Option<f64> {
    let s = text.trim().to_lowercase().replace("db", "").replace('−', "-").replace(',', ".").replace(' ', "");
    if s.contains("inf") || s == "off" {
        return Some(MIN_DB as f64);
    }
    let mut sum = 0.0;
    let mut start = 0;
    let b = s.as_bytes();
    if b.is_empty() {
        return None;
    }
    for i in 1..=b.len() {
        if i == b.len() || ((b[i] == b'+' || b[i] == b'-') && b[i - 1].is_ascii_digit()) {
            sum += s[start..i].parse::<f64>().ok()?;
            start = i;
        }
    }
    Some(sum)
}

pub fn show_db(v: f64) -> String {
    if v <= MIN_DB as f64 + 0.05 { "-inf".into() } else { format!("{v:+.1}") }
}

/// A level that can be dragged or typed.
pub fn db_field(ui: &mut Ui, v: &mut f32, max: f32) -> Response {
    ui.add(
        DragValue::new(v)
            .speed(0.1)
            .range(MIN_DB..=max)
            .custom_formatter(|v, _| show_db(v))
            .custom_parser(parse_db)
            .update_while_editing(false),
    )
    .on_hover_cursor(CursorIcon::ResizeHorizontal)
}

fn arc(c: Pos2, r: f32, a: f32, b: f32) -> Vec<Pos2> {
    // 0 is lower left, 1 is lower right, going over the top.
    let n = 28;
    let at = |x: f32| {
        let w = (0.75 + x * 1.5) * std::f32::consts::PI;
        c + vec2(w.cos(), w.sin()) * r
    };
    (0..=n).map(|i| at(a + (b - a) * i as f32 / n as f32)).collect()
}

/// A knob for an effect parameter. Drag up and down, hold Shift for fine
/// steps, double-click to reset, right-click to type.
pub fn knob(ui: &mut Ui, t: &Theme, p: &Param, v: &mut f32, driven: bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(66.0, 68.0), Sense::click_and_drag());
    resp.widget_info(|| WidgetInfo::slider(true, *v as f64, p.name));
    let edit = resp.id.with("type");
    let mut unit = p.to_unit(*v);
    let mut changed = false;
    if resp.dragged() {
        let d = resp.drag_delta();
        let fine = ui.input(|i| i.modifiers.shift);
        let steps = if p.choices.is_empty() { 1.0 } else { 2.0 };
        // Kept apart from the value, so that stepped ones can still be dragged slowly.
        let mut raw = ui.data(|m| m.get_temp::<f32>(resp.id)).unwrap_or(unit);
        raw = (raw + (d.x - d.y) * steps * if fine { 0.0006 } else { 0.005 }).clamp(0.0, 1.0);
        ui.data_mut(|m| m.insert_temp(resp.id, raw));
        unit = raw;
        changed = true;
    } else {
        ui.data_mut(|m| m.remove::<f32>(resp.id));
    }
    if resp.has_focus() {
        let step = ui.input(|i| i.num_presses(Key::ArrowUp) as f32 - i.num_presses(Key::ArrowDown) as f32);
        if step != 0.0 {
            unit = if p.choices.is_empty() { unit + step * 0.02 } else { unit + step / (p.choices.len() - 1).max(1) as f32 };
            changed = true;
        }
    }
    if changed {
        *v = p.from_unit(unit);
    }
    if resp.double_clicked() {
        (*v, changed) = (p.default, true);
    }
    if resp.secondary_clicked() {
        ui.data_mut(|m| m.insert_temp(edit, p.text(*v)));
    }
    let c = pos2(rect.center().x, rect.top() + 22.0);
    let shown = p.to_unit(*v);
    let hot = resp.hovered() || resp.dragged() || resp.has_focus();
    let ink = if driven { t.tones[2] } else { t.accent };
    let pt = ui.painter().clone();
    pt.add(Shape::line(arc(c, 17.0, 0.0, 1.0), Stroke::new(3.0, t.line)));
    let zero = if p.min < 0.0 && p.max > 0.0 { p.to_unit(0.0) } else { 0.0 };
    if (shown - zero).abs() > 0.004 {
        pt.add(Shape::line(arc(c, 17.0, zero, shown), Stroke::new(3.0, ink)));
    }
    pt.circle_filled(c, 12.0, if hot { t.hover } else { t.raised });
    if let Some(end) = arc(c, 10.5, shown, shown).first() {
        pt.line_segment([c + (*end - c) * 0.35, *end], Stroke::new(2.0, t.text));
    }
    if let Some(mut text) = ui.data(|m| m.get_temp::<String>(edit)) {
        let r = Rect::from_center_size(pos2(rect.center().x, rect.top() + 47.0), vec2(64.0, 18.0));
        let e = ui.put(r, egui::TextEdit::singleline(&mut text).font(mono(10.5)).id(edit.with("box")));
        if !ui.data(|m| m.get_temp::<bool>(edit.with("asked")).unwrap_or(false)) {
            e.request_focus();
            ui.data_mut(|m| m.insert_temp(edit.with("asked"), true));
        }
        if e.lost_focus() {
            if let Some(n) = p.parse(&text).filter(|_| !ui.input(|i| i.key_pressed(Key::Escape))) {
                (*v, changed) = (n, true);
            }
            ui.data_mut(|m| {
                m.remove::<String>(edit);
                m.remove::<bool>(edit.with("asked"));
            });
        } else {
            ui.data_mut(|m| m.insert_temp(edit, text));
        }
    } else {
        pt.text(pos2(rect.center().x, rect.top() + 47.0), Align2::CENTER_CENTER, p.text(*v), mono(10.5), if hot { t.text } else { t.dim });
    }
    pt.text(pos2(rect.center().x, rect.top() + 60.0), Align2::CENTER_CENTER, p.name, body(10.5), t.dim);
    if changed {
        resp.mark_changed();
    }
    resp.on_hover_cursor(CursorIcon::ResizeVertical).on_hover_text("Drag up or down. Shift: finer. Double-click: reset. Right-click: type.")
}

/// Where a level sits on a meter or fader, from 0 to 1. More room near 0 dB.
pub fn db_unit(db: f32) -> f32 {
    let x = ((db + 60.0) / 66.0).clamp(0.0, 1.0);
    x.powf(1.6)
}
pub fn unit_db(u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    if u < 0.004 { MIN_DB } else { u.powf(1.0 / 1.6) * 66.0 - 60.0 }
}

/// Two bars with a clip light.
pub fn meter(ui: &Ui, t: &Theme, r: Rect, level: [f32; 2], id: egui::Id) {
    let p = ui.painter();
    p.rect_filled(r, 2, t.deep);
    let w = (r.width() - 1.0) / 2.0;
    let now = ui.input(|i| i.time);
    for (ch, v) in level.into_iter().enumerate() {
        let x = r.left() + ch as f32 * (w + 1.0);
        let db = gain_to_db(v);
        let key = id.with(("hold", ch));
        let (mut top, mut since) = ui.data(|m| m.get_temp::<(f32, f64)>(key)).unwrap_or((MIN_DB, 0.0));
        if db >= top || now - since > 1.6 {
            (top, since) = (db, now);
        }
        ui.data_mut(|m| m.insert_temp(key, (top, since)));
        let y = |d: f32| r.bottom() - db_unit(d) * r.height();
        for (from, to, c) in [(-90.0, -12.0, t.good), (-12.0, -3.0, mix(t.good, t.accent, 0.8)), (-3.0, 12.0, t.bad)] {
            if db > from {
                p.rect_filled(Rect::from_min_max(pos2(x, y(db.min(to))), pos2(x + w, y(from))), 0, c);
            }
        }
        if top > -58.0 {
            p.hline(x..=x + w, y(top), Stroke::new(1.5, if top > 0.0 { t.bad } else { t.text }));
        }
    }
}

/// The name of a field, in a column of fixed width.
pub fn name(ui: &mut Ui, t: &Theme, text: &str, width: f32) -> Response {
    let (r, q) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
    let text = fit_text(ui, text, body(12.5), width);
    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, text, body(12.5), t.dim);
    q
}

/// A line across the full width with a small title.
pub fn section(ui: &mut Ui, t: &Theme, title: &str) {
    ui.add_space(6.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
    let g = ui.painter().text(r.left_center(), Align2::LEFT_CENTER, title, medium(11.0), t.dim);
    ui.painter().hline(g.right() + 8.0..=r.right(), r.center().y, Stroke::new(1.0, t.line));
}

/// Whether a mouse button is down, so that a change is part of a drag.
pub fn held(ui: &Ui) -> bool {
    ui.input(|i| i.pointer.any_down())
}

/// Shortens text to fit, with an ellipsis.
pub fn fit_text(ui: &Ui, text: &str, font: egui::FontId, width: f32) -> String {
    let wide = |s: &str| ui.painter().layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x;
    if wide(text) <= width {
        return text.into();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if wide(&(chars[..mid].iter().collect::<String>() + "…")) <= width { lo = mid } else { hi = mid - 1 }
    }
    if lo == 0 { String::new() } else { chars[..lo].iter().collect::<String>() + "…" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_can_be_typed() {
        for (text, want) in
            [("-3", -3.0), ("+2 dB", 2.0), ("-3-1.5", -4.5), ("0", 0.0), ("-inf", -96.0), ("−6", -6.0), ("1,5", 1.5), ("-3+6", 3.0)]
        {
            assert_eq!(parse_db(text), Some(want), "{text}");
        }
        assert_eq!(parse_db("loud"), None);
        assert_eq!(parse_db(""), None);
        for d in [-50.0, -12.0, 0.0, 5.0] {
            assert!((unit_db(db_unit(d)) - d).abs() < 0.01);
        }
    }
}
