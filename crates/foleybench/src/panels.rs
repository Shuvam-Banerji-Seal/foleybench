//! The panels beside the timeline: sounds on the left, details on the right,
//! and the mixer below.

use crate::{
    actions::Action,
    effects,
    session::{Picked, Place, Session},
    settings::Clock,
    theme::{Theme, body, medium, mix, mono, semibold},
    timeline::{Paths, clock_text, item},
    widgets::{self, db_field, fit_text, held, icon, section},
};
use egui::{Align2, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use egui_phosphor::regular as ph;
use foley_core::{edit::Rack, *};
use foley_dsp::synth::{self, Recipe, Sound};
use foley_media::{Pcm, Source};
use std::{path::PathBuf, sync::Arc};

#[derive(Copy, Clone, PartialEq)]
pub enum Tab {
    Sounds,
    Media,
    Make,
}

pub struct Left {
    pub tab: Tab,
    pub recipe: Recipe,
    made: Option<(Recipe, synth::Stereo)>,
    turn: u32,
    picked: Option<PathBuf>,
}

impl Default for Left {
    fn default() -> Self {
        Left { tab: Tab::Make, recipe: Sound::Whoosh.recipe(), made: None, turn: 0, picked: None }
    }
}

pub fn left(ui: &mut Ui, s: &mut Session, t: &Theme, l: &mut Left) {
    ui.horizontal(|ui| {
        for (tab, name) in [(Tab::Sounds, "Sounds"), (Tab::Media, "Media"), (Tab::Make, "Make")] {
            let on = l.tab == tab;
            let text = RichText::new(name).font(semibold(13.0)).color(if on { t.text } else { t.dim });
            let q = ui.add(egui::Button::new(text).frame(false));
            if on {
                ui.painter().hline(q.rect.shrink2(vec2(7.0, 0.0)).x_range(), q.rect.bottom() + 1.0, Stroke::new(2.0, t.accent));
            }
            if q.clicked() {
                l.tab = tab;
            }
        }
    });
    ui.add_space(6.0);
    match l.tab {
        Tab::Sounds => sounds(ui, s, t, l),
        Tab::Media => media(ui, s, t, l),
        Tab::Make => make(ui, s, t, l),
    }
}

fn length(secs: f32) -> String {
    if secs < 10.0 { format!("{secs:.2}") } else { format!("{}:{:02}", secs as u32 / 60, secs as u32 % 60) }
}

/// One sound in a list. Click to hear it, drag it out, double-click to use it.
fn sound_row(
    ui: &mut Ui,
    s: &mut Session,
    t: &Theme,
    l: &mut Left,
    path: &PathBuf,
    (name, right): (&str, &str),
    bad: bool,
) -> egui::Response {
    let (r, q) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::click_and_drag());
    q.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Sound {name}")));
    let playing = s.auditioning() == Some(path.as_path());
    let fill = if l.picked.as_ref() == Some(path) {
        mix(t.base, t.accent, 0.22)
    } else if q.hovered() {
        t.hover
    } else {
        t.base
    };
    let pt = ui.painter();
    pt.rect_filled(r, 4, fill);
    let glyph = if bad {
        ph::WARNING
    } else if playing {
        ph::STOP
    } else {
        ph::PLAY
    };
    pt.text(
        r.left_center() + vec2(11.0, 0.0),
        Align2::CENTER_CENTER,
        glyph,
        body(13.0),
        if bad {
            t.bad
        } else if playing {
            t.accent
        } else {
            t.dim
        },
    );
    let w = pt.text(r.right_center() - vec2(6.0, 0.0), Align2::RIGHT_CENTER, right, mono(10.5), t.dim).width();
    let room = r.width() - 34.0 - w;
    pt.text(r.left_center() + vec2(23.0, 0.0), Align2::LEFT_CENTER, fit_text(ui, name, body(12.0), room), body(12.0), t.text);
    if q.drag_started() {
        s.pool.request(path);
        q.dnd_set_drag_payload(Paths(vec![path.clone()]));
    }
    if q.dragged() {
        q.dnd_set_drag_payload(Paths(vec![path.clone()]));
    }
    if q.double_clicked() {
        s.stop_audition();
        s.import(vec![path.clone()], Place::Track { track: s.track, at: s.cursor, peak: s.settings.snap_peak });
    } else if q.clicked() {
        l.picked = Some(path.clone());
        s.audition(path);
    }
    q
}

