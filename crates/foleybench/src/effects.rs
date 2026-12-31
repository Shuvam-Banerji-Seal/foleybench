//! Racks of effects, and the displays some of them have.

use crate::{
    session::Session,
    theme::{Theme, body, medium, mix, mono},
    timeline::{add_lane, effect_menu},
    widgets::{self, held, icon, knob},
};
use egui::{Align2, Color32, CursorIcon, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use egui_phosphor::regular as ph;
use foley_core::{edit::Rack, *};
use foley_dsp::{Spec, analysis::Spectrum, dynamics::compress, filter::*, spec};

#[derive(Clone, Copy)]
struct Moved(Rack, Id);

fn value(e: &Effect, s: &Spec, id: &str) -> f32 {
    let rest = s.index(id).map_or(0.0, |i| s.params[i].default);
    e.params.get(id).copied().unwrap_or(rest)
}

fn with(p: &mut Project, place: Rack, id: Id, f: impl FnOnce(&mut Effect)) {
    if let Some(e) = p.rack_mut(place).and_then(|r| r.iter_mut().find(|e| e.id == id)) {
        f(e);
    }
}

fn set(s: &mut Session, on: bool, place: Rack, id: Id, list: &[(&str, f32)]) {
    let list: Vec<(String, f32)> = list.iter().map(|(k, v)| (k.to_string(), *v)).collect();
    s.live(on, "Effect setting", |p| with(p, place, id, |e| e.params.extend(list)));
}

pub fn rack(ui: &mut Ui, s: &mut Session, t: &Theme, place: Rack) {
    let p = s.project().clone();
    let Some(list) = p.rack(place) else { return };
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Effects").font(medium(12.5)));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.menu_button(format!("{} Add", ph::PLUS), |ui| {
                effect_menu(ui, |kind| {
                    s.history.edit("Add effect", |p| p.add_effect(place, kind));
                });
                ui.separator();
                chain_menu(ui, s, place);
            });
        });
    });
    if list.is_empty() {
        ui.add_space(4.0);
        ui.label(egui::RichText::new("No effects yet. They run from top to bottom.").color(t.dim));
    }
    let mut to = None;
    for (i, e) in list.iter().enumerate() {
        let Some(sp) = spec(&e.kind) else {
            absent(ui, s, t, place, e);
            continue;
        };
        let r = ui.push_id(e.id, |ui| card(ui, s, t, place, e, sp, i)).response;
        // Dropping another card here puts it before this one.
        if let Some(m) = r.dnd_hover_payload::<Moved>()
            && m.0 == place
        {
            ui.painter().hline(r.rect.x_range(), r.rect.top() - 3.0, Stroke::new(2.0, t.accent));
        }
        if let Some(m) = r.dnd_release_payload::<Moved>()
            && m.0 == place
        {
            to = Some((m.1, i));
        }
    }
    if let Some((id, at)) = to {
        s.history.edit("Reorder effects", |p| {
            if let Some(r) = p.rack_mut(place)
                && let Some(from) = r.iter().position(|e| e.id == id)
            {
                let e = r.remove(from);
                r.insert(at.min(r.len()), e);
            }
        });
    }
}

/// A plugin this computer does not have. Its settings are kept.
fn absent(ui: &mut Ui, s: &mut Session, t: &Theme, place: Rack, e: &Effect) {
    let name = e.kind.strip_prefix("clap:").unwrap_or(&e.kind);
    egui::Frame::new().fill(t.raised).corner_radius(7).inner_margin(egui::Margin::symmetric(8, 6)).stroke(Stroke::new(1.0, t.line)).show(
        ui,
        |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let text = if s.finding_plugins() { format!("Looking for {name}…") } else { format!("{name} is not installed") };
                ui.add(egui::Label::new(egui::RichText::new(text).color(t.dim)).truncate())
                    .on_hover_text("The sound passes unchanged. Its settings stay in the project for when the plugin is there again.");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon(ui, t, ph::X, "Remove", false).clicked() {
                        s.history.edit("Remove effect", |p| p.remove_effect(place, e.id));
                    }
                });
            });
        },
    );
    ui.add_space(3.0);
}