fn sounds(ui: &mut Ui, s: &mut Session, t: &Theme, l: &mut Left) {
    if s.settings.folders.is_empty() {
        ui.add_space(20.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(ph::FOLDER_OPEN).size(34.0).color(t.dim));
            ui.label(RichText::new("Your sound collection").font(semibold(14.0)));
            ui.label(RichText::new("Add folders of sound effects to search, hear and drag them from here.").color(t.dim));
            ui.add_space(6.0);
            if ui.button("Add a folder…").clicked() {
                s.pick(|d| d.set_title("Add sound folder").pick_folder().map(Picked::Folder));
            }
        });
        return;
    }
    ui.horizontal(|ui| {
        let w = ui.available_width() - 34.0;
        ui.add(egui::TextEdit::singleline(&mut s.library.query).hint_text("Search: whoosh <2s bright").desired_width(w))
            .accessible_name("Search sounds");
        ui.menu_button(ph::FOLDER, |ui| {
            if ui.button("Add a folder…").clicked() {
                s.pick(|d| d.set_title("Add sound folder").pick_folder().map(Picked::Folder));
                ui.close();
            }
            if ui.button("Look for new files").clicked() {
                let f = s.settings.folders.clone();
                s.library.scan(&f);
                ui.close();
            }
            ui.separator();
            for f in s.settings.folders.clone() {
                ui.horizontal(|ui| {
                    if icon(ui, t, ph::X, "Take this folder out of the list", false).clicked() {
                        s.settings.folders.retain(|x| *x != f);
                        s.settings.save();
                        let f = s.settings.folders.clone();
                        s.library.scan(&f);
                    }
                    ui.label(f.display().to_string());
                });
            }
        });
    });
    let (n, all) = (s.library.shown.len(), s.library.entries.len());
    let state = if s.library.scanning && s.library.learned < all {
        format!("  ·  listened to {} of {all}", s.library.learned)
    } else {
        String::new()
    };
    ui.label(RichText::new(format!("{n} sounds{state}")).size(11.0).color(t.dim));
    egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, 23.0, n, |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for i in range {
            let Some(e) = s.library.shown.get(i).and_then(|i| s.library.entries.get(*i)) else { continue };
            let (path, name, secs) = (e.path.clone(), e.name.clone(), e.facts.map(|f| length(f.secs)).unwrap_or_default());
            let liked = s.settings.liked.contains(&path);
            let text = if liked { format!("{} {secs}", ph::STAR) } else { secs };
            let q = sound_row(ui, s, t, l, &path, (&name, &text), false);
            q.context_menu(|ui| {
                if ui.button("Add at the playhead").clicked() {
                    s.import(vec![path.clone()], Place::Track { track: s.track, at: s.cursor, peak: s.settings.snap_peak });
                    ui.close();
                }
                if ui.button("Swap into the selected clips").clicked() {
                    s.import(vec![path.clone()], Place::Swap(s.sel.clone()));
                    ui.close();
                }
                if ui.button(if liked { "Remove from favourites" } else { "Add to favourites" }).clicked() {
                    if !s.settings.liked.remove(&path) {
                        s.settings.liked.insert(path.clone());
                    }
                    s.settings.save();
                    ui.close();
                }
            });
        }
    });
}

fn media(ui: &mut Ui, s: &mut Session, t: &Theme, l: &mut Left) {
    let p = s.project().clone();
    ui.horizontal(|ui| {
        if ui.button(format!("{} Import", ph::PLUS)).clicked() {
            s.run(Action::Import);
        }
        let spare: Vec<Id> = p.media.keys().copied().filter(|m| !p.clips().any(|(_, c)| c.media == *m)).collect();
        if ui.add_enabled(!spare.is_empty(), egui::Button::new("Remove unused")).clicked() {
            s.history.edit("Remove unused media", |p| p.media.retain(|k, _| !spare.contains(k)));
        }
    });
    if !s.missing.is_empty() {
        egui::Frame::new().fill(mix(t.base, t.bad, 0.18)).corner_radius(6).inner_margin(8).show(ui, |ui| {
            ui.label(RichText::new(format!("{} files are missing", s.missing.len())).font(medium(12.5)));
            if ui.button("Look in a folder…").clicked() {
                s.pick(|d| d.set_title("Look for the missing files in").pick_folder().map(Picked::Relink));
            }
        });
    }
    if p.media.is_empty() {
        ui.add_space(10.0);
        ui.label(RichText::new("Files you use in this project are listed here.").color(t.dim));
    }
    if s.waiting() > 0 {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(format!("Loading {} files", s.waiting()));
        });
    }
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for m in p.media.values() {
            let bad = s.pool.error(&m.path).is_some();
            let q = sound_row(ui, s, t, l, &m.path, (&m.name, &length(m.len.secs() as f32)), bad);
            let used = p.clips().filter(|(_, c)| p.media.get(&c.media).is_some_and(|x| x.path == m.path)).count();
            let why = s.pool.error(&m.path).map(|e| format!("\n{e}")).unwrap_or_default();
            let ch = match m.channels {
                1 => "mono".into(),
                2 => "stereo".into(),
                n => format!("{n} channels"),
            };
            let credit = if m.credit.is_empty() { String::new() } else { format!("\n{}", m.credit) };
            q.on_hover_text(format!("{}\n{:.1} kHz, {ch}, used {used} times{credit}{why}", m.path.display(), m.rate as f32 / 1000.0));
        }
    });
}