/// Whole racks: ready-made, saved, and saving this one.
fn chain_menu(ui: &mut Ui, s: &mut Session, place: Rack) {
    ui.menu_button("Ready-made chains", |ui| {
        for (name, about, steps) in crate::chains::READY {
            if ui.button(*name).on_hover_text(*about).clicked() {
                let list = crate::chains::build(steps);
                s.history.edit("Add chain", |p| p.paste_effects(place, &list));
                ui.close();
            }
        }
    });
    let saved = crate::chains::saved();
    if !saved.is_empty() {
        ui.menu_button("My chains", |ui| {
            for name in saved {
                let q = ui.button(&name).on_hover_text("Right-click to delete");
                if q.clicked() {
                    match crate::chains::load(&name) {
                        Some(list) => s.history.edit("Add chain", |p| p.paste_effects(place, &list)),
                        None => s.complain(format!("{name} could not be read.")),
                    }
                    ui.close();
                }
                if q.secondary_clicked() {
                    crate::chains::forget(&name);
                }
            }
        });
    }
    let list = s.project().rack(place).cloned().unwrap_or_default();
    if !list.is_empty() {
        ui.menu_button("Save this chain", |ui| {
            let key = egui::Id::unique("chain name");
            let mut name = ui.data(|m| m.get_temp::<String>(key)).unwrap_or_default();
            ui.add(egui::TextEdit::singleline(&mut name).hint_text("Name")).accessible_name("Name of the chain");
            ui.data_mut(|m| m.insert_temp(key, name.clone()));
            if ui.button("Save").clicked() {
                match crate::chains::save(&name, &list) {
                    Ok(()) => s.toast(format!("Saved. Find it under My chains as \"{}\".", name.trim())),
                    Err(e) => s.complain(e),
                }
                ui.close();
            }
        });
    }
}

fn card(ui: &mut Ui, s: &mut Session, t: &Theme, place: Rack, e: &Effect, sp: &'static Spec, slot: usize) {
    let frame = egui::Frame::new()
        .fill(if e.on { t.raised } else { mix(t.raised, t.base, 0.6) })
        .corner_radius(7)
        .inner_margin(egui::Margin::symmetric(8, 6))
        .stroke(Stroke::new(1.0, t.line));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        let shut = ui.scope_id().with("shut");
        let mut closed = ui.data(|m| m.get_temp::<bool>(shut)).unwrap_or(false);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if icon(ui, t, ph::POWER, if e.on { "Switch off" } else { "Switch on" }, false).clicked() {
                s.history.edit("Effect on or off", |p| with(p, place, e.id, |e| e.on ^= true));
            }
            let name = ui.add(
                egui::Label::new(egui::RichText::new(sp.name).font(medium(12.5)).color(if e.on { t.text } else { t.dim }))
                    .selectable(false)
                    .sense(Sense::click_and_drag()),
            );
            if name.dragged() {
                name.dnd_set_drag_payload(Moved(place, e.id));
            }
            if name.clicked() {
                closed = !closed;
                ui.data_mut(|m| m.insert_temp(shut, closed));
            }
            name.on_hover_cursor(CursorIcon::Grab).on_hover_text(format!("{}\nClick to fold, drag to reorder", sp.help));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon(ui, t, ph::X, "Remove", false).clicked() {
                    s.history.edit("Remove effect", |p| p.remove_effect(place, e.id));
                }
                ui.menu_button(egui::RichText::new(ph::DOTS_THREE).color(t.dim), |ui| more(ui, s, place, e, sp));
                let mut m = e.mix * 100.0;
                if ui
                    .add(egui::DragValue::new(&mut m).range(0.0..=100.0).speed(0.5).suffix(" %").max_decimals(0))
                    .on_hover_text("Mix: how much of the effect is heard")
                    .accessible_name(format!("Mix of {}", sp.name))
                    .changed()
                {
                    s.live(held(ui), "Effect mix", |p| with(p, place, e.id, |e| e.mix = m / 100.0));
                }
            });
        });
        if closed {
            return;
        }
        if let Rack::Track(tr) = place
            && ["compressor", "limiter", "gate", "multiband", "deess", "denoise"].contains(&sp.kind)
        {
            let cut = s.reduction(tr, slot);
            let (r, q) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
            ui.painter().rect_filled(r, 2, t.deep);
            let w = (cut / 24.0).clamp(0.0, 1.0) * r.width();
            ui.painter().rect_filled(Rect::from_min_max(pos2(r.right() - w, r.top()), r.max), 2, t.accent);
            q.on_hover_text(format!("Turned down by {cut:.1} dB"));
        }
        if sp.kind.starts_with("clap:") && s.crashed.iter().any(|n| n == sp.name) {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("It stopped working.").color(t.bad));
                if ui.button("Start again").clicked() {
                    s.restart_plugin(sp);
                }
            });
        }
        match sp.kind {
            "eq" => eq(ui, s, t, place, e, sp),
            "compressor" => {
                curve(ui, t, e, sp);
                side(ui, s, place, e);
                knobs(ui, s, t, place, e, sp, |_| true);
            }
            "gate" => {
                side(ui, s, place, e);
                knobs(ui, s, t, place, e, sp, |_| true);
            }
            "filter" => {
                filter_view(ui, t, e, sp);
                knobs(ui, s, t, place, e, sp, |_| true);
            }
            "convolve" => {
                ui.horizontal(|ui| {
                    if ui
                        .button("Load a recording…")
                        .on_hover_text("An impulse response: a recording of a clap or a sweep in a real place, as a sound file")
                        .clicked()
                    {
                        let id = e.id;
                        s.pick(move |d| {
                            d.set_title("Echo of a space")
                                .add_filter("Sound", foley_media::AUDIO)
                                .pick_file()
                                .map(|p| crate::session::Picked::Echo(place, id, p))
                        });
                    }
                    if let Some(f) = &e.file {
                        ui.label(egui::RichText::new(f.file_stem().unwrap_or_default().to_string_lossy()).color(t.dim).size(11.0));
                    }
                });
                knobs(ui, s, t, place, e, sp, |_| true);
            }
            _ if sp.params.len() > MANY => many(ui, s, t, place, e, sp),
            _ if sp.kind.starts_with("clap:") => foreign(ui, s, t, place, e, sp, |_| true),
            _ => knobs(ui, s, t, place, e, sp, |_| true),
        }
    });
    ui.add_space(3.0);
}

/// Settings of a plugin, one per row. Their names are long, and nobody can
/// guess what a switch does from its value.
fn foreign(ui: &mut Ui, s: &mut Session, t: &Theme, place: Rack, e: &Effect, sp: &'static Spec, show: impl Fn(&str) -> bool) {
    let widgets = &mut ui.visuals_mut().widgets;
    for w in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active] {
        // Boxes and sliders in the colour of the card would be invisible.
        w.bg_fill = t.deep;
    }
    for q in sp.params.iter().filter(|q| show(q.id)) {
        let v = value(e, sp, q.id);
        let now = v.round() as usize;
        ui.horizontal(|ui| {
            let w = ui.available_width();
            ui.allocate_ui_with_layout(vec2(w * 0.46, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_width(w * 0.46);
                ui.add(egui::Label::new(egui::RichText::new(q.name).color(t.dim).size(11.5)).truncate().selectable(false));
            });
            if q.choices.is_empty() {
                let mut x = v;
                ui.spacing_mut().slider_width = (ui.available_width() - 66.0).max(30.0);
                let q2 = ui.add(egui::Slider::new(&mut x, q.min..=q.max).max_decimals(2)).on_hover_text("Double-click to reset");
                if q2.double_clicked() {
                    set(s, false, place, e.id, &[(q.id, q.default)]);
                } else if q2.changed() {
                    set(s, held(ui), place, e.id, &[(q.id, x)]);
                }
            } else if q.choices.len() == 2 && q.choices[0].eq_ignore_ascii_case("off") {
                let mut on = now > 0;
                if ui.checkbox(&mut on, "").accessible_name(q.name).changed() {
                    set(s, false, place, e.id, &[(q.id, on as u8 as f32)]);
                }
            } else {
                egui::ComboBox::from_id_salt((e.id, q.id))
                    .selected_text(q.choices.get(now).copied().unwrap_or("?"))
                    .width(ui.available_width() - 8.0)
                    .truncate()
                    .show_ui(ui, |ui| {
                        for (i, c) in q.choices.iter().enumerate() {
                            if ui.selectable_label(i == now, *c).clicked() {
                                set(s, false, place, e.id, &[(q.id, i as f32)]);
                            }
                        }
                    })
                    .response
                    .accessible_name(q.name);
            }
        });
    }
}