const MADE: &str = "/made here";

fn make(ui: &mut Ui, s: &mut Session, t: &Theme, l: &mut Left) {
    let before = l.recipe;
    let mut again = false;
    // The controls and the button stay in view; only the list of sounds scrolls.
    let sliders = if matches!(l.recipe.kind.group(), "Movement") || l.recipe.kind == Sound::Shimmer { 6.0 } else { 4.0 };
    let below = sliders * 29.0 + 168.0;
    egui::ScrollArea::vertical().auto_shrink([false, true]).max_height((ui.available_height() - below).max(90.0)).show(ui, |ui| {
        ui.label(RichText::new("Create a sound from nothing. Free to use anywhere.").color(t.dim));
        let mut groups: Vec<&str> = vec![];
        Sound::ALL.iter().for_each(|k| {
            if !groups.contains(&k.group()) {
                groups.push(k.group())
            }
        });
        for g in groups {
            section(ui, t, g);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                for k in Sound::ALL.iter().filter(|k| k.group() == g) {
                    let on = l.recipe.kind == *k;
                    let text = RichText::new(k.name()).color(if on { t.on_accent } else { t.text });
                    if ui.add(egui::Button::new(text).fill(if on { t.accent } else { t.raised })).clicked() {
                        l.recipe = k.recipe();
                        again = true;
                    }
                }
            });
        }
    });
    ui.scope(|ui| {
        section(ui, t, "Shape");
        let r = &mut l.recipe;
        let mut row = |ui: &mut Ui, name: &str, hint: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, log: bool| {
            ui.horizontal(|ui| {
                widgets::name(ui, t, name, 76.0).on_hover_text(hint);
                let w = ui.available_width() - 62.0;
                ui.spacing_mut().slider_width = w.max(60.0);
                let secs = log;
                let q = ui.name_inputs(name, |ui| {
                    ui.add(
                        egui::Slider::new(v, range)
                            .logarithmic(log)
                            .custom_formatter(move |v, _| if secs { format!("{v:.2} s") } else { format!("{:.0} %", v * 100.0) }),
                    )
                });
                again |= q.drag_stopped() || (q.changed() && !q.dragged());
            });
        };
        row(ui, "Length", "How long it lasts", &mut r.secs, 0.01..=12.0, true);
        row(ui, "Pitch", "Low and heavy to high and light", &mut r.pitch, 0.0..=1.0, false);
        row(ui, "Brightness", "Dull to sharp", &mut r.bright, 0.0..=1.0, false);
        if matches!(r.kind.group(), "Movement") || r.kind == Sound::Shimmer {
            row(ui, "Loudest at", "Where the loudest moment falls", &mut r.peak, 0.02..=0.98, false);
            row(ui, "Left to right", "How far it travels", &mut r.sweep, 0.0..=1.0, false);
        }
        row(ui, "Room", "How much space it is in", &mut r.space, 0.0..=1.0, false);
        ui.add_space(4.0);
        preview(ui, s, t, l);
        ui.horizontal(|ui| {
            if ui.button(format!("{} Hear", ph::PLAY)).clicked() {
                again = true;
            }
            if ui.button(format!("{} Another", ph::DICE_FIVE)).on_hover_text("The same idea with other random details").clicked() {
                l.recipe.seed += 1;
                again = true;
            }
            if let Some((a, b)) = s.range
                && ui
                    .button("Fit selection")
                    .on_hover_text("Lasts as long as the selected range, loudest at the first marker or cut inside it")
                    .clicked()
            {
                let len = (b - a).secs() as f32;
                let cut = s
                    .video
                    .as_ref()
                    .zip(s.project().video.as_ref())
                    .and_then(|(v, x)| v.cuts.iter().map(|c| x.start + x.fps.at(*c as i64)).find(|t| *t > a && *t < b));
                let mark = s.project().markers.iter().map(|m| m.t).find(|t| *t > a && *t < b).or(cut);
                l.recipe.secs = len.clamp(0.01, 12.0);
                if let Some(m) = mark {
                    l.recipe.peak = ((m - a).secs() as f32 / len).clamp(0.02, 0.98);
                }
                again = true;
            }
        });
        ui.add_space(4.0);
        let wide = vec2(ui.available_width(), 30.0);
        let text = RichText::new(format!("{} Put on the timeline", ph::ARROW_LINE_RIGHT)).font(semibold(12.5)).color(t.on_accent);
        if ui.add_sized(wide, egui::Button::new(text).fill(t.accent)).clicked() {
            let (a, b) = made(l).clone();
            s.stop_audition();
            let at = s.range.map_or(s.cursor, |r| r.0);
            let place = Place::Track { track: s.track, at, peak: s.settings.snap_peak && s.range.is_none() };
            s.keep_sound(l.recipe.kind.name(), a, b, place);
            // The next one should not be a copy.
            l.recipe.seed += 1;
        }
    });
    if again || (l.recipe.kind != before.kind) {
        let (a, b) = made(l).clone();
        l.turn += 1;
        let path = PathBuf::from(format!("{MADE} {}", l.turn));
        s.stop_audition();
        s.pool.put(&path, Arc::new(Source::new(Pcm { rate: crate::session::RATE, l: a, r: Some(b) }, crate::session::RATE, 2)));
        s.audition(&path);
    }
}