/// More settings than this get a search field.
const MANY: usize = 18;

/// Plugins can have hundreds of settings. Those that were changed come first.
fn many(ui: &mut Ui, s: &mut Session, t: &Theme, place: Rack, e: &Effect, sp: &'static Spec) {
    let key = ui.scope_id().with("find");
    let (mut find, mut all) = ui.data(|m| m.get_temp::<(String, bool)>(key)).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut find).hint_text("Find a setting").desired_width(ui.available_width() - 90.0))
            .accessible_name("Find a setting");
        ui.toggle_value(&mut all, format!("All {}", sp.params.len()));
    });
    let words = find.to_lowercase();
    let mut left = if all { usize::MAX } else { MANY };
    let mut list: Vec<&str> = vec![];
    for changed in [true, false] {
        for q in sp.params.iter().filter(|q| e.params.contains_key(q.id) == changed && q.name.to_lowercase().contains(&words)) {
            if left > 0 {
                left -= 1;
                list.push(q.id);
            }
        }
    }
    foreign(ui, s, t, place, e, sp, |id| list.contains(&id));
    ui.data_mut(|m| m.insert_temp(key, (find, all)));
}

fn more(ui: &mut Ui, s: &mut Session, place: Rack, e: &Effect, sp: &'static Spec) {
    ui.set_min_width(180.0);
    if !sp.presets.is_empty() {
        ui.label(egui::RichText::new("Presets").small());
        for (name, set) in sp.presets {
            if ui.button(*name).clicked() {
                s.history
                    .edit("Effect preset", |p| with(p, place, e.id, |e| e.params = set.iter().map(|(k, v)| (k.to_string(), *v)).collect()));
                ui.close();
            }
        }
        ui.separator();
    }
    if ui.button("Reset").clicked() {
        s.history.edit("Reset effect", |p| with(p, place, e.id, |e| e.params.clear()));
        ui.close();
    }
    // Two settings to switch between while listening.
    let key = egui::Id::unique(("ab", e.id));
    let other = ui.data(|m| m.get_temp::<std::collections::BTreeMap<String, f32>>(key));
    if ui.button(if other.is_some() { "Swap A and B" } else { "Keep this as A, continue as B" }).clicked() {
        ui.data_mut(|m| m.insert_temp(key, e.params.clone()));
        if let Some(o) = other {
            s.history.edit("Swap A and B", |p| with(p, place, e.id, |e| e.params = o));
        }
        ui.close();
    }
    if let Rack::Track(tr) = place {
        ui.menu_button("Automate", |ui| {
            egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                for q in &sp.params {
                    if ui.button(q.name).clicked() {
                        add_lane(s, tr, Target::Effect { effect: e.id, param: q.id.into() });
                        ui.close();
                    }
                }
            });
        });
    }
    if ui.button("Duplicate").clicked() {
        s.history.edit("Duplicate effect", |p| p.paste_effects(place, std::slice::from_ref(e)));
        ui.close();
    }
}