fn made(l: &mut Left) -> &synth::Stereo {
    if l.made.as_ref().is_none_or(|m| m.0 != l.recipe) {
        l.made = Some((l.recipe, synth::make(&l.recipe, crate::session::RATE)));
    }
    &l.made.get_or_insert_with(|| (l.recipe, Default::default())).1
}

fn preview(ui: &mut Ui, _s: &Session, t: &Theme, l: &mut Left) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::hover());
    ui.painter().rect_filled(r, 5, t.deep);
    // While a slider moves, the old picture stays until it is let go.
    if !held(ui) {
        made(l);
    }
    let Some((_, (a, _))) = &l.made else { return };
    let n = r.width() as usize;
    let step = (a.len() / n.max(1)).max(1);
    for x in 0..n {
        let part = &a[(x * a.len() / n).min(a.len())..(x * a.len() / n + step).min(a.len())];
        let m = part.iter().fold(0f32, |m, v| m.max(v.abs()));
        let x = r.left() + x as f32;
        ui.painter().vline(x, r.center().y - m * 25.0 - 0.5..=r.center().y + m * 25.0 + 0.5, Stroke::new(1.0, t.accent));
    }
}

// ---- Details ----------------------------------------------------------------

fn time_field(ui: &mut Ui, p: &Project, clock: Clock, v: &mut Time) -> egui::Response {
    let mut secs = v.secs();
    let clock = if clock == Clock::Beats { Clock::Timecode } else { clock };
    let (fps, rate) = (p.fps, p.rate);
    let q = ui.add(
        egui::DragValue::new(&mut secs)
            .speed(fps.frame().secs() * 0.25)
            .custom_formatter(|v, _| clock_text(p, clock, Time::from_secs(v)))
            .custom_parser(move |x| match clock {
                Clock::Samples => x.trim().parse().ok().map(|n| Time::from_samples(n, rate).secs()),
                Clock::Seconds => x.trim().trim_end_matches('s').trim().parse().ok(),
                _ => fps.parse(x).map(|t| t.secs()),
            })
            .update_while_editing(false),
    );
    if q.changed() {
        *v = Time::from_secs(secs);
    }
    q
}

fn field(ui: &mut Ui, t: &Theme, name: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        widgets::name(ui, t, name, 78.0);
        ui.name_inputs(name, add);
    });
}

pub fn right(ui: &mut Ui, s: &mut Session, t: &Theme) {
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.set_width(ui.available_width() - 4.0);
        let place = s.rack();
        ui.horizontal(|ui| {
            let clip = s.sel.first().copied();
            let on_clip = matches!(place, Rack::Clip(_));
            for (n, on, usable) in [
                ("Clip", on_clip, clip.is_some()),
                ("Track", !on_clip && s.track != MASTER, true),
                ("Master", !on_clip && s.track == MASTER, true),
            ] {
                let text = RichText::new(n).font(semibold(13.0)).color(if on { t.text } else { t.dim });
                let q = ui.add_enabled(usable, egui::Button::new(text).frame(false));
                if on {
                    ui.painter().hline(q.rect.shrink2(vec2(7.0, 0.0)).x_range(), q.rect.bottom() + 1.0, Stroke::new(2.0, t.accent));
                }
                if q.clicked() {
                    match n {
                        "Clip" => s.view.rack_of_track = false,
                        "Track" => {
                            s.view.rack_of_track = true;
                            if s.track == MASTER {
                                s.track = s.project().tracks.first().map_or(MASTER, |t| t.id);
                            }
                        }
                        _ => {
                            s.view.rack_of_track = true;
                            s.track = MASTER;
                        }
                    }
                }
            }
        });
        ui.add_space(6.0);
        match place {
            Rack::Clip(c) => clip(ui, s, t, c),
            Rack::Track(MASTER) => master(ui, s, t),
            Rack::Track(id) => track(ui, s, t, id),
        }
        ui.add_space(8.0);
        effects::rack(ui, s, t, place);
        ui.add_space(40.0);
    });
}