fn knobs(ui: &mut Ui, s: &mut Session, t: &Theme, place: Rack, e: &Effect, sp: &'static Spec, show: impl Fn(&str) -> bool) {
    // Lists of named settings read better as menus than as knobs.
    ui.horizontal_wrapped(|ui| {
        for q in sp.params.iter().filter(|q| !q.choices.is_empty() && show(q.id)) {
            let now = value(e, sp, q.id).round() as usize;
            egui::ComboBox::from_id_salt((e.id, q.id))
                .selected_text(q.choices.get(now).copied().unwrap_or("?"))
                .width(96.0)
                .show_ui(ui, |ui| {
                    for (i, c) in q.choices.iter().enumerate() {
                        if ui.selectable_label(i == now, *c).clicked() {
                            set(s, false, place, e.id, &[(q.id, i as f32)]);
                        }
                    }
                })
                .response
                .on_hover_text(q.name)
                .accessible_name(q.name);
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
        for q in sp.params.iter().filter(|q| q.choices.is_empty() && show(q.id)) {
            let mut v = value(e, sp, q.id);
            let driven = match place {
                Rack::Track(tr) => s.project().track(tr).is_some_and(|t| {
                    t.lane(&Target::Effect { effect: e.id, param: q.id.into() }).is_some_and(|l| l.on && !l.curve.is_empty())
                }),
                Rack::Clip(_) => false,
            };
            if knob(ui, t, q, &mut v, driven).changed() {
                set(s, held(ui), place, e.id, &[(q.id, v)]);
            }
        }
    });
}

fn side(ui: &mut Ui, s: &mut Session, place: Rack, e: &Effect) {
    let Rack::Track(me) = place else { return };
    let p = s.project().clone();
    ui.horizontal(|ui| {
        ui.label("Listens to");
        let name = e.side.and_then(|i| p.track(i)).map_or("its own sound", |t| t.name.as_str());
        let list = egui::ComboBox::from_id_salt((e.id, "side")).selected_text(name).show_ui(ui, |ui| {
            let mut pick = |to: Option<Id>| s.history.edit("Side-chain", |p| with(p, place, e.id, |e| e.side = to));
            if ui.selectable_label(e.side.is_none(), "its own sound").clicked() {
                pick(None);
            }
            for o in p.tracks.iter().filter(|o| o.id != me && !p.would_loop(me, o.id)) {
                if ui.selectable_label(e.side == Some(o.id), &o.name).clicked() {
                    pick(Some(o.id));
                }
            }
        });
        list.response.accessible_name("Listens to");
    });
}

fn hz_x(r: Rect, hz: f32) -> f32 {
    r.left() + (hz / Spectrum::LOW).ln() / (Spectrum::HIGH / Spectrum::LOW).ln() * r.width()
}
fn x_hz(r: Rect, x: f32) -> f32 {
    Spectrum::LOW * (Spectrum::HIGH / Spectrum::LOW).powf(((x - r.left()) / r.width()).clamp(0.0, 1.0))
}

fn hz_grid(ui: &Ui, t: &Theme, r: Rect) {
    let pt = ui.painter();
    pt.rect_filled(r, 5, t.deep);
    for (hz, name) in [(50.0, ""), (100.0, "100"), (200.0, ""), (500.0, ""), (1000.0, "1k"), (2000.0, ""), (5000.0, ""), (10000.0, "10k")] {
        pt.vline(hz_x(r, hz), r.y_range(), Stroke::new(1.0, t.line.gamma_multiply(if name.is_empty() { 0.5 } else { 1.0 })));
        pt.text(pos2(hz_x(r, hz) + 3.0, r.bottom() - 7.0), Align2::LEFT_CENTER, name, mono(9.0), t.dim);
    }
}

fn eq(ui: &mut Ui, s: &mut Session, t: &Theme, place: Rack, e: &Effect, sp: &'static Spec) {
    let (r, q) = ui.allocate_exact_size(vec2(ui.available_width(), 138.0), Sense::click_and_drag());
    hz_grid(ui, t, r);
    let pt = ui.painter().with_clip_rect(r);
    let y = |db: f32| r.center().y - db / 24.0 * (r.height() * 0.5 - 6.0);
    for d in [-12.0, 0.0, 12.0] {
        pt.hline(r.x_range(), y(d), Stroke::new(1.0, t.line));
    }
    // What the mix sounds like right now, behind the curve.
    let bars = &s.spectrum.bars;
    let line: Vec<Pos2> = bars
        .iter()
        .enumerate()
        .map(|(i, v)| {
            pos2(r.left() + (i as f32 + 0.5) / bars.len() as f32 * r.width(), r.bottom() - ((v + 90.0) / 90.0).clamp(0.0, 1.0) * r.height())
        })
        .collect();
    pt.add(Shape::line(line, Stroke::new(1.0, t.tones[2].gamma_multiply(0.5))));
    let v = |id: &str| value(e, sp, id);
    let n = r.width() as usize / 2;
    let line: Vec<Pos2> =
        (0..=n).map(|i| r.left() + i as f32 * 2.0).map(|x| pos2(x, y(eq_curve(v, x_hz(r, x), 48000.0).clamp(-30.0, 30.0)))).collect();
    pt.add(Shape::line(line, Stroke::new(2.0, t.accent)));

    let chosen = ui.scope_id().with("band");
    let mut band = ui.data(|m| m.get_temp::<usize>(chosen)).unwrap_or(2);
    let on = |i: usize| v(EQ_IDS[i * 4]) >= 0.5;
    let spot = |i: usize| {
        let kind = EQ_KINDS[(v(EQ_IDS[i * 4]) as usize).min(6)];
        let flat = matches!(kind, Kind::HighPass | Kind::LowPass | Kind::Notch);
        pos2(hz_x(r, v(EQ_IDS[i * 4 + 1])), y(if flat { 0.0 } else { v(EQ_IDS[i * 4 + 2]) }))
    };
    let near = |pos: Pos2| {
        (0..8).filter(|i| on(*i)).map(|i| (i, spot(i).distance(pos))).min_by(|a, b| a.1.total_cmp(&b.1)).filter(|x| x.1 < 16.0).map(|x| x.0)
    };
    if q.drag_started() || q.clicked() {
        let at = ui.input(|i| i.pointer.press_origin()).or(q.interact_pointer_pos()).unwrap_or_default();
        if let Some(b) = near(at) {
            band = b;
            ui.data_mut(|m| m.insert_temp(chosen, b));
        }
        ui.data_mut(|m| m.insert_temp(chosen.with("held"), near(at).is_some()));
    }
    if q.dragged()
        && ui.data(|m| m.get_temp::<bool>(chosen.with("held"))).unwrap_or(false)
        && let Some(pos) = q.interact_pointer_pos()
    {
        let db = ((r.center().y - pos.y) / (r.height() * 0.5 - 6.0) * 24.0).clamp(-24.0, 24.0);
        set(s, true, place, e.id, &[(EQ_IDS[band * 4 + 1], x_hz(r, pos.x)), (EQ_IDS[band * 4 + 2], (db * 10.0).round() / 10.0)]);
    }
    if q.double_clicked()
        && let Some(pos) = q.interact_pointer_pos()
    {
        match near(pos) {
            // On a point: flat again. Elsewhere: a new point.
            Some(b) => set(s, false, place, e.id, &[(EQ_IDS[b * 4 + 2], 0.0)]),
            None => {
                if let Some(b) = (0..8).find(|i| !on(*i)).or((0..8).find(|i| v(EQ_IDS[i * 4 + 2]).abs() < 0.05)) {
                    let db = ((r.center().y - pos.y) / (r.height() * 0.5 - 6.0) * 24.0).clamp(-24.0, 24.0);
                    set(s, false, place, e.id, &[(EQ_IDS[b * 4], 1.0), (EQ_IDS[b * 4 + 1], x_hz(r, pos.x)), (EQ_IDS[b * 4 + 2], db)]);
                    ui.data_mut(|m| m.insert_temp(chosen, b));
                }
            }
        }
    }
    if q.hovered() {
        let wheel = ui.input(|i| i.smooth_scroll_delta().y);
        if wheel != 0.0 && ui.input(|i| i.modifiers.command || i.modifiers.alt) {
            set(s, false, place, e.id, &[(EQ_IDS[band * 4 + 3], (v(EQ_IDS[band * 4 + 3]) * (wheel / 200.0).exp2()).clamp(0.1, 18.0))]);
        }
    }
    for i in (0..8).filter(|i| on(*i)) {
        let c = spot(i);
        pt.circle(c, if i == band { 7.5 } else { 6.0 }, if i == band { t.accent } else { t.raised }, Stroke::new(1.5, t.accent));
        pt.text(c, Align2::CENTER_CENTER, format!("{}", i + 1), medium(9.0), if i == band { t.on_accent } else { t.text });
    }
    q.on_hover_text_at_pointer("Drag a point. Double-click to add one or to flatten it.");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for i in 0..8 {
            let q =
                widgets::letter(ui, t, &format!("{}", i + 1), &format!("Band {}", i + 1), i == band, if on(i) { t.accent } else { t.dim });
            if q.clicked() {
                ui.data_mut(|m| m.insert_temp(chosen, i));
                band = i;
            }
        }
        let kinds = &sp.params[band * 4];
        let now = v(kinds.id).round() as usize;
        let list = egui::ComboBox::from_id_salt((e.id, "kind")).width(88.0).selected_text(kinds.choices[now.min(6)]).show_ui(ui, |ui| {
            for (i, c) in kinds.choices.iter().enumerate() {
                if ui.selectable_label(i == now, *c).clicked() {
                    set(s, false, place, e.id, &[(kinds.id, i as f32)]);
                }
            }
        });
        list.response.accessible_name("Band type");
    });
    let ids = [EQ_IDS[band * 4 + 1], EQ_IDS[band * 4 + 2], EQ_IDS[band * 4 + 3], "out"];
    knobs(ui, s, t, place, e, sp, |id| ids.contains(&id));
}