fn clip(ui: &mut Ui, s: &mut Session, t: &Theme, id: Id) {
    let p = s.project().clone();
    let Some(c) = p.clip(id).cloned() else { return };
    let (sel, clock) = (s.sel.clone(), s.settings.clock);
    if sel.len() > 1 {
        ui.label(RichText::new(format!("{} clips. Changes apply to all of them.", sel.len())).color(t.dim));
    }
    let mut name = c.name.clone();
    if ui.add(egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY)).accessible_name("Name").changed() {
        s.live(true, "Name clip", |p| p.each_clip(&[id], |c| c.name = name.clone()));
    }
    section(ui, t, "Place");
    let mut v = c.start;
    field(ui, t, "Start", |ui| {
        if time_field(ui, &p, clock, &mut v).changed() {
            s.live(held(ui), "Move clip", |p| p.move_clips(&sel, v - c.start, 0));
        }
    });
    let mut v = c.len;
    field(ui, t, "Length", |ui| {
        if time_field(ui, &p, clock, &mut v).changed() {
            s.live(held(ui), "Trim", |p| p.trim_end(&[id], v - c.len));
        }
    });
    let mut v = c.offset;
    field(ui, t, "Starts in file", |ui| {
        if time_field(ui, &p, clock, &mut v).changed() {
            let d = (c.offset - v).scale(1.0 / c.speed);
            s.live(held(ui), "Slip", |p| p.slip(&[id], d));
        }
    });
    section(ui, t, "Level");
    let mut v = c.gain_db;
    field(ui, t, "Gain", |ui| {
        if db_field(ui, &mut v, 24.0).changed() {
            s.live(held(ui), "Clip gain", |p| p.each_clip(&sel, |c| c.gain_db = v));
        }
        if ui.button("Normalize").on_hover_text("Brings the highest peak to -1 dB").clicked() {
            s.run(Action::Normalize);
        }
    });
    let mut v = c.pan * 100.0;
    field(ui, t, "Pan", |ui| {
        if ui.add(egui::DragValue::new(&mut v).range(-100.0..=100.0).max_decimals(0)).changed() {
            s.live(held(ui), "Clip pan", |p| p.each_clip(&sel, |c| c.pan = v / 100.0));
        }
    });
    for start in [true, false] {
        let f = if start { c.fade_in } else { c.fade_out };
        field(ui, t, if start { "Fade in" } else { "Fade out" }, |ui| {
            let mut ms = f.len.secs() * 1000.0;
            if ui.add(egui::DragValue::new(&mut ms).range(0.0..=c.len.secs() * 1000.0).speed(2.0).suffix(" ms").max_decimals(0)).changed() {
                s.live(held(ui), "Fade", |p| sel.iter().for_each(|i| p.set_fade(*i, start, Time::from_ms(ms))));
            }
            egui::ComboBox::from_id_salt(("fade", start)).width(98.0).selected_text(f.shape.name()).show_ui(ui, |ui| {
                for (shape, n) in Shape::NAMED {
                    if ui.selectable_label(f.shape == shape, n).clicked() {
                        s.history.edit("Fade shape", |p| {
                            p.each_clip(&sel, |c| if start { c.fade_in.shape = shape } else { c.fade_out.shape = shape })
                        });
                    }
                }
            });
        });
    }
    section(ui, t, "Speed and pitch");
    let mut v = c.speed * 100.0;
    field(ui, t, "Speed", |ui| {
        if ui.add(egui::DragValue::new(&mut v).range(5.0..=2000.0).speed(0.5).suffix(" %").max_decimals(1)).changed() {
            s.live(held(ui), "Speed", |p| sel.iter().for_each(|i| p.set_speed(*i, v / 100.0)));
        }
        let mut k = c.keep_pitch;
        if ui.checkbox(&mut k, "Keep pitch").changed() {
            s.history.edit("Keep pitch", |p| p.each_clip(&sel, |c| c.keep_pitch = k));
        }
    });
    let mut v = c.pitch;
    field(ui, t, "Pitch", |ui| {
        if ui.add(egui::DragValue::new(&mut v).range(-36.0..=36.0).speed(0.05).suffix(" st").max_decimals(2)).changed() {
            s.live(held(ui), "Pitch", |p| p.each_clip(&sel, |c| c.pitch = v));
        }
    });
    ui.horizontal_wrapped(|ui| {
        for (n, on, a) in [("Reverse", c.reverse, Action::Reverse), ("Repeat", c.looped, Action::Loop), ("Mute", c.mute, Action::MuteClip)]
        {
            if ui.selectable_label(on, n).clicked() {
                s.run(a);
            }
        }
        if ui.button("Variation").on_hover_text("Slightly other speed, pitch and level, so repeats do not sound copied").clicked() {
            s.run(Action::Variation);
        }
        if ui.button("Similar").on_hover_text("Swaps in the most alike sound from your folders").clicked() {
            s.run(Action::Similar);
        }
    });
}

fn track(ui: &mut Ui, s: &mut Session, t: &Theme, id: Id) {
    let p = s.project().clone();
    let Some(tr) = p.track(id).cloned() else { return };
    let mut name = tr.name.clone();
    if ui.add(egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY)).accessible_name("Name").changed() {
        s.live(true, "Name track", |p| p.with_track(id, |t| t.name = name));
    }
    section(ui, t, "Level");
    let mut v = tr.gain_db;
    field(ui, t, "Volume", |ui| {
        if db_field(ui, &mut v, 12.0).changed() {
            s.live(held(ui), "Track volume", |p| p.with_track(id, |t| t.gain_db = v));
        }
    });
    let mut v = tr.pan * 100.0;
    field(ui, t, "Pan", |ui| {
        if ui.add(egui::DragValue::new(&mut v).range(-100.0..=100.0).max_decimals(0)).changed() {
            s.live(held(ui), "Track pan", |p| p.with_track(id, |t| t.pan = v / 100.0));
        }
    });
    let mut v = tr.width * 100.0;
    field(ui, t, "Width", |ui| {
        if ui.add(egui::DragValue::new(&mut v).range(0.0..=200.0).suffix(" %").max_decimals(0)).changed() {
            s.live(held(ui), "Track width", |p| p.with_track(id, |t| t.width = v / 100.0));
        }
    });
    section(ui, t, "Goes to");
    field(ui, t, "Output", |ui| {
        let now = p.track(tr.output).map_or("Master", |t| t.name.as_str());
        egui::ComboBox::from_id_salt("output").selected_text(now).show_ui(ui, |ui| {
            for b in std::iter::once(&p.master).chain(p.tracks.iter().filter(|b| b.kind == TrackKind::Bus && !p.would_loop(id, b.id))) {
                if ui.selectable_label(tr.output == b.id, &b.name).clicked() {
                    let _ = s.history.edit("Track output", |p| p.set_output(id, b.id));
                }
            }
        });
    });
    for (i, x) in tr.sends.iter().enumerate() {
        let bus = p.track(x.bus).map_or(String::new(), |t| t.name.clone());
        field(ui, t, &bus, |ui| {
            let mut v = x.gain_db;
            if db_field(ui, &mut v, 12.0).changed() {
                s.live(held(ui), "Send level", |p| p.with_track(id, |t| t.sends[i].gain_db = v));
            }
            let mut pre = x.pre;
            if ui.checkbox(&mut pre, "Before fader").changed() {
                s.history.edit("Send", |p| p.track_mut(id).map(|t| t.sends[i].pre = pre));
            }
            if icon(ui, t, ph::X, "Remove send", false).clicked() {
                s.history.edit("Remove send", |p| p.track_mut(id).map(|t| t.sends.remove(i)));
            }
        });
    }
    let free: Vec<_> = p
        .tracks
        .iter()
        .filter(|b| b.kind == TrackKind::Bus && !p.would_loop(id, b.id) && !tr.sends.iter().any(|s| s.bus == b.id))
        .collect();
    if !free.is_empty() {
        ui.menu_button(format!("{} Add send", ph::PLUS), |ui| {
            for b in free {
                if ui.button(&b.name).clicked() {
                    let _ = s.history.edit("Add send", |p| p.add_send(id, b.id));
                    ui.close();
                }
            }
        });
    }
}