fn filter_view(ui: &mut Ui, t: &Theme, e: &Effect, sp: &Spec) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 70.0), Sense::hover());
    hz_grid(ui, t, r);
    let kind = [Kind::LowPass, Kind::HighPass, Kind::BandPass, Kind::Notch][(value(e, sp, "type") as usize).min(3)];
    let stages = [1, 2, 4][(value(e, sp, "slope") as usize).min(2)];
    let res = value(e, sp, "res");
    let c: Vec<Coef> = (0..stages)
        .map(|i| {
            let n = stages as f32 * 2.0;
            let q = 1.0 / (2.0 * ((2.0 * i as f32 + 1.0) * std::f32::consts::PI / (2.0 * n)).cos());
            let q = if matches!(kind, Kind::BandPass | Kind::Notch) {
                res
            } else if i + 1 == stages {
                q * res
            } else {
                q
            };
            Coef::new(kind, value(e, sp, "cutoff"), q, 0.0, 48000.0)
        })
        .collect();
    let y = |db: f32| r.top() + 18.0 - db / 48.0 * r.height();
    let line: Vec<Pos2> = (0..=r.width() as usize / 2)
        .map(|i| r.left() + i as f32 * 2.0)
        .map(|x| pos2(x, y(foley_dsp::db(c.iter().map(|c| c.level(x_hz(r, x), 48000.0)).product::<f32>())).clamp(r.top(), r.bottom())))
        .collect();
    ui.painter().with_clip_rect(r).add(Shape::line(line, Stroke::new(2.0, t.accent)));
}