fn master(ui: &mut Ui, s: &mut Session, t: &Theme) {
    section(ui, t, "Loudness of the whole mix");
    let l = s.mix.loudness;
    let show = |v: Option<f64>, unit: &str| v.filter(|v| v.is_finite()).map_or("–".into(), |v| format!("{v:.1} {unit}"));
    egui::Grid::new("loudness").num_columns(2).spacing(vec2(18.0, 4.0)).show(ui, |ui| {
        for (n, v, unit, hint) in [
            ("Integrated", l.map(|l| l.integrated), "LUFS", "The whole mix. This is the number platforms ask for."),
            ("Loudest 3 s", l.map(|l| l.short_max), "LUFS", "The loudest three seconds"),
            ("Range", l.map(|l| l.range), "LU", "Difference between quiet and loud parts"),
            ("True peak", l.map(|l| l.true_peak), "dBTP", "The highest level, also between samples. Keep it below -1."),
        ] {
            ui.label(RichText::new(n).color(t.dim)).on_hover_text(hint);
            let bad = n == "True peak" && v.is_some_and(|v| v > 0.0);
            ui.label(RichText::new(show(v, unit)).font(mono(13.0)).color(if bad { t.bad } else { t.text }));
            ui.end_row();
        }
    });
    if let Some(l) = &s.live
        && s.playing
    {
        ui.label(
            RichText::new(format!("Now: {} over 3 s, {} right now", show(Some(l.short), "LUFS"), show(Some(l.momentary), "LUFS")))
                .size(11.0)
                .color(t.dim),
        );
    }
    if !s.mix.findings.is_empty() {
        section(ui, t, "Sound check");
        for f in s.mix.findings.clone() {
            let ink = if f.serious { t.bad } else { t.accent };
            ui.horizontal_top(|ui| {
                ui.label(RichText::new(if f.serious { ph::WARNING } else { ph::INFO }).color(ink).size(15.0));
                ui.vertical(|ui| {
                    ui.label(&f.text);
                    if let Some(x) = f.fix
                        && ui.button(x.name()).clicked()
                    {
                        s.history.edit(x.name(), |p| x.apply(p));
                    }
                });
            });
        }
    } else if s.mix.loudness.is_some_and(|l| l.integrated.is_finite()) {
        section(ui, t, "Sound check");
        ui.label(RichText::new(format!("{} Nothing stands out.", ph::CHECK_CIRCLE)).color(t.good));
    }
    section(ui, t, "Spectrum");
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 90.0), Sense::hover());
    ui.painter().rect_filled(r, 5, t.deep);
    let n = s.spectrum.bars.len() as f32;
    for (i, v) in s.spectrum.bars.iter().enumerate() {
        let h = ((v + 80.0) / 80.0).clamp(0.0, 1.0) * (r.height() - 4.0);
        let x = r.left() + i as f32 / n * r.width();
        let hz = 20.0 * 1000f32.powf(i as f32 / n);
        let ink = t.tone([(1.0 - (hz / 300.0).log2().clamp(0.0, 1.0)), 0.5, (hz / 3000.0).log2().clamp(0.0, 1.0)]);
        ui.painter().rect_filled(
            Rect::from_min_max(pos2(x, r.bottom() - 2.0 - h), pos2(x + r.width() / n - 1.0, r.bottom() - 2.0)),
            0,
            ink,
        );
    }
    section(ui, t, "Stereo");
    let (r, q) = ui.allocate_exact_size(vec2(ui.available_width(), 84.0), Sense::hover());
    ui.painter().rect_filled(r, 5, t.deep);
    let (mut lr, mut ll, mut rr) = (0.0, 1e-9, 1e-9);
    for [a, b] in &s.scope {
        (lr, ll, rr) = (lr + a * b, ll + a * a, rr + b * b);
        let at = r.center() + vec2((b - a) * 0.7, -(a + b) * 0.7) * r.height() * 0.5;
        if r.contains(at) {
            ui.painter().circle_filled(at, 0.9, t.tones[2].gamma_multiply(0.6));
        }
    }
    let same = if s.scope.is_empty() || ll + rr < 1e-6 { 1.0 } else { lr / f32::sqrt(ll * rr) };
    let bar = Rect::from_min_size(pos2(r.left() + 8.0, r.bottom() - 8.0), vec2(r.width() - 16.0, 3.0));
    ui.painter().rect_filled(bar, 1, t.line);
    ui.painter().circle_filled(
        pos2(bar.left() + (same + 1.0) / 2.0 * bar.width(), bar.center().y),
        4.0,
        if same < -0.1 { t.bad } else { t.good },
    );
    q.on_hover_text(format!("Correlation {same:+.2}. Below 0, parts vanish on mono speakers such as phones."));
    let mut v = s.project().master.gain_db;
    ui.add_space(4.0);
    field(ui, t, "Volume", |ui| {
        if db_field(ui, &mut v, 12.0).changed() {
            s.live(held(ui), "Master volume", |p| p.with_track(MASTER, |t| t.gain_db = v));
        }
    });
}

// ---- Mixer ------------------------------------------------------------------

pub fn mixer(ui: &mut Ui, s: &mut Session, t: &Theme) {
    let p = s.project().clone();
    egui::ScrollArea::horizontal().auto_shrink(false).show(ui, |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for tr in p.tracks.iter().chain([&p.master]) {
                ui.push_id(tr.id, |ui| strip(ui, s, t, &p, tr));
            }
        });
    });
}

fn strip(ui: &mut Ui, s: &mut Session, t: &Theme, p: &Project, tr: &Track) {
    let (r, back) = ui.allocate_exact_size(vec2(84.0, ui.available_height() - 4.0), Sense::click());
    if back.clicked() {
        s.track = tr.id;
        s.view.rack_of_track = true;
    }
    let on = s.track == tr.id;
    ui.painter().rect(
        r,
        6,
        if on { t.raised } else { mix(t.base, t.raised, 0.4) },
        Stroke::new(1.0, if on { t.accent } else { t.line }),
        egui::StrokeKind::Inside,
    );
    ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(r.width(), 4.0)), 3, t.track(tr.color));
    let id = tr.id;
    let mut ui =
        ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(6.0, 9.0))).layout(egui::Layout::top_down(egui::Align::Center)));
    ui.spacing_mut().item_spacing = vec2(3.0, 4.0);
    ui.label(RichText::new(fit_text(&ui, &tr.name, medium(11.5), 72.0)).font(medium(11.5)));
    let fx: Vec<&str> = tr.effects.iter().filter_map(|e| foley_dsp::spec(&e.kind).map(|s| s.name)).collect();
    let text = if fx.is_empty() { "no effects".into() } else { fit_text(&ui, &fx.join(", "), body(10.0), 70.0) };
    let q = ui.add(egui::Label::new(RichText::new(text).size(10.0).color(t.dim)).sense(Sense::click()));
    if q.clicked() {
        s.track = id;
        s.view.rack_of_track = true;
        s.settings.show_right = true;
    }
    q.on_hover_text(if fx.is_empty() { "Click to add effects".into() } else { fx.join("\n") });
    let mut pan = tr.pan * 100.0;
    let show = |v: f64, _: std::ops::RangeInclusive<usize>| {
        if v.abs() < 0.5 { "Centre".into() } else { format!("{} {:.0}", if v < 0.0 { "Left" } else { "Right" }, v.abs()) }
    };
    if ui
        .add(egui::DragValue::new(&mut pan).range(-100.0..=100.0).custom_formatter(show))
        .accessible_name(format!("Pan {}", tr.name))
        .changed()
    {
        s.live(held(&ui), "Track pan", |p| p.with_track(id, |t| t.pan = pan / 100.0));
    }
    let h = (ui.available_height() - 52.0).max(30.0);
    let (f, _) = ui.allocate_exact_size(vec2(62.0, h), Sense::hover());
    fader(&mut ui, s, t, tr, f);
    let mut v = tr.gain_db;
    if db_field(&mut ui, &mut v, 12.0).accessible_name(format!("Volume of {} in decibels", tr.name)).changed() {
        s.live(held(&ui), "Track volume", |p| p.with_track(id, |t| t.gain_db = v));
    }
    if id != MASTER {
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            if widgets::letter(ui, t, "M", &format!("Mute {}", tr.name), tr.mute, t.bad).clicked() {
                s.history.edit("Mute", |p| p.track_mut(id).map(|t| t.mute ^= true));
            }
            if widgets::letter(ui, t, "S", &format!("Solo {}", tr.name), tr.solo, t.accent).clicked() {
                s.history.edit("Solo", |p| p.track_mut(id).map(|t| t.solo ^= true));
            }
        });
    }
    back.context_menu(|ui| {
        if id != MASTER {
            item(ui, s, Action::DuplicateTrack);
            item(ui, s, Action::DeleteTrack);
        }
        item(ui, s, Action::AddBus);
    });
    let _ = p;
}

fn fader(ui: &mut Ui, s: &mut Session, t: &Theme, tr: &Track, r: Rect) {
    let rail = Rect::from_min_size(r.min, vec2(34.0, r.height()));
    let q = ui.interact(rail, ui.scope_id().with("fader"), Sense::click_and_drag());
    q.widget_info(|| egui::WidgetInfo::slider(true, tr.gain_db as f64, format!("Volume {}", tr.name)));
    let (top, span) = (rail.top() + 8.0, rail.height() - 16.0);
    let y = |db: f32| top + span * (1.0 - widgets::db_unit(db));
    let pt = ui.painter();
    let x = rail.left() + 22.0;
    pt.rect_filled(Rect::from_min_max(pos2(x - 1.5, top), pos2(x + 1.5, top + span)), 1, t.deep);
    for d in [6.0, 0.0, -6.0, -12.0, -24.0, -40.0] {
        pt.hline(x - 7.0..=x - 3.0, y(d), Stroke::new(1.0, t.line));
        if span > 90.0 {
            pt.text(pos2(x - 9.0, y(d)), Align2::RIGHT_CENTER, format!("{d:.0}"), mono(8.5), t.dim);
        }
    }
    if q.dragged() {
        let fine = if ui.input(|i| i.modifiers.shift) { 0.15 } else { 1.0 };
        let key = q.id.with("u");
        let u = ui.data(|m| m.get_temp::<f32>(key)).unwrap_or(widgets::db_unit(tr.gain_db));
        let u = (u - q.drag_delta().y / span * fine).clamp(0.0, 1.0);
        ui.data_mut(|m| m.insert_temp(key, u));
        let mut v = widgets::unit_db(u);
        // A slight hold at 0 dB, the place faders return to most.
        if v.abs() < 0.35 {
            v = 0.0;
        }
        s.live(true, "Track volume", |p| p.with_track(tr.id, |t| t.gain_db = v));
    } else {
        ui.data_mut(|m| m.remove::<f32>(q.id.with("u")));
    }
    if q.double_clicked() {
        s.history.edit("Reset volume", |p| p.track_mut(tr.id).map(|t| t.gain_db = 0.0));
    }
    let at = y(tr.gain_db);
    let cap = Rect::from_center_size(pos2(x, at), vec2(20.0, 11.0));
    let pt = ui.painter();
    pt.rect(cap, 3, if q.hovered() || q.dragged() { t.hover } else { t.raised }, Stroke::new(1.0, t.dim), egui::StrokeKind::Inside);
    pt.hline(cap.shrink(3.0).x_range(), at, Stroke::new(1.5, t.accent));
    let level = s.levels.get(&tr.id).copied().unwrap_or_default();
    widgets::meter(
        ui,
        t,
        Rect::from_min_max(pos2(r.left() + 42.0, top), pos2(r.left() + 56.0, top + span)),
        level,
        ui.scope_id().with("m"),
    );
    q.on_hover_text("Drag. Shift: finer. Double-click: 0 dB.");
}