/// Level in against level out.
fn curve(ui: &mut Ui, t: &Theme, e: &Effect, sp: &Spec) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 86.0), Sense::hover());
    let pt = ui.painter().with_clip_rect(r);
    pt.rect(r, 5, t.deep, Stroke::NONE, StrokeKind::Inside);
    let at = |i: f32, o: f32| pos2(r.left() + (i + 60.0) / 60.0 * r.width(), r.bottom() - (o + 60.0) / 60.0 * r.height());
    pt.line_segment([at(-60.0, -60.0), at(0.0, 0.0)], Stroke::new(1.0, t.line));
    let (th, ra, kn, mk) = (value(e, sp, "threshold"), value(e, sp, "ratio"), value(e, sp, "knee"), value(e, sp, "makeup"));
    pt.vline(at(th, 0.0).x, r.y_range(), Stroke::new(1.0, t.line));
    let line: Vec<Pos2> = (0..=60).map(|i| i as f32 - 60.0).map(|x| at(x, x - compress(x, th, ra, kn) + mk)).collect();
    pt.add(Shape::line(line, Stroke::new(2.0, t.accent)));
    pt.text(r.left_top() + vec2(6.0, 9.0), Align2::LEFT_CENTER, "out", body(9.5), t.dim);
    pt.text(r.right_bottom() - vec2(6.0, 8.0), Align2::RIGHT_CENTER, "in", body(9.5), t.dim);
    let _ = Color32::TRANSPARENT;
}
