//! The timeline: drawing it, and everything the mouse does in it.

use crate::{
    actions::Action,
    session::{Place, Session, Tool},
    settings::{Clock, Follow},
    theme::{Theme, body, medium, mix, mono},
    widgets::{self, fit_text, show_db},
};
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, Mesh, Painter, Pos2, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder,
    WidgetInfo, pos2, vec2,
};
use egui_phosphor::regular as ph;
use foley_core::Shape as Fall;
use foley_core::{
    curve::Travel,
    snap::{self, Target as SnapTo},
    *,
};
use foley_dsp::{Param, spec};
use foley_media::Source;
use std::{collections::BTreeSet, path::PathBuf, sync::Arc};

pub const HEAD: f32 = 218.0;
const RULER: f32 = 24.0;
const MARKS: f32 = 20.0;
const MASTER_ROW: f32 = 50.0;
const LANE: f32 = 46.0;
const STRIP: f32 = 15.0;

/// Sounds being dragged from the library or the media list.
#[derive(Clone)]
pub struct Paths(pub Vec<PathBuf>);

#[derive(Clone, Debug, PartialEq)]
pub enum KeyRef {
    Clip(Id, usize),
    Lane(Id, Target, usize),
}

/// What lies under the pointer.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    Nothing,
    Empty(Id),
    Clip(Id),
    Edge(Id, bool),
    /// The join of two touching clips.
    Join(Id, Id),
    FadeHandle(Id, bool),
    /// The slope of a fade, to bend it.
    Slope(Id, bool),
    Line(Id),
    Key(KeyRef),
    LaneLine(Id, Target),
}

#[derive(Clone, Debug)]
pub enum Drag {
    Move { ids: Vec<Id>, row: usize, copy: bool },
    Trim { ids: Vec<Id>, start: bool, ripple: bool },
    Roll(Id, Id),
    Slip(Vec<Id>),
    Slide(Id),
    Stretch(Id, bool),
    Fade(Id, bool),
    Bend(Id, bool),
    Line(Id),
    Keys(Vec<KeyRef>, KeyRef),
    LaneLine(Id, Target),
    Draw(KeyRefHome, Vec<(Time, f32)>),
    Range(Time),
    Box(Pos2, Vec<Id>),
    Pan(f64, f32),
    Scrub,
    LoopEdge(bool),
    Marker(Id),
    RegionEdge(Id, bool),
    Height(Id, f32),
}

/// Where freehand drawing puts its points.
#[derive(Clone, Debug, PartialEq)]
pub enum KeyRefHome {
    Clip(Id),
    Lane(Id, Target),
}

pub struct View {
    /// Seconds at the left edge.
    pub left: f64,
    /// Pixels per second.
    pub pps: f64,
    pub scroll: f32,
    pub fit: bool,
    /// The width everything was fitted to, until the view is moved by hand.
    fitted: Option<f32>,
    pub drag: Option<Drag>,
    from: Pos2,
    targets: Vec<(Time, SnapTo)>,
    snapped: Option<snap::Hit>,
    hint: Option<String>,
    pub keys: Vec<KeyRef>,
    /// A selected gap: track, start, end.
    pub gap: Option<(Id, Time, Time)>,
    pub lanes: BTreeSet<Id>,
    pub area: Rect,
    /// Where files from another program are held over the window.
    pub drop_at: Option<Pos2>,
    /// Spectrograms on the graphics card, by file, and for which look.
    pictures: std::cell::RefCell<std::collections::HashMap<PathBuf, (bool, egui::TextureHandle)>>,
    menu: (Hit, Time),
    pub rename: Option<(Id, String)>,
    pub rename_mark: Option<(Id, String)>,
    pub export: bool,
    pub export_to: Option<PathBuf>,
    pub settings: bool,
    pub palette: bool,
    pub history: bool,
    pub shortcuts: bool,
    pub about: bool,
    pub video_window: bool,
    pub fullscreen: bool,
    /// The inspector shows the track even while a clip is selected.
    pub rack_of_track: bool,
}

impl Default for View {
    fn default() -> Self {
        View {
            left: 0.0,
            pps: 80.0,
            scroll: 0.0,
            fit: true,
            fitted: None,
            drag: None,
            from: Pos2::ZERO,
            targets: vec![],
            snapped: None,
            hint: None,
            keys: vec![],
            gap: None,
            lanes: BTreeSet::new(),
            area: Rect::from_min_size(Pos2::ZERO, vec2(900.0, 300.0)),
            drop_at: None,
            pictures: Default::default(),
            menu: (Hit::Nothing, Time::ZERO),
            rename: None,
            rename_mark: None,
            export: false,
            export_to: None,
            settings: false,
            palette: false,
            history: false,
            shortcuts: false,
            about: false,
            video_window: false,
            fullscreen: false,
            rack_of_track: false,
        }
    }
}

struct Row {
    id: Id,
    /// Which automation lane, or the track itself.
    lane: Option<usize>,
    top: f32,
    h: f32,
}

/// How a lane's values map to its height.
#[derive(Copy, Clone)]
enum Scale {
    Db,
    Pan,
    Param(&'static Param),
}

impl Scale {
    fn unit(self, v: f32) -> f32 {
        match self {
            Scale::Db => db_height(v),
            Scale::Pan => (v + 1.0) / 2.0,
            Scale::Param(p) => p.to_unit(v),
        }
    }
    fn value(self, u: f32) -> f32 {
        match self {
            Scale::Db => height_db(u),
            Scale::Pan => u.clamp(0.0, 1.0) * 2.0 - 1.0,
            Scale::Param(p) => p.from_unit(u),
        }
    }
    fn text(self, v: f32) -> String {
        match self {
            Scale::Db => format!("{} dB", show_db(v as f64)),
            Scale::Pan if v.abs() < 0.01 => "middle".into(),
            Scale::Pan => format!("{:.0} % {}", v.abs() * 100.0, if v < 0.0 { "left" } else { "right" }),
            Scale::Param(p) => p.text(v),
        }
    }
}

/// Volume lines run from -48 dB at the bottom to +12 dB at the top.
fn db_height(db: f32) -> f32 {
    ((db + 48.0) / 60.0).clamp(0.0, 1.0)
}
fn height_db(u: f32) -> f32 {
    if u <= 0.0 { MIN_DB } else { u.min(1.0) * 60.0 - 48.0 }
}

fn scale_of(p: &Project, track: Id, t: &Target) -> Scale {
    match t {
        Target::Volume => Scale::Db,
        Target::Pan => Scale::Pan,
        Target::Effect { effect, param } => {
            let kind = p.track(track).and_then(|t| t.effects.iter().find(|e| e.id == *effect)).map(|e| e.kind.as_str()).unwrap_or_default();
            spec(kind).and_then(|s| s.params.get(s.index(param)?)).map_or(Scale::Pan, Scale::Param)
        }
    }
}

pub fn target_name(p: &Project, track: Id, t: &Target) -> String {
    match t {
        Target::Volume => "Volume".into(),
        Target::Pan => "Pan".into(),
        Target::Effect { effect, param } => {
            let kind = p.track(track).and_then(|t| t.effects.iter().find(|e| e.id == *effect)).map(|e| e.kind.as_str()).unwrap_or_default();
            let s = spec(kind);
            let name = s.and_then(|s| s.params.get(s.index(param)?)).map_or("?", |p| p.name);
            format!("{}: {name}", s.map_or("Effect", |s| s.name))
        }
    }
}

/// The value a target has when no lane drives it.
fn resting(p: &Project, track: Id, t: &Target) -> f32 {
    let Some(tr) = p.track(track) else { return 0.0 };
    match t {
        Target::Volume => tr.gain_db,
        Target::Pan => tr.pan,
        Target::Effect { effect, param } => {
            let e = tr.effects.iter().find(|e| e.id == *effect);
            let rest = e.and_then(|e| spec(&e.kind)).and_then(|s| s.params.get(s.index(param)?)).map_or(0.0, |p| p.default);
            e.and_then(|e| e.params.get(param)).copied().unwrap_or(rest)
        }
    }
}

pub fn clock_text(p: &Project, c: Clock, t: Time) -> String {
    match c {
        Clock::Timecode => p.fps.timecode(t),
        Clock::Frames => format!("{}", p.fps.frame_at(t)),
        Clock::Seconds => format!("{:.3} s", t.secs()),
        Clock::Samples => format!("{}", t.samples(p.rate)),
        Clock::Beats => p.tempo.label(t),
    }
}

impl View {
    pub fn x(&self, t: Time) -> f32 {
        self.area.left() + ((t.secs() - self.left) * self.pps) as f32
    }
    pub fn t(&self, x: f32) -> Time {
        Time::from_secs(self.left + (x - self.area.left()) as f64 / self.pps)
    }
    fn span(&self, px: f32) -> Time {
        Time::from_secs(px as f64 / self.pps)
    }

    /// Zooms around a point on screen, or else the playhead, or else the middle.
    pub fn zoom(&mut self, by: f64, at: Option<f32>, playhead: Time) {
        let head = self.x(playhead);
        let x = at.unwrap_or(if self.area.x_range().contains(head) { head } else { self.area.center().x });
        let t = self.t(x).secs();
        self.pps = (self.pps * by).clamp(0.5, 60_000.0);
        self.left = (t - (x - self.area.left()) as f64 / self.pps).max(0.0);
        self.fitted = None;
    }
    pub fn show_range(&mut self, a: Time, b: Time) {
        let w = self.area.width() as f64;
        let len = (b - a).secs().max(0.01);
        self.pps = (w * 0.9 / len).clamp(0.5, 60_000.0);
        self.left = (a.secs() - w * 0.05 / self.pps).max(0.0);
        self.fitted = None;
    }

    pub fn toggle_lanes(&mut self, t: Id) {
        if !self.lanes.remove(&t) {
            self.lanes.insert(t);
        }
    }

    /// Deletes selected keys. Returns false when there were none.
    pub fn delete_keys(&mut self, h: &mut History) -> bool {
        if self.keys.is_empty() {
            return false;
        }
        let mut keys = std::mem::take(&mut self.keys);
        let place = |k: &KeyRef| match k {
            KeyRef::Clip(_, i) | KeyRef::Lane(_, _, i) => *i,
        };
        keys.sort_by_key(|k| std::cmp::Reverse(place(k)));
        h.edit("Delete points", |p| {
            for k in &keys {
                if let Some(c) = curve_mut(p, k)
                    && place(k) < c.keys.len()
                {
                    c.keys.remove(place(k));
                }
            }
        });
        true
    }

    fn rows(&self, p: &Project) -> Vec<Row> {
        let mut y = self.area.top() - self.scroll;
        let mut out = vec![];
        for t in &p.tracks {
            out.push(Row { id: t.id, lane: None, top: y, h: t.height });
            y += t.height;
            if self.lanes.contains(&t.id) {
                for i in 0..t.lanes.len() {
                    out.push(Row { id: t.id, lane: Some(i), top: y, h: LANE });
                    y += LANE;
                }
            }
        }
        out
    }
}

fn curve_mut<'a>(p: &'a mut Project, k: &KeyRef) -> Option<&'a mut Curve> {
    match k {
        KeyRef::Clip(c, _) => p.clip_mut(*c).map(|c| &mut c.volume),
        KeyRef::Lane(t, target, _) => lane_mut(p, *t, target),
    }
}
fn lane_mut<'a>(p: &'a mut Project, t: Id, target: &Target) -> Option<&'a mut Curve> {
    p.track_mut(t)?.lanes.iter_mut().find(|l| l.target == *target).map(|l| &mut l.curve)
}

fn clip_rect(v: &View, row: &Row, c: &Clip) -> Rect {
    Rect::from_min_max(pos2(v.x(c.start), row.top + 1.0), pos2(v.x(c.end()).max(v.x(c.start) + 2.0), row.top + row.h - 2.0))
}
/// The part below the name strip.
fn body_rect(r: Rect) -> Rect {
    if r.height() > 40.0 { Rect::from_min_max(pos2(r.left(), r.top() + STRIP), r.max) } else { r }
}
fn line_y(b: Rect, db: f32) -> f32 {
    b.bottom() - 2.0 - db_height(db) * (b.height() - 4.0)
}
fn y_db(b: Rect, y: f32) -> f32 {
    height_db((b.bottom() - 2.0 - y) / (b.height() - 4.0).max(1.0))
}

/// Finds what is under the pointer, the topmost thing first.
fn hit(s: &Session, rows: &[Row], pos: Pos2) -> Hit {
    let (v, p) = (&s.view, s.project());
    let Some(row) = rows.iter().find(|r| pos.y >= r.top && pos.y < r.top + r.h) else { return Hit::Nothing };
    let Some(t) = p.track(row.id) else { return Hit::Nothing };
    if let Some(i) = row.lane {
        let Some(l) = t.lanes.get(i) else { return Hit::Nothing };
        let sc = scale_of(p, t.id, &l.target);
        for (k, key) in l.curve.keys.iter().enumerate() {
            let at = pos2(v.x(key.t), row.top + row.h - 4.0 - sc.unit(key.v) * (row.h - 8.0));
            if at.distance(pos) < 8.0 {
                return Hit::Key(KeyRef::Lane(t.id, l.target.clone(), k));
            }
        }
        return Hit::LaneLine(t.id, l.target.clone());
    }
    for c in t.clips.iter().rev() {
        let r = clip_rect(v, row, c);
        if !r.expand2(vec2(3.0, 0.0)).contains(pos) {
            continue;
        }
        let b = body_rect(r);
        let wide = r.width() > 26.0;
        // Points on the volume line come first: they are the smallest.
        for (k, key) in c.volume.keys.iter().enumerate() {
            let at = pos2(v.x(c.start + key.t), line_y(b, c.gain_db + key.v));
            if at.distance(pos) < 7.0 && r.contains(at) {
                return Hit::Key(KeyRef::Clip(c.id, k));
            }
        }
        if wide {
            for (start, x) in [(true, v.x(c.start + c.fade_in.len)), (false, v.x(c.end() - c.fade_out.len))] {
                let x = if start { x.max(r.left() + 5.0) } else { x.min(r.right() - 5.0) };
                if (pos2(x, r.top() + 6.0) - pos).abs().max_elem() < 6.5 {
                    return Hit::FadeHandle(c.id, start);
                }
            }
        }
        let grab = if wide { 7.0 } else { (r.width() / 3.0).max(2.0) };
        for (start, x) in [(true, r.left()), (false, r.right())] {
            let d = if start { pos.x - x } else { x - pos.x };
            if (-3.0..grab).contains(&d) {
                let edge = if start { c.start } else { c.end() };
                let other = t.clips.iter().find(|o| {
                    o.id != c.id && if start { (o.end() - edge).abs() < Time(2000) } else { (o.start - edge).abs() < Time(2000) }
                });
                if let Some(o) = other
                    && (d < 2.5 || s.tool == Tool::Roll)
                {
                    return if start { Hit::Join(o.id, c.id) } else { Hit::Join(c.id, o.id) };
                }
                return Hit::Edge(c.id, start);
            }
        }
        if b.contains(pos) && wide {
            let at = v.t(pos.x);
            if (pos.y - line_y(b, c.gain_db + c.line_db(at))).abs() < 5.0 {
                return Hit::Line(c.id);
            }
            for (start, len) in [(true, c.fade_in.len), (false, c.fade_out.len)] {
                let into = if start { at - c.start } else { c.end() - at };
                if len > Time::ZERO && into < len {
                    let shape = if start { c.fade_in.shape } else { c.fade_out.shape };
                    let y = b.bottom() - shape.gain(into.0 as f32 / len.0 as f32) * b.height();
                    if (pos.y - y).abs() < 5.0 {
                        return Hit::Slope(c.id, start);
                    }
                }
            }
        }
        return Hit::Clip(c.id);
    }
    Hit::Empty(t.id)
}

pub fn show(ui: &mut Ui, s: &mut Session, t: &Theme) {
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    let p = s.project().clone();
    let motion = if p.video.is_some() { 26.0 } else { 0.0 };
    let top = full.top() + RULER + marks_height(&p) + motion;
    s.view.area = Rect::from_min_max(pos2(full.left() + HEAD, top), pos2(full.right(), full.bottom() - MASTER_ROW));
    let area = s.view.area;
    if s.view.fit || s.view.fitted.is_some_and(|w| (w - area.width()).abs() > 1.0) {
        let end = p.end().max(Time::from_secs(8.0));
        s.view.show_range(Time::ZERO, end);
        s.view.left = 0.0;
        s.view.fit = false;
        s.view.fitted = Some(area.width());
    }

    let rows = s.view.rows(&p);
    let height: f32 = rows.iter().map(|r| r.h).sum::<f32>() + 60.0;
    let resp = ui.interact(area, ui.scope_id().with("lanes"), Sense::click_and_drag());
    wheel(ui, s, area.union(Rect::from_min_max(pos2(full.left(), top), area.max)), height);
    let rows = s.view.rows(&p);

    let pt = ui.painter().with_clip_rect(area);
    pt.rect_filled(area, 0, t.deep);
    grid(&pt, s, t, &p);
    let hover = resp.hover_pos().map(|pos| hit(s, &rows, pos));
    for r in &rows {
        if r.top > area.bottom() || r.top + r.h < area.top() {
            continue;
        }
        let Some(tr) = p.track(r.id) else { continue };
        let line = Rect::from_min_size(pos2(area.left(), r.top), vec2(area.width(), r.h));
        if tr.id == s.track {
            pt.rect_filled(line, 0, t.text.gamma_multiply(0.035));
        }
        match r.lane {
            None if tr.kind == TrackKind::Bus => bus_row(&pt, s, t, tr, line),
            None => track_row(ui, &pt, s, t, tr, r, hover.as_ref()),
            Some(i) => lane_row(&pt, s, t, &p, tr, &tr.lanes[i], line),
        }
        pt.hline(area.x_range(), r.top + r.h - 0.5, Stroke::new(1.0, t.line));
    }
    if let Some(k) = &s.take
        && let Some(r) = rows.iter().find(|r| r.id == k.track && r.lane.is_none())
    {
        let (a, b) = (s.view.x(k.from), s.view.x(s.cursor).max(s.view.x(k.from) + 2.0));
        let q = Rect::from_min_max(pos2(a, r.top + 1.0), pos2(b, r.top + r.h - 2.0));
        pt.rect(q, 4, t.bad.gamma_multiply(0.22), Stroke::new(1.2, t.bad), StrokeKind::Inside);
        // The newest level is at the playhead.
        for (i, v) in k.wave.iter().rev().enumerate() {
            let x = b - (i as f64 * 0.01 * s.view.pps) as f32;
            if x < a {
                break;
            }
            pt.vline(x, q.center().y - v * q.height() * 0.45..=q.center().y + v * q.height() * 0.45, Stroke::new(1.0, t.bad));
        }
    } else if p.clips().next().is_none() && p.video.is_none() {
        empty(&pt, t, area);
    }

    pointer(ui, s, &resp, &rows, hover);
    menu(s, &resp, t);
    drops(ui, s, t, &rows, &resp);
    overlays(&pt, s, t, &p);

    ruler(ui, s, t, &p, Rect::from_min_max(pos2(area.left(), full.top()), pos2(full.right(), top)), motion);
    headers(ui, s, t, &p, &rows, Rect::from_min_max(pos2(full.left(), top), pos2(area.left(), area.bottom())));
    corner(ui, s, t, Rect::from_min_max(full.min, pos2(area.left(), top)));
    master(ui, s, t, &p, Rect::from_min_max(pos2(full.left(), area.bottom()), full.max));
    playhead(ui, s, t, full);
    follow(s);
    readout(ui, s, t);
}

/// Regions get a row of their own, so they never cover marker names.
fn marks_height(p: &Project) -> f32 {
    if p.regions.is_empty() { MARKS } else { MARKS * 2.0 - 3.0 }
}

fn empty(pt: &Painter, t: &Theme, area: Rect) {
    let c = area.center();
    pt.text(c - vec2(0.0, 34.0), Align2::CENTER_CENTER, ph::WAVEFORM, body(40.0), t.dim);
    pt.text(c + vec2(0.0, 6.0), Align2::CENTER_CENTER, "Drop your video and sounds here", crate::theme::semibold(17.0), t.text);
    pt.text(
        c + vec2(0.0, 30.0),
        Align2::CENTER_CENTER,
        if area.width() > 560.0 {
            "or press Ctrl+I to choose files. The Make tab on the left creates whooshes, hits and clicks."
        } else {
            "or press Ctrl+I to choose files"
        },
        body(12.5),
        t.dim,
    );
}

/// Wheel scrolls tracks, Shift+wheel moves through time, Alt or Ctrl+wheel zooms.
fn wheel(ui: &Ui, s: &mut Session, over: Rect, height: f32) {
    let (pos, scroll, pinch, alt) = ui.input(|i| (i.pointer.hover_pos(), i.smooth_scroll_delta(), i.zoom_delta(), i.modifiers.alt));
    if pos.is_some_and(|p| over.contains(p)) && ui.ctx().layer_id_at(pos.unwrap_or_default()).is_none_or(|l| l == ui.layer_id()) {
        let v = &mut s.view;
        let x = pos.map(|p| p.x);
        if pinch != 1.0 {
            v.zoom(pinch as f64, x, Time::ZERO);
        } else if alt && scroll != egui::Vec2::ZERO {
            v.zoom((((scroll.y + scroll.x) / 160.0) as f64).exp2(), x, Time::ZERO);
        } else {
            v.scroll -= scroll.y;
            v.left -= scroll.x as f64 / v.pps;
            if scroll.x != 0.0 {
                v.fitted = None;
            }
        }
    }
    s.view.scroll = s.view.scroll.clamp(0.0, (height - s.view.area.height()).max(0.0));
    s.view.left = s.view.left.max(0.0);
}

/// Distance between labelled lines, chosen so that labels have room.
fn grid_step(p: &Project, v: &View, clock: Clock) -> Time {
    let want = 88.0 / v.pps;
    if clock == Clock::Beats {
        let beat = p.tempo.beat();
        let per = p.tempo.beats_per_bar.max(1) as i64;
        let n = [1, per, per * 2, per * 4, per * 8, per * 16, per * 32, per * 64]
            .into_iter()
            .find(|n| beat.secs() * *n as f64 >= want)
            .unwrap_or(per * 128);
        return Time(beat.0 * n);
    }
    for n in [1, 2, 5, 10, 15] {
        let f = p.fps.at(n);
        if f.secs() >= want && f.secs() < 1.0 {
            return f;
        }
    }
    let secs = [1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0].into_iter().find(|x| *x >= want).unwrap_or(3600.0);
    // Whole seconds of timecode, which are not whole seconds at 29.97.
    p.fps.at((secs * p.fps.fps().round()) as i64)
}

fn lines(p: &Project, v: &View, clock: Clock) -> impl Iterator<Item = Time> + use<> {
    let step = grid_step(p, v, clock);
    let off = if clock == Clock::Beats { p.tempo.offset } else { Time::ZERO };
    let first = (Time::from_secs(v.left) - off).0.div_euclid(step.0.max(1));
    let n = (v.area.width() as f64 / v.pps / step.secs()) as i64 + 2;
    (first..first + n).map(move |i| Time(i * step.0) + off)
}

fn grid(pt: &Painter, s: &Session, t: &Theme, p: &Project) {
    for l in lines(p, &s.view, s.settings.clock) {
        pt.vline(s.view.x(l), s.view.area.y_range(), Stroke::new(1.0, t.line.gamma_multiply(0.55)));
    }
}

fn bus_row(pt: &Painter, s: &Session, t: &Theme, tr: &Track, r: Rect) {
    let from: Vec<&str> = s
        .project()
        .tracks
        .iter()
        .filter(|o| o.output == tr.id || o.sends.iter().any(|x| x.bus == tr.id))
        .map(|o| o.name.as_str())
        .collect();
    let text = if from.is_empty() {
        "Nothing is sent here yet. Choose this bus as the output of a track.".into()
    } else {
        format!("Receives {}", from.join(", "))
    };
    pt.text(r.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, text, body(12.0), t.dim);
}

fn track_row(ui: &Ui, pt: &Painter, s: &Session, t: &Theme, tr: &Track, row: &Row, hover: Option<&Hit>) {
    let v = &s.view;
    let gates = resolve(tr, s.project().auto_crossfade);
    let heard = !tr.mute;
    if let Some((id, a, b)) = v.gap
        && id == tr.id
    {
        let r = Rect::from_min_max(pos2(v.x(a), row.top + 2.0), pos2(v.x(b), row.top + row.h - 3.0));
        pt.rect(r, 3, t.accent.gamma_multiply(0.12), Stroke::new(1.0, t.accent), StrokeKind::Inside);
    }
    for (c, g) in tr.clips.iter().zip(&gates) {
        let r = clip_rect(v, row, c);
        if r.right() < v.area.left() - 4.0 || r.left() > v.area.right() + 4.0 {
            continue;
        }
        let picked = s.sel.contains(&c.id);
        let hot = matches!(hover, Some(Hit::Clip(i) | Hit::Edge(i, _) | Hit::FadeHandle(i, _) | Hit::Line(i) | Hit::Slope(i, _) | Hit::Key(KeyRef::Clip(i, _))) if *i == c.id);
        draw_clip(ui, pt, s, t, c, g, r, t.track(c.color.unwrap_or(tr.color)), picked, hot, heard && !g.silent);
        // Lets screen readers and tests find clips.
        let a11y = ui.interact(r.intersect(v.area), ui.scope_id().with(("clip", c.id)), Sense::hover());
        a11y.widget_info(|| WidgetInfo::selected(Role::Group, true, picked, format!("Clip {}", c.name)));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_clip(
    ui: &Ui,
    pt: &Painter,
    s: &Session,
    t: &Theme,
    c: &Clip,
    g: &Gate,
    r: Rect,
    color: Color32,
    picked: bool,
    hot: bool,
    heard: bool,
) {
    let v = &s.view;
    let dim = |x: Color32| if heard { x } else { mix(x, t.deep, 0.6) };
    let fill = dim(mix(t.deep, color, if t.dark { 0.34 } else { 0.55 }));
    // Where two clips cross, both can be seen.
    let (in_x, out_x) =
        (if g.cross_in { v.x(c.start + g.fade_in) } else { r.left() }, if g.cross_out { v.x(c.end() - g.fade_out) } else { r.right() });
    let solid = Rect::from_min_max(pos2(in_x.min(r.right()), r.top()), pos2(out_x.max(r.left()).max(in_x), r.bottom()));
    if g.cross_in || g.cross_out {
        pt.rect_filled(r, 4, fill.gamma_multiply(0.45));
    }
    pt.rect_filled(solid, if g.cross_in || g.cross_out { 0 } else { 4 }, fill);
    let b = body_rect(r);
    let named = b.top() > r.top();
    if named {
        let strip = Rect::from_min_max(r.min, pos2(r.right(), b.top()));
        pt.rect_filled(strip, CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 }, dim(mix(t.deep, color, if t.dark { 0.7 } else { 0.95 })));
    }
    match s.source(c) {
        Some(src) if s.settings.spectrum && b.height() > 24.0 && spectrogram(pt, s, t, c, g, src, b, heard) => {}
        Some(src) => wave(pt, s, t, c, g, src, b.shrink2(vec2(0.0, 1.0)), heard),
        None => {
            let path = s.project().media.get(&c.media).map(|m| m.path.clone()).unwrap_or_default();
            let gone = s.pool.error(&path).is_some();
            let text = if gone { "The file is missing" } else { "Loading…" };
            pt.with_clip_rect(b.intersect(pt.clip_rect())).text(
                b.center(),
                Align2::CENTER_CENTER,
                text,
                body(11.5),
                if gone { t.bad } else { t.dim },
            );
        }
    }

    // Covered stretches are hatched: they are there, but not heard.
    let covered: Vec<(Time, Time)> = if g.silent && !c.mute { vec![(c.start, c.end())] } else { g.holes.clone() };
    for (a, z) in covered {
        let h = Rect::from_min_max(pos2(v.x(a), b.top()), pos2(v.x(z), b.bottom())).intersect(pt.clip_rect());
        if h.is_positive() {
            let hp = pt.with_clip_rect(h);
            let mut x = h.left() - h.height();
            while x < h.right() {
                hp.line_segment([pos2(x, h.bottom()), pos2(x + h.height(), h.top())], Stroke::new(1.0, t.dim.gamma_multiply(0.45)));
                x += 7.0;
            }
        }
    }

    // Fades: a dark corner under the curve that is really played.
    for start in [true, false] {
        let (len, shape, cross) = if start { (g.fade_in, g.in_shape, g.cross_in) } else { (g.fade_out, g.out_shape, g.cross_out) };
        if len <= Time::ZERO {
            continue;
        }
        let (x0, x1) = if start { (v.x(c.start), v.x(c.start + len)) } else { (v.x(c.end()), v.x(c.end() - len)) };
        let n = ((x1 - x0).abs() / 4.0).clamp(4.0, 60.0) as usize;
        let line: Vec<Pos2> =
            (0..=n).map(|i| i as f32 / n as f32).map(|k| pos2(x0 + (x1 - x0) * k, b.bottom() - shape.gain(k) * b.height())).collect();
        let mut m = Mesh::default();
        for (i, q) in line.iter().enumerate() {
            m.colored_vertex(pos2(q.x, b.top()), t.deep.gamma_multiply(0.55));
            m.colored_vertex(*q, t.deep.gamma_multiply(0.55));
            if i > 0 {
                let k = i as u32 * 2;
                m.add_triangle(k - 2, k - 1, k);
                m.add_triangle(k - 1, k, k + 1);
            }
        }
        pt.add(m);
        pt.add(Shape::line(line, Stroke::new(1.3, if cross { t.accent } else { t.text })));
    }

    let on = picked || hot;
    if r.width() > 26.0 {
        // The volume line, in decibels.
        if on || !c.volume.is_empty() || c.gain_db != 0.0 {
            let ink = if picked { t.accent } else { t.text.gamma_multiply(if hot { 0.9 } else { 0.55 }) };
            let cp = pt.with_clip_rect(r.intersect(pt.clip_rect()));
            let line: Vec<Pos2> = if c.volume.is_empty() {
                vec![pos2(r.left(), line_y(b, c.gain_db)), pos2(r.right(), line_y(b, c.gain_db))]
            } else {
                let (x0, x1) = (r.left().max(v.area.left() - 2.0), r.right().min(v.area.right() + 2.0));
                let mut xs: Vec<f32> = (0..=((x1 - x0) / 3.0).max(1.0) as usize).map(|i| x0 + i as f32 * 3.0).chain([x1]).collect();
                xs.extend(c.volume.keys.iter().map(|k| v.x(c.start + k.t)).filter(|x| *x > x0 && *x < x1));
                xs.sort_by(f32::total_cmp);
                xs.into_iter().map(|x| pos2(x, line_y(b, c.gain_db + c.line_db(v.t(x))))).collect()
            };
            cp.add(Shape::line(line, Stroke::new(1.3, ink)));
            for (i, k) in c.volume.keys.iter().enumerate() {
                let at = pos2(v.x(c.start + k.t), line_y(b, c.gain_db + k.v));
                let chosen = v.keys.contains(&KeyRef::Clip(c.id, i));
                cp.circle(at, 3.8, if chosen { t.accent } else { t.deep }, Stroke::new(1.4, if chosen { t.text } else { t.accent }));
            }
        }
    }
    if named && r.width() > 22.0 {
        let mut badge = String::new();
        if c.mute {
            badge += " muted";
        }
        if !c.effects.is_empty() {
            badge += " fx";
        }
        if (c.speed - 1.0).abs() > 1e-4 {
            badge += &format!(" {:.0}%", c.speed * 100.0);
        }
        if c.pitch != 0.0 {
            badge += &format!(" {:+.1}st", c.pitch);
        }
        if c.reverse {
            badge += &format!(" {}", ph::ARROW_LEFT);
        }
        if c.looped {
            badge += &format!(" {}", ph::REPEAT);
        }
        if c.group.is_some() {
            badge += &format!(" {}", ph::LINK_SIMPLE);
        }
        let ink = if t.dark { Color32::from_rgb(250, 247, 242) } else { t.text };
        let left = (if g.cross_in { in_x } else { r.left() }).max(v.area.left()) + if on && !g.cross_in { 13.0 } else { 5.0 };
        let room = r.right() - left - 6.0;
        let y = r.top() + STRIP / 2.0;
        let bw = if badge.is_empty() || room < 70.0 {
            0.0
        } else {
            pt.text(pos2(r.right() - 5.0, y), Align2::RIGHT_CENTER, badge.trim(), medium(10.0), ink).width() + 8.0
        };
        pt.text(pos2(left, y), Align2::LEFT_CENTER, fit_text(ui, &c.name, medium(10.5), room - bw), medium(10.5), ink);
    }
    let edge = if picked { Stroke::new(1.6, t.accent) } else { Stroke::new(1.0, mix(fill, t.text, if hot { 0.5 } else { 0.16 })) };
    pt.rect_stroke(r, 4, edge, StrokeKind::Inside);
    if on && r.width() > 26.0 {
        for (start, x) in [(true, v.x(c.start + c.fade_in.len)), (false, v.x(c.end() - c.fade_out.len))] {
            let x = if start { x.max(r.left() + 5.0) } else { x.min(r.right() - 5.0) };
            let at = Rect::from_center_size(pos2(x, r.top() + 6.0), vec2(8.0, 8.0));
            pt.rect(at, 2, t.text, Stroke::new(1.0, t.deep), StrokeKind::Outside);
        }
    }
}

/// Draws the pitch content of a clip. Returns false while it is being made.
#[allow(clippy::too_many_arguments)]
fn spectrogram(pt: &Painter, s: &Session, t: &Theme, c: &Clip, g: &Gate, src: &Arc<Source>, b: Rect, heard: bool) -> bool {
    let wake = s.waker();
    let Some(p) = src.picture(move || wake()) else { return false };
    let Some(path) = s.project().media.get(&c.media).map(|m| m.path.clone()) else { return false };
    let mut all = s.view.pictures.borrow_mut();
    if all.get(&path).is_none_or(|x| x.0 != t.dark) {
        let steps = if t.dark {
            [t.deep, mix(t.deep, t.bad, 0.55), t.accent, Color32::WHITE]
        } else {
            [Color32::WHITE, mix(Color32::WHITE, t.accent, 0.5), t.bad, Color32::BLACK]
        };
        let ink = |v: u8| {
            let x = v as f32 / 255.0 * 3.0;
            let i = (x as usize).min(2);
            mix(steps[i], steps[i + 1], x - i as f32)
        };
        let img = egui::ColorImage::new([p.width, p.height], p.px.iter().map(|v| ink(*v)).collect());
        all.insert(path.clone(), (t.dark, pt.ctx().load_texture("spectrogram", img, egui::TextureOptions::LINEAR)));
    }
    let Some((_, tex)) = all.get(&path) else { return false };
    let (v, len) = (&s.view, src.pcm.len() as f64 / src.pcm.rate as f64);
    let (x0, x1) = (b.left().max(pt.clip_rect().left()), b.right().min(pt.clip_rect().right()));
    let mut m = Mesh::with_texture(tex.id());
    let gain = db_to_gain(c.gain_db);
    let mut x = x0;
    while x < x1 {
        let to = (x + 6.0).min(x1);
        let place = |x: f32| {
            let a = c.offset.secs() + (v.t(x) - c.start).secs() * c.speed;
            let a = if c.looped { a.rem_euclid(len.max(1e-6)) } else { a };
            (if c.reverse { len - a } else { a }) as f32 / len.max(1e-6) as f32
        };
        let (u, mut w) = (place(x), place(to - 0.01));
        if (w - u).abs() > 0.5 {
            // A repeat begins inside this strip.
            w = u;
        }
        let level = (gain * db_to_gain(c.line_db(v.t(x))) * if g.silent { 1.0 } else { g.gain(c, v.t(x).max(c.start)) }).min(1.0).sqrt();
        let ink = Color32::WHITE.gamma_multiply(if heard { level } else { level * 0.35 });
        m.add_rect_with_uv(
            Rect::from_min_max(pos2(x, b.top()), pos2(to, b.bottom() - 1.0)),
            Rect::from_min_max(pos2(u, 0.0), pos2(w, 1.0)),
            ink,
        );
        x = to;
    }
    pt.add(m);
    true
}

/// Draws the sound as it will be heard, with gain and fades applied.
#[allow(clippy::too_many_arguments)]
fn wave(pt: &Painter, s: &Session, t: &Theme, c: &Clip, g: &Gate, src: &Arc<Source>, b: Rect, heard: bool) {
    let v = &s.view;
    let x0 = b.left().max(pt.clip_rect().left()).floor();
    let x1 = b.right().min(pt.clip_rect().right());
    if x1 <= x0 || b.height() < 4.0 {
        return;
    }
    let rate = src.pcm.rate as f64;
    let len = src.pcm.len() as f64;
    let split = src.peaks.len() > 1 && b.height() > 70.0;
    let rows = if split { 2 } else { 1 };
    let step = 1.0f32;
    let per_px = rate * c.speed / v.pps * step as f64;
    let fold = |a: f64| {
        let a = if c.looped { a.rem_euclid(len.max(1.0)) } else { a };
        if c.reverse { len - a } else { a }
    };
    let gain = db_to_gain(c.gain_db);
    let tall = |x: f32| {
        let y = if s.settings.wave_db { (1.0 + gain_to_db(x.abs()) / 54.0).max(0.0) } else { x.abs() };
        y.min(1.0) * x.signum()
    };
    for row in 0..rows {
        let h = b.height() / rows as f32;
        let mid = b.top() + h * (row as f32 + 0.5);
        let half = h * 0.5 - 1.0;
        let data = if row == 0 { &src.pcm.l[..] } else { src.pcm.right() };
        if per_px < 0.7 {
            // So close that single samples can be seen.
            let a = (c.offset.secs() + (v.t(x0) - c.start).secs() * c.speed) * rate;
            let n = ((x1 - x0) as f64 * per_px) as i64 + 3;
            let mut line = vec![];
            for i in 0..n {
                let k = a.floor() + i as f64;
                let x = v.x(c.start + Time::from_secs((k / rate - c.offset.secs()) / c.speed));
                let y = data.get(fold(k) as usize).copied().unwrap_or(0.0) * gain;
                line.push(pos2(x, mid - tall(y) * half));
            }
            pt.with_clip_rect(b.intersect(pt.clip_rect())).add(Shape::line(line, Stroke::new(1.2, t.tones[1])));
            continue;
        }
        let mut m = Mesh::default();
        let mut x = x0;
        while x < x1 {
            let at = v.t(x);
            let a = c.offset.secs() * rate + (at - c.start).secs() * c.speed * rate;
            let (p, q) = (fold(a), fold(a + per_px));
            let (p, q) = if p <= q { (p, q) } else { (q, p) };
            let peak = if per_px < 256.0 {
                let (i, j) = (p.max(0.0) as usize, (q.ceil().max(0.0) as usize).min(data.len()));
                let part = data.get(i..j.max(i)).unwrap_or(&[]);
                let far = part.iter().fold((0f32, 0f32), |m, v| (m.0.min(*v), m.1.max(*v)));
                let tone = src.peaks[row.min(src.peaks.len() - 1)].range(p, q);
                tone.map(|t| foley_dsp::analysis::Peak { min: far.0, max: far.1, ..t })
            } else if split || src.peaks.len() == 1 {
                src.peaks[row].range(p, q)
            } else {
                match (src.peaks[0].range(p, q), src.peaks[1].range(p, q)) {
                    (Some(a), Some(b)) => Some(foley_dsp::analysis::Peak {
                        min: a.min.min(b.min),
                        max: a.max.max(b.max),
                        rms: a.rms.max(b.rms),
                        tone: a.tone,
                    }),
                    (a, _) => a,
                }
            };
            if let Some(k) = peak {
                let level = gain * db_to_gain(c.line_db(at)) * g.gain(c, at.max(c.start)).max(if g.silent { 1.0 } else { 0.0 });
                let ink = if s.settings.wave_tint { t.tone(k.tone) } else { t.text };
                let ink = if heard { ink } else { mix(ink, t.deep, 0.7) };
                let (top, bot) = (mid - tall(k.max * level) * half, mid - tall(k.min * level) * half);
                let r = Rect::from_min_max(pos2(x, top.min(mid - 0.4)), pos2((x + step).min(x1), bot.max(mid + 0.4)));
                m.add_colored_rect(r, ink.gamma_multiply(0.62));
                let e = tall(k.rms * level) * half;
                m.add_colored_rect(Rect::from_min_max(pos2(x, (mid - e).max(r.top())), pos2(r.right(), (mid + e).min(r.bottom()))), ink);
            }
            x += step;
        }
        pt.add(m);
    }
}

fn lane_row(pt: &Painter, s: &Session, t: &Theme, p: &Project, tr: &Track, l: &Lane, r: Rect) {
    let v = &s.view;
    let sc = scale_of(p, tr.id, &l.target);
    pt.rect_filled(r, 0, mix(t.deep, t.base, 0.7));
    let y = |x: f32| r.bottom() - 4.0 - sc.unit(x) * (r.height() - 8.0);
    let ink = if l.on { t.track(tr.color) } else { t.line };
    let ink = if t.dark { mix(ink, Color32::WHITE, 0.25) } else { mix(ink, Color32::BLACK, 0.35) };
    if l.curve.is_empty() {
        let rest = resting(p, tr.id, &l.target);
        pt.hline(r.x_range(), y(rest), Stroke::new(1.2, ink.gamma_multiply(0.6)));
        pt.text(
            r.left_center() + vec2(12.0, -10.0),
            Align2::LEFT_CENTER,
            "Click to add a point. Draw freely with the Pen.",
            body(11.0),
            t.dim,
        );
        return;
    }
    let mut xs: Vec<f32> = (0..=(r.width() / 3.0) as usize).map(|i| r.left() + i as f32 * 3.0).collect();
    xs.extend(l.curve.keys.iter().map(|k| v.x(k.t)).filter(|x| r.x_range().contains(*x)));
    xs.sort_by(f32::total_cmp);
    let line: Vec<Pos2> = xs.into_iter().filter_map(|x| Some(pos2(x, y(l.curve.at(v.t(x))?)))).collect();
    pt.add(Shape::line(line, Stroke::new(1.6, ink)));
    for (i, k) in l.curve.keys.iter().enumerate() {
        let at = pos2(v.x(k.t), y(k.v));
        let chosen = v.keys.contains(&KeyRef::Lane(tr.id, l.target.clone(), i));
        pt.circle(at, 4.0, if chosen { t.accent } else { t.deep }, Stroke::new(1.5, if chosen { t.text } else { ink }));
    }
}

// ---- The pointer ----------------------------------------------------------

fn pointer(ui: &Ui, s: &mut Session, resp: &Response, rows: &[Row], hover: Option<Hit>) {
    let (mods, now, origin, pressed) =
        ui.input(|i| (i.modifiers, i.pointer.latest_pos(), i.pointer.press_origin(), i.pointer.primary_pressed()));
    if s.view.drag.is_none() {
        s.view.snapped = None;
        s.view.hint = None;
    }
    if let (Some(h), None) = (&hover, &s.view.drag) {
        ui.ctx().set_cursor_icon(cursor(s.tool, h, mods.alt));
    }
    // Selecting happens at once, not when the button comes up.
    if pressed
        && resp.contains_pointer()
        && let Some(h) = &hover
    {
        select(s, h, mods, now);
    }
    if resp.drag_started_by(egui::PointerButton::Middle) {
        s.view.drag = Some(Drag::Pan(s.view.left, s.view.scroll));
        s.view.from = origin.or(now).unwrap_or_default();
    } else if resp.drag_started_by(egui::PointerButton::Primary) {
        let from = origin.or(now).unwrap_or_default();
        let h = hit(s, rows, from);
        begin(s, h, from, mods, rows);
    }
    if resp.clicked()
        && let (Some(h), Some(pos)) = (&hover, now)
    {
        click(s, h, pos, mods, rows);
    }
    if resp.double_clicked()
        && let (Some(h), Some(pos)) = (&hover, now)
    {
        double(s, h, pos);
    }
    if resp.secondary_clicked()
        && let (Some(h), Some(pos)) = (hover, now)
    {
        if let Some(id) = clip_of(&h)
            && !s.sel.contains(&id)
        {
            s.sel = s.project().with_groups(&[id]);
        }
        if let Hit::Empty(t) | Hit::LaneLine(t, _) = &h {
            s.track = *t;
        }
        s.view.menu = (h, s.view.t(pos.x));
    }
    if let (Some(_), Some(pos)) = (&s.view.drag, now) {
        // Near the edges the view moves along.
        let a = s.view.area;
        let panning = matches!(s.view.drag, Some(Drag::Pan(..)));
        if !panning && (pos.x > a.right() - 14.0 || (pos.x < a.left() + 8.0 && s.view.left > 0.0)) {
            let d = if pos.x > a.right() - 14.0 { pos.x - a.right() + 14.0 } else { pos.x - a.left() - 8.0 };
            let step = (d.clamp(-60.0, 60.0) * 0.35) as f64 / s.view.pps;
            let before = s.view.left;
            s.view.left = (s.view.left + step).max(0.0);
            s.view.from.x -= ((s.view.left - before) * s.view.pps) as f32;
            ui.ctx().request_repaint();
        }
        carry(s, pos, mods, rows);
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            s.history.cancel_drag();
            s.view.drag = None;
        } else if !ui.input(|i| i.pointer.any_down()) {
            drop_it(s, pos);
        }
    }
}

fn clip_of(h: &Hit) -> Option<Id> {
    match h {
        Hit::Clip(i)
        | Hit::Edge(i, _)
        | Hit::FadeHandle(i, _)
        | Hit::Slope(i, _)
        | Hit::Line(i)
        | Hit::Key(KeyRef::Clip(i, _))
        | Hit::Join(i, _) => Some(*i),
        _ => None,
    }
}

fn cursor(tool: Tool, h: &Hit, alt: bool) -> CursorIcon {
    match (tool, h) {
        (Tool::Hand, _) => CursorIcon::Grab,
        (Tool::Razor, _) => CursorIcon::Text,
        (Tool::Range, _) => CursorIcon::Crosshair,
        (Tool::Pen, Hit::Clip(_) | Hit::Line(_) | Hit::LaneLine(..)) => CursorIcon::Crosshair,
        (_, Hit::Join(..)) => CursorIcon::ResizeColumn,
        (Tool::Slip | Tool::Slide, Hit::Clip(_) | Hit::Line(_)) => CursorIcon::ResizeHorizontal,
        (_, Hit::Edge(_, true)) => CursorIcon::ResizeWest,
        (_, Hit::Edge(_, false)) => CursorIcon::ResizeEast,
        (_, Hit::FadeHandle(..)) => CursorIcon::PointingHand,
        (_, Hit::Line(_)) if alt => CursorIcon::Crosshair,
        (_, Hit::Line(_) | Hit::Slope(..)) => CursorIcon::ResizeVertical,
        (_, Hit::Key(_)) => CursorIcon::Move,
        (_, Hit::LaneLine(..)) => CursorIcon::Crosshair,
        _ => CursorIcon::Default,
    }
}

fn select(s: &mut Session, h: &Hit, mods: egui::Modifiers, pos: Option<Pos2>) {
    if let Hit::Key(k) = h {
        if !s.view.keys.contains(k) {
            if !mods.command && !mods.shift {
                s.view.keys.clear();
            }
            s.view.keys.push(k.clone());
        }
        return;
    }
    s.view.keys.clear();
    s.view.gap = None;
    if let Some(id) = clip_of(h) {
        let all = s.project().with_groups(&[id]);
        if let Some((t, _)) = s.project().find(id) {
            s.track = s.project().tracks[t].id;
        }
        s.view.rack_of_track = false;
        if mods.command && matches!(h, Hit::Clip(_)) {
            if s.sel.contains(&id) { s.sel.retain(|i| !all.contains(i)) } else { s.sel.extend(all) }
        } else if mods.shift && matches!(h, Hit::Clip(_)) {
            s.sel.extend(all.into_iter().filter(|i| !s.sel.contains(i)).collect::<Vec<_>>());
        } else if !s.sel.contains(&id) {
            s.sel = all;
        }
    } else if let Hit::Empty(t) | Hit::LaneLine(t, _) = h {
        s.track = *t;
        let _ = pos;
    }
}

fn row_of(p: &Project, track: Id) -> Option<usize> {
    p.tracks.iter().filter(|t| t.kind == TrackKind::Audio).position(|t| t.id == track)
}

fn begin(s: &mut Session, h: Hit, from: Pos2, mods: egui::Modifiers, rows: &[Row]) {
    let p = s.project().clone();
    s.view.from = from;
    let one = |id: Id, sel: &[Id]| if sel.contains(&id) { sel.to_vec() } else { vec![id] };
    let drag = match (s.tool, h) {
        (Tool::Hand, _) => Drag::Pan(s.view.left, s.view.scroll),
        (Tool::Range, _) => Drag::Range(s.view.t(from.x)),
        (Tool::Razor, _) => return,
        (_, Hit::Key(k)) => Drag::Keys(if s.view.keys.contains(&k) { s.view.keys.clone() } else { vec![k.clone()] }, k),
        (Tool::Pen, Hit::Clip(id) | Hit::Line(id)) => Drag::Draw(KeyRefHome::Clip(id), vec![]),
        (Tool::Pen, Hit::LaneLine(t, l)) => Drag::Draw(KeyRefHome::Lane(t, l), vec![]),
        (_, Hit::LaneLine(t, l)) => Drag::LaneLine(t, l),
        (Tool::Slip, h) if clip_of(&h).is_some() => Drag::Slip(one(clip_of(&h).unwrap_or(0), &s.sel)),
        (Tool::Slide, h) if clip_of(&h).is_some() => Drag::Slide(clip_of(&h).unwrap_or(0)),
        (Tool::Stretch, Hit::Edge(id, start)) => Drag::Stretch(id, start),
        (Tool::Stretch, Hit::Join(id, _)) => Drag::Stretch(id, false),
        (Tool::Ripple, Hit::Edge(id, start)) => Drag::Trim { ids: vec![id], start, ripple: true },
        (Tool::Ripple, Hit::Join(id, _)) => Drag::Trim { ids: vec![id], start: false, ripple: true },
        (_, Hit::Join(a, b)) => Drag::Roll(a, b),
        (_, Hit::Edge(id, start)) => Drag::Trim { ids: one(id, &s.sel), start, ripple: false },
        (_, Hit::FadeHandle(id, start)) => Drag::Fade(id, start),
        (_, Hit::Slope(id, start)) => Drag::Bend(id, start),
        (_, Hit::Line(id)) if !mods.alt => Drag::Line(id),
        (_, Hit::Clip(_)) if mods.alt => Drag::Slip(s.sel.clone()),
        (_, Hit::Clip(id) | Hit::Line(id)) => {
            let row = p.find(id).and_then(|(t, _)| row_of(&p, p.tracks[t].id)).unwrap_or(0);
            let ids = if s.sel.contains(&id) { s.sel.clone() } else { vec![id] };
            Drag::Move { ids, row, copy: mods.command }
        }
        (_, Hit::Empty(_) | Hit::Nothing) => {
            if !mods.shift {
                s.sel.clear();
            }
            Drag::Box(from, s.sel.clone())
        }
    };
    let moving: Vec<Id> = match &drag {
        Drag::Move { ids, .. } | Drag::Trim { ids, .. } => ids.clone(),
        Drag::Stretch(i, _) | Drag::Slide(i) => vec![*i],
        Drag::Roll(a, b) => vec![*a, *b],
        _ => vec![],
    };
    s.view.targets = snap_targets(s, &moving);
    s.view.drag = Some(drag);
    let _ = rows;
}

fn snap_targets(s: &Session, moving: &[Id]) -> Vec<(Time, SnapTo)> {
    let p = s.project();
    let mut v = snap::targets(p, s.cursor, moving);
    if s.settings.snap_hits {
        for (_, c) in p.clips().filter(|(_, c)| !moving.contains(&c.id)) {
            v.extend(s.clip_hits(c).into_iter().map(|t| (t, SnapTo::Transient)));
        }
    }
    if let (Some(st), Some(vid)) = (&s.video, &p.video) {
        v.extend(st.cuts.iter().map(|c| (vid.start + vid.fps.at(*c as i64), SnapTo::Transient)));
    }
    v
}

/// The nearest thing to stick to. Shift turns snapping around while held.
fn stick(s: &mut Session, points: &[Time], shift: bool) -> Time {
    s.view.snapped = None;
    if s.settings.snap == shift {
        return Time::ZERO;
    }
    let reach = s.view.span(8.0);
    let p = s.project().clone();
    let mut list = s.view.targets.clone();
    for t in points {
        if s.settings.snap_beats {
            let b = p.tempo.beat();
            let n = ((*t - p.tempo.offset).0 as f64 / b.0 as f64).round() as i64;
            list.push((p.tempo.offset + Time(b.0 * n), SnapTo::Beat));
        }
    }
    let mut h = snap::snap(points, &list, reach);
    if h.is_none()
        && s.settings.snap_frames
        && let Some(t) = points.first()
    {
        let f = p.fps.round(*t);
        h = Some(snap::Hit { shift: f - *t, at: f, target: SnapTo::Frame });
    }
    s.view.snapped = h;
    h.map_or(Time::ZERO, |h| h.shift)
}

fn signed(p: &Project, clock: Clock, d: Time) -> String {
    let text = clock_text(p, if clock == Clock::Beats { Clock::Seconds } else { clock }, d.abs());
    format!("{}{text}", if d < Time::ZERO { "-" } else { "+" })
}

/// Applies the drag as far as it has come.
fn carry(s: &mut Session, pos: Pos2, mods: egui::Modifiers, rows: &[Row]) {
    let Some(mut d) = s.view.drag.take() else { return };
    let dx = pos.x - s.view.from.x;
    let dt = s.view.span(dx);
    let (clock, p) = (s.settings.clock, s.project().clone());
    let mut hint = None;
    match &mut d {
        Drag::Move { ids, row, copy } => {
            // Where the clips would be without any help from snapping.
            s.history.drag(|_| ());
            let base = s.project().clone();
            let mut points: Vec<Time> = ids.iter().filter_map(|i| base.clip(*i)).flat_map(|c| [c.start + dt, c.end() + dt]).collect();
            if s.settings.snap_peak
                && let [one] = ids[..]
                && let Some(t) = base.clip(one).and_then(|c| s.clip_peak(c))
            {
                points = vec![t + dt];
            }
            let dt = dt + stick(s, &points, mods.shift);
            let audio: Vec<Id> = base.tracks.iter().filter(|t| t.kind == TrackKind::Audio).map(|t| t.id).collect();
            let over = rows.iter().find(|r| pos.y >= r.top && pos.y < r.top + r.h);
            let below = rows.last().is_some_and(|r| pos.y > r.top + r.h + 6.0);
            let to = over.and_then(|r| audio.iter().position(|a| *a == r.id)).unwrap_or(*row);
            let (ids, copy, row) = (ids.clone(), *copy, *row as i32);
            s.history.drag(|p| {
                if copy {
                    p.duplicate(&ids, Time::ZERO);
                }
                let rows = if below {
                    // Below the last track a new one appears.
                    p.add_track(&p.free_name("Track"), TrackKind::Audio);
                    let n = p.tracks.iter().filter(|t| t.kind == TrackKind::Audio).count() as i32;
                    n - 1 - row
                } else {
                    to as i32 - row
                };
                p.move_clips(&ids, dt, rows);
            });
            if let Some(c) = s.project().clip(ids[0]) {
                hint = Some(format!("{}   {}", clock_text(&p, clock, c.start), signed(&p, clock, dt)));
            }
        }
        Drag::Trim { ids, start, ripple } => {
            s.history.drag(|_| ());
            let base = s.project().clone();
            let points: Vec<Time> =
                ids.iter().filter_map(|i| base.clip(*i)).map(|c| if *start { c.start } else { c.end() } + dt).take(1).collect();
            let dt = dt + if *ripple && *start { Time::ZERO } else { stick(s, &points, mods.shift) };
            let (ids, start, ripple) = (ids.clone(), *start, *ripple);
            s.history.drag(|p| {
                if ripple {
                    p.ripple_trim(ids[0], start, dt)
                } else if start {
                    p.trim_start(&ids, dt)
                } else {
                    p.trim_end(&ids, dt)
                }
            });
            if let Some(c) = s.project().clip(ids[0]) {
                hint = Some(format!("Length {}", clock_text(&p, clock, c.len)));
            }
        }
        Drag::Roll(a, b) => {
            let (a, b) = (*a, *b);
            s.history.drag(|_| ());
            let edge = s.project().clip(b).map(|c| c.start + dt);
            let dt = dt + stick(s, &edge.into_iter().collect::<Vec<_>>(), mods.shift);
            s.history.drag(|p| p.roll(a, b, dt));
            hint = s.project().clip(b).map(|c| clock_text(&p, clock, c.start));
        }
        Drag::Slip(ids) => {
            let ids = ids.clone();
            s.history.drag(|p| p.slip(&ids, dt));
            hint = s.project().clip(ids[0]).map(|c| format!("Starts at {} in the file", clock_text(&p, clock, c.offset)));
        }
        Drag::Slide(id) => {
            let id = *id;
            s.history.drag(|p| p.slide(id, dt));
            hint = s.project().clip(id).map(|c| clock_text(&p, clock, c.start));
        }
        Drag::Stretch(id, start) => {
            let (id, start) = (*id, *start);
            s.history.drag(|_| ());
            let Some(c) = s.project().clip(id).cloned() else { return };
            let dt = dt + stick(s, &[if start { c.start } else { c.end() } + dt], mods.shift);
            s.history.drag(|p| p.stretch(id, if start { c.len - dt } else { c.len + dt }, start));
            hint = s.project().clip(id).map(|c| format!("{:.1} %   {}", c.speed * 100.0, clock_text(&p, clock, c.len)));
        }
        Drag::Fade(id, start) => {
            let (id, start) = (*id, *start);
            let at = s.view.t(pos.x);
            let at = at + stick(s, &[at], mods.shift);
            s.history.drag(|p| {
                if let Some((a, b)) = p.span(&[id]) {
                    p.set_fade(id, start, if start { at - a } else { b - at });
                }
            });
            hint = s.project().clip(id).map(|c| {
                let f = if start { c.fade_in } else { c.fade_out };
                format!("{} {:.0} ms, {}", if start { "Fade in" } else { "Fade out" }, f.len.secs() * 1000.0, f.shape.name().to_lowercase())
            });
        }
        Drag::Bend(id, start) => {
            let (id, start) = (*id, *start);
            let bend = ((s.view.from.y - pos.y) / 45.0).clamp(-1.5, 1.5);
            s.history.drag(|p| {
                p.each_clip(&[id], |c| {
                    let f = if start { &mut c.fade_in } else { &mut c.fade_out };
                    let was = match f.shape {
                        Fall::Bend(b) => b,
                        Fall::Log => 1.0,
                        Fall::Exp => -1.0,
                        Fall::EqualPower => 0.4,
                        _ => 0.0,
                    };
                    f.shape = Fall::Bend((was + bend).clamp(-1.5, 1.5));
                })
            });
        }
        Drag::Line(id) => {
            let id = *id;
            let Some(row) = p.find(id).and_then(|(t, _)| rows.iter().find(|r| r.id == p.tracks[t].id && r.lane.is_none())) else { return };
            s.history.drag(|_| ());
            let Some(c) = s.project().clip(id).cloned() else { return };
            let b = body_rect(clip_rect(&s.view, row, &c));
            let fine = if mods.shift { 0.2 } else { 1.0 };
            let at = s.view.t(s.view.from.x);
            let was = c.gain_db + c.line_db(at);
            let db = y_db(b, line_y(b, was) + (pos.y - s.view.from.y) * fine);
            let change = ((db - was) * 10.0).round() / 10.0;
            let sel = if s.sel.contains(&id) { s.sel.clone() } else { vec![id] };
            s.history.drag(|p| {
                p.each_clip(&sel, |c| {
                    let t = at - c.start;
                    // Between two points only that stretch moves.
                    let i = c.volume.keys.partition_point(|k| k.t <= t);
                    if c.id == id && i > 0 && i < c.volume.keys.len() {
                        for k in &mut c.volume.keys[i - 1..=i] {
                            k.v = (k.v + change).clamp(MIN_DB, 24.0);
                        }
                    } else {
                        c.gain_db = (c.gain_db + change).clamp(MIN_DB, 24.0);
                    }
                })
            });
            hint = s.project().clip(id).map(|c| format!("{} dB", show_db((c.gain_db + c.line_db(at)) as f64)));
        }
        Drag::Keys(list, main) => {
            let (list, main) = (list.clone(), main.clone());
            let shift = mods.shift;
            let from = s.view.from;
            let v = View {
                left: s.view.left,
                pps: s.view.pps,
                scroll: s.view.scroll,
                area: s.view.area,
                lanes: s.view.lanes.clone(),
                ..View::default()
            };
            let mut text = String::new();
            s.history.drag(|p| {
                let rows = v.rows(p);
                // How far the point that is held moves decides for all.
                let (dv, sc) = match &main {
                    KeyRef::Clip(id, i) => {
                        let Some((t, _)) = p.find(*id) else { return };
                        let Some(row) = rows.iter().find(|r| r.id == p.tracks[t].id) else { return };
                        let Some(c) = p.clip(*id) else { return };
                        let b = body_rect(clip_rect(&v, row, c));
                        let was = c.gain_db + c.volume.keys.get(*i).map_or(0.0, |k| k.v);
                        (y_db(b, line_y(b, was) + pos.y - from.y) - was, Scale::Db)
                    }
                    KeyRef::Lane(id, target, i) => {
                        let Some(k) = lane_mut(p, *id, target).and_then(|c| c.keys.get(*i).copied()) else { return };
                        let sc = scale_of(p, *id, target);
                        (sc.value(sc.unit(k.v) - (pos.y - from.y) / (LANE - 8.0)) - k.v, sc)
                    }
                };
                for k in &list {
                    let (KeyRef::Clip(_, i) | KeyRef::Lane(_, _, i)) = k;
                    if let Some(c) = curve_mut(p, k)
                        && let Some(key) = c.keys.get(*i).copied()
                    {
                        // Shift holds the time, so only the level changes.
                        let v = match sc {
                            Scale::Param(q) => q.clamp(key.v + dv),
                            Scale::Pan => (key.v + dv).clamp(-1.0, 1.0),
                            Scale::Db => (key.v + dv).clamp(MIN_DB, 24.0),
                        };
                        c.move_key(*i, key.t + if shift { Time::ZERO } else { dt }, v);
                        if *k == main {
                            text = sc.text(v);
                        }
                    }
                }
            });
            hint = Some(text);
        }
        Drag::LaneLine(t, target) => {
            let (t, target) = (*t, target.clone());
            let sc = scale_of(&p, t, &target);
            let du = -(pos.y - s.view.from.y) / (LANE - 8.0);
            let at = s.view.t(s.view.from.x);
            let mut text = String::new();
            s.history.drag(|p| {
                let rest = resting(p, t, &target);
                if let Some(c) = lane_mut(p, t, &target) {
                    if c.is_empty() {
                        c.insert(at.max(Time::ZERO), rest);
                    }
                    let i = c.keys.partition_point(|k| k.t <= at);
                    let n = c.keys.len();
                    let part = if i > 0 && i < n {
                        i - 1..i + 1
                    } else if i == 0 {
                        0..1
                    } else {
                        n - 1..n
                    };
                    for k in &mut c.keys[part] {
                        k.v = sc.value(sc.unit(k.v) + du);
                        text = sc.text(k.v);
                    }
                }
            });
            hint = Some(text);
        }
        Drag::Draw(home, dots) => {
            let at = s.view.t(pos.x).max(Time::ZERO);
            let v = match home {
                KeyRefHome::Clip(id) => p.find(*id).and_then(|(t, _)| {
                    let row = rows.iter().find(|r| r.id == p.tracks[t].id && r.lane.is_none())?;
                    let c = p.clip(*id)?;
                    Some((at - c.start, y_db(body_rect(clip_rect(&s.view, row, c)), pos.y) - c.gain_db, Scale::Db))
                }),
                KeyRefHome::Lane(t, target) => {
                    let i = p.track(*t).and_then(|tr| tr.lanes.iter().position(|l| l.target == *target));
                    rows.iter().find(|r| r.id == *t && r.lane == i && i.is_some()).map(|r| {
                        let sc = scale_of(&p, *t, target);
                        (at, sc.value((r.top + r.h - 4.0 - pos.y) / (r.h - 8.0)), sc)
                    })
                }
            };
            if let Some((t, v, sc)) = v {
                dots.push((t, v));
                hint = Some(sc.text(v));
                let (home, dots) = (home.clone(), dots.clone());
                s.history.drag(|p| {
                    let c = match &home {
                        KeyRefHome::Clip(id) => p.clip_mut(*id).map(|c| &mut c.volume),
                        KeyRefHome::Lane(t, target) => lane_mut(p, *t, target),
                    };
                    if let Some(c) = c {
                        let (a, b) = dots.iter().fold((Time::MAX, -Time::MAX), |m, d| (m.0.min(d.0), m.1.max(d.0)));
                        c.keys.retain(|k| k.t < a || k.t > b);
                        let mut new = Curve::default();
                        dots.iter().for_each(|(t, v)| {
                            new.insert(*t, *v);
                        });
                        let range = new.keys.iter().fold((f32::MAX, f32::MIN), |m, k| (m.0.min(k.v), m.1.max(k.v)));
                        new.simplify(((range.1 - range.0) * 0.03).max(1e-3));
                        new.keys.iter().for_each(|k| {
                            c.insert(k.t, k.v);
                        });
                    }
                });
            }
        }
        Drag::Range(from) => {
            let at = s.view.t(pos.x).max(Time::ZERO);
            let from2 = *from;
            let a = from2 + stick(s, &[from2], mods.shift);
            let b = at + stick(s, &[at], mods.shift);
            s.range = if (a - b).abs() > s.view.span(2.0) { Some((a.min(b).max(Time::ZERO), a.max(b))) } else { None };
            hint = s.range.map(|r| format!("Length {}", clock_text(&p, clock, r.1 - r.0)));
        }
        Drag::Box(from, keep) => {
            let b = Rect::from_two_pos(*from, pos);
            let mut list = keep.clone();
            let mut keys = vec![];
            for r in rows {
                let Some(t) = p.track(r.id) else { continue };
                match r.lane {
                    None => list.extend(t.clips.iter().filter(|c| clip_rect(&s.view, r, c).intersects(b)).map(|c| c.id)),
                    Some(i) => {
                        let l = &t.lanes[i];
                        let sc = scale_of(&p, t.id, &l.target);
                        keys.extend(
                            l.curve
                                .keys
                                .iter()
                                .enumerate()
                                .filter(|(_, k)| b.contains(pos2(s.view.x(k.t), r.top + r.h - 4.0 - sc.unit(k.v) * (r.h - 8.0))))
                                .map(|(k, _)| KeyRef::Lane(t.id, l.target.clone(), k)),
                        );
                    }
                }
            }
            s.sel = p.with_groups(&list);
            s.view.keys = keys;
        }
        Drag::Pan(left, scroll) => {
            s.view.left = (*left - dx as f64 / s.view.pps).max(0.0);
            s.view.scroll = (*scroll - (pos.y - s.view.from.y)).max(0.0);
        }
        Drag::Scrub => {
            let at = s.view.t(pos.x).max(Time::ZERO);
            let at = if mods.shift { at + stick(s, &[at], !s.settings.snap) } else { at };
            s.scrub_to(at);
            hint = Some(clock_text(&p, clock, at));
        }
        Drag::LoopEdge(start) => {
            let start = *start;
            let at = s.view.t(pos.x).max(Time::ZERO);
            let at = at + stick(s, &[at], mods.shift);
            s.history.drag(|p| {
                if let Some((a, b)) = &mut p.loop_range {
                    if start { *a = at.min(*b - edit::SHORTEST) } else { *b = at.max(*a + edit::SHORTEST) }
                }
            });
            hint = Some(clock_text(&p, clock, at));
        }
        Drag::Marker(id) => {
            let id = *id;
            let at = s.view.t(pos.x).max(Time::ZERO);
            let mut list = std::mem::take(&mut s.view.targets);
            list.retain(|t| t.1 != SnapTo::Marker);
            s.view.targets = list;
            let at = at + stick(s, &[at], mods.shift);
            s.history.drag(|p| {
                p.markers.iter_mut().filter(|m| m.id == id).for_each(|m| m.t = at);
                p.markers.sort_by_key(|m| m.t);
            });
            hint = Some(clock_text(&p, clock, at));
        }
        Drag::RegionEdge(id, start) => {
            let (id, start) = (*id, *start);
            let at = s.view.t(pos.x).max(Time::ZERO);
            let at = at + stick(s, &[at], mods.shift);
            s.history.drag(|p| {
                for r in p.regions.iter_mut().filter(|r| r.id == id) {
                    if start { r.start = at.min(r.end - edit::SHORTEST) } else { r.end = at.max(r.start + edit::SHORTEST) }
                }
            });
            hint = Some(clock_text(&p, clock, at));
        }
        Drag::Height(id, was) => {
            let (id, h) = (*id, (*was + pos.y - s.view.from.y).clamp(34.0, 320.0));
            s.history.drag(|p| p.track_mut(id).map(|t| t.height = h));
        }
    }
    s.view.hint = hint;
    s.view.drag = Some(d);
}

fn drop_it(s: &mut Session, _pos: Pos2) {
    let Some(d) = s.view.drag.take() else { return };
    let name = match d {
        Drag::Move { copy: true, .. } => "Copy clips",
        Drag::Move { .. } => "Move clips",
        Drag::Trim { ripple: true, .. } => "Ripple trim",
        Drag::Trim { .. } => "Trim",
        Drag::Roll(..) => "Roll",
        Drag::Slip(_) => "Slip",
        Drag::Slide(_) => "Slide",
        Drag::Stretch(..) => "Stretch",
        Drag::Fade(..) => "Fade",
        Drag::Bend(..) => "Bend fade",
        Drag::Line(_) => "Clip volume",
        Drag::Keys(..) => "Move points",
        Drag::LaneLine(..) => "Automation",
        Drag::Draw(..) => "Draw",
        Drag::LoopEdge(_) => "Loop range",
        Drag::Marker(_) => "Move marker",
        Drag::RegionEdge(..) => "Region",
        Drag::Height(..) => "Track height",
        Drag::Range(_) | Drag::Box(..) | Drag::Pan(..) | Drag::Scrub => "Change",
    };
    s.history.finish_drag(name);
    s.view.snapped = None;
    s.view.hint = None;
}

fn click(s: &mut Session, h: &Hit, pos: Pos2, mods: egui::Modifiers, rows: &[Row]) {
    let at = s.view.t(pos.x).max(Time::ZERO);
    match (s.tool, h) {
        (Tool::Razor, _) => {
            s.view.targets = snap_targets(s, &[]);
            // Cutting at an existing edge makes no sense, so only other things attract.
            s.view.targets.retain(|t| t.1 != SnapTo::ClipEdge);
            let at = at + stick(s, &[at], mods.alt);
            let ids = if mods.shift { s.project().clips_at(at, None) } else { clip_of(h).into_iter().collect() };
            s.history.edit("Split", |p| p.split(&ids, at));
        }
        (Tool::Pen, Hit::Clip(id) | Hit::Line(id)) => add_key(s, *id, at, Some(pos), rows),
        (_, Hit::Line(id)) if mods.alt => add_key(s, *id, at, None, rows),
        (_, Hit::LaneLine(t, target)) => {
            let p = s.project().clone();
            let i = p.track(*t).and_then(|tr| tr.lanes.iter().position(|l| l.target == *target));
            if let Some(r) = rows.iter().find(|r| r.id == *t && r.lane == i && i.is_some()) {
                let sc = scale_of(&p, *t, target);
                let on_line = i.and_then(|i| p.track(*t)?.lanes[i].curve.at(at));
                let mut v = sc.value((r.top + r.h - 4.0 - pos.y) / (r.h - 8.0));
                if let Some(l) = on_line.filter(|l| (sc.unit(*l) - sc.unit(v)).abs() < 0.16) {
                    v = l;
                }
                let k = s.history.edit("Add point", |p| lane_mut(p, *t, target).map(|c| c.insert(at, v)));
                s.view.keys = k.map(|k| KeyRef::Lane(*t, target.clone(), k)).into_iter().collect();
            }
        }
        (_, Hit::Key(k)) if mods.alt => {
            s.view.keys = vec![k.clone()];
            s.view.delete_keys(&mut s.history);
        }
        (_, Hit::Empty(t)) => {
            if !mods.shift && !mods.command {
                s.sel.clear();
                s.range = None;
            }
            s.view.gap = s.project().gap_at(*t, at).map(|(a, b)| (*t, a, b));
            s.go_to(at);
        }
        (_, Hit::Nothing) => {
            s.sel.clear();
            s.go_to(at);
        }
        _ => {}
    }
}

fn add_key(s: &mut Session, id: Id, at: Time, pos: Option<Pos2>, rows: &[Row]) {
    let p = s.project().clone();
    let Some(c) = p.clip(id) else { return };
    let v = match pos {
        Some(pos) => {
            let row = p.find(id).and_then(|(t, _)| rows.iter().find(|r| r.id == p.tracks[t].id && r.lane.is_none()));
            let line = c.line_db(at);
            let y = row.map(|r| y_db(body_rect(clip_rect(&s.view, r, c)), pos.y) - c.gain_db).unwrap_or(line);
            if (y - line).abs() < 3.0 { line } else { y }
        }
        None => c.line_db(at),
    };
    let t = at - c.start;
    let k = s.history.edit("Add volume point", |p| p.clip_mut(id).map(|c| c.volume.insert(t, v)));
    s.view.keys = k.map(|k| KeyRef::Clip(id, k)).into_iter().collect();
}

fn double(s: &mut Session, h: &Hit, _pos: Pos2) {
    match h {
        // Goes through the shapes, as a double-click on a fade does elsewhere.
        Hit::FadeHandle(id, start) | Hit::Slope(id, start) => s.history.edit("Fade shape", |p| {
            p.each_clip(&[*id], |c| {
                let f = if *start { &mut c.fade_in } else { &mut c.fade_out };
                let i = Fall::NAMED.iter().position(|n| n.0 == f.shape).map_or(0, |i| i + 1);
                f.shape = Fall::NAMED[i % Fall::NAMED.len()].0;
            })
        }),
        Hit::Line(id) => s.history.edit("Reset clip volume", |p| {
            p.each_clip(&[*id], |c| {
                c.gain_db = 0.0;
            })
        }),
        Hit::Key(k) => {
            // Between a straight and a smooth way to the next point.
            let (KeyRef::Clip(_, i) | KeyRef::Lane(_, _, i)) = k;
            s.history.edit("Point shape", |p| {
                if let Some(key) = curve_mut(p, k).and_then(|c| c.keys.get_mut(*i)) {
                    key.travel = match key.travel {
                        Travel::Linear => Travel::EASE,
                        Travel::Bezier { .. } => Travel::Hold,
                        Travel::Hold => Travel::Linear,
                    };
                }
            });
        }
        Hit::Clip(id) => {
            if let Some((a, b)) = s.project().span(&[*id]) {
                s.range = Some((a, b));
            }
        }
        _ => {}
    }
}

// ---- Menus ----------------------------------------------------------------

/// A menu line with its shortcut.
pub fn item(ui: &mut Ui, s: &mut Session, a: Action) {
    let key = s.keys.of(a).unwrap_or_default();
    let b = egui::Button::new(a.name()).shortcut_text(key).frame_when_inactive(false);
    if ui.add(b).clicked() {
        s.run(a);
        ui.close();
    }
}

fn menu(s: &mut Session, resp: &Response, t: &Theme) {
    resp.context_menu(|ui| {
        ui.set_min_width(230.0);
        let (h, at) = s.view.menu.clone();
        use Action::*;
        if let Some(id) = clip_of(&h) {
            if let Hit::FadeHandle(_, start) | Hit::Slope(_, start) = h {
                for (shape, name) in Fall::NAMED {
                    if ui.button(name).clicked() {
                        s.history.edit("Fade shape", |p| {
                            p.each_clip(&[id], |c| if start { c.fade_in.shape = shape } else { c.fade_out.shape = shape })
                        });
                        ui.close();
                    }
                }
                return;
            }
            ui.menu_button("Add effect", |ui| {
                effect_menu(ui, |kind| {
                    let sel = s.sel.clone();
                    s.history.edit("Add effect", |p| {
                        sel.iter().for_each(|i| {
                            p.add_effect(edit::Rack::Clip(*i), kind);
                        })
                    });
                })
            });
            ui.horizontal(|ui| {
                ui.label("Gain");
                let mut v = s.project().clip(id).map_or(0.0, |c| c.gain_db);
                if widgets::db_field(ui, &mut v, 24.0).changed() {
                    let sel = s.sel.clone();
                    s.live(widgets::held(ui), "Clip gain", |p| p.each_clip(&sel, |c| c.gain_db = v));
                }
            });
            [Normalize, MatchLoudness, MuteClip].into_iter().for_each(|a| item(ui, s, a));
            ui.separator();
            [Split, Crossfade, Reverse, Loop, Variation, Similar].into_iter().for_each(|a| item(ui, s, a));
            ui.menu_button("Speed and pitch", |ui| {
                for (n, x) in [("Half speed", 0.5), ("75 %", 0.75), ("125 %", 1.25), ("Double speed", 2.0)] {
                    if ui.button(n).clicked() {
                        let sel = s.sel.clone();
                        s.history.edit("Speed", |p| sel.iter().for_each(|i| p.set_speed(*i, x)));
                        ui.close();
                    }
                }
                item(ui, s, KeepPitch);
                item(ui, s, ResetSpeed);
            });
            ui.menu_button("Find in the sound", |ui| {
                [HitsToMarkers, SplitHits, RemoveSilence, FindTempo, PeakToPlayhead].into_iter().for_each(|a| item(ui, s, a))
            });
            item(ui, s, Duck);
            ui.menu_button("Colour", |ui| {
                ui.horizontal(|ui| {
                    for i in 0..8u8 {
                        let (r, q) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
                        ui.painter().rect_filled(r, 4, t.track(i));
                        if q.clicked() {
                            let sel = s.sel.clone();
                            s.history.edit("Clip colour", |p| p.each_clip(&sel, |c| c.color = Some(i)));
                            ui.close();
                        }
                    }
                });
            });
            ui.separator();
            [Bounce, Merge, Cut, Copy, CopyEffects, PasteEffects, Group, Ungroup, Delete, RippleDelete]
                .into_iter()
                .for_each(|a| item(ui, s, a));
        } else {
            item(ui, s, Import);
            item(ui, s, Paste);
            if let Hit::Empty(t) = h
                && s.project().gap_at(t, at).is_some()
                && ui.button("Close this gap").clicked()
            {
                s.history.edit("Close gap", |p| p.close_gap(t, at));
                ui.close();
            }
            if ui.button("Insert one second here").clicked() {
                s.history.edit("Insert time", |p| p.insert_space(at, Time::from_secs(1.0)));
                ui.close();
            }
            ui.separator();
            [AddTrack, AddBus, AddMarker, SelectAll, CloseGaps].into_iter().for_each(|a| item(ui, s, a));
        }
    });
}

/// All effects, by group.
pub fn effect_menu(ui: &mut Ui, mut add: impl FnMut(&str)) {
    let mut groups: Vec<&str> = vec![];
    foley_dsp::specs().iter().for_each(|s| {
        if !groups.contains(&s.group) {
            groups.push(s.group)
        }
    });
    for g in groups {
        ui.menu_button(g, |ui| {
            for e in foley_dsp::specs().iter().filter(|s| s.group == g) {
                if ui.button(e.name).on_hover_text(e.help).clicked() {
                    add(e.kind);
                    ui.close();
                }
            }
        });
    }
    let more = foley_dsp::more();
    if !more.is_empty() {
        ui.menu_button("Plugins", |ui| {
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                for e in more {
                    if ui.button(e.name).on_hover_text(e.help).clicked() {
                        add(e.kind);
                        ui.close();
                    }
                }
            });
        });
    }
}

// ---- Dropping files -------------------------------------------------------

fn drops(ui: &Ui, s: &mut Session, t: &Theme, rows: &[Row], resp: &Response) {
    let (hovering, dropped, pos, shift) = ui.input(|i| {
        let files: Vec<PathBuf> = i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect();
        (!i.raw.hovered_files.is_empty(), files, i.pointer.latest_pos(), i.modifiers.shift)
    });
    let inner = resp.dnd_hover_payload::<Paths>().is_some();
    let outer = s.view.drop_at;
    let pos = outer.or(pos).unwrap_or(s.view.area.center());
    if (hovering || inner || outer.is_some()) && s.view.area.contains(pos) {
        if s.view.targets.is_empty() {
            s.view.targets = snap_targets(s, &[]);
        }
        let list = resp.dnd_hover_payload::<Paths>().map(|p| p.0.clone()).unwrap_or_default();
        let (track, at) = landing(s, rows, pos, shift);
        let row = rows.iter().find(|r| Some(r.id) == track && r.lane.is_none());
        let (top, h) = row.map_or((rows.last().map_or(s.view.area.top(), |r| r.top + r.h), 60.0), |r| (r.top, r.h));
        let pt = ui.painter().with_clip_rect(s.view.area);
        let mut x = s.view.x(at);
        for p in if list.is_empty() { vec![PathBuf::new()] } else { list } {
            let src = s.pool.get(&p).cloned();
            let len = src.as_ref().map_or(1.0, |s| s.pcm.len() as f64 / s.pcm.rate as f64);
            let r = Rect::from_min_size(pos2(x, top + 1.0), vec2((len * s.view.pps) as f32, h - 3.0));
            pt.rect(r, 4, t.accent.gamma_multiply(0.18), Stroke::new(1.5, t.accent), StrokeKind::Inside);
            if let Some(src) = src {
                let mut m = Mesh::default();
                let mut px = r.left().max(s.view.area.left());
                while px < r.right().min(s.view.area.right()) {
                    let k = ((px - r.left()) as f64 / s.view.pps) * src.pcm.rate as f64;
                    if let Some(q) = src.peaks[0].range(k, k + src.pcm.rate as f64 / s.view.pps) {
                        let y = r.center().y;
                        m.add_colored_rect(
                            Rect::from_min_max(pos2(px, y - q.max * r.height() * 0.48), pos2(px + 1.0, y - q.min * r.height() * 0.48)),
                            t.accent,
                        );
                    }
                    px += 1.0;
                }
                pt.add(m);
            }
            x = r.right();
        }
        s.view.hint = Some(clock_text(s.project(), s.settings.clock, at));
        ui.ctx().request_repaint();
    }
    let mut files = dropped;
    if let Some(p) = resp.dnd_release_payload::<Paths>() {
        files.extend(p.0.iter().cloned());
    }
    if !files.is_empty() {
        let to = if s.view.area.contains(pos) {
            let (track, at) = landing(s, rows, pos, shift);
            match track {
                Some(track) => Place::Track { track, at, peak: s.settings.snap_peak },
                None => Place::NewTracks { at },
            }
        } else {
            Place::Bin
        };
        s.view.targets.clear();
        s.view.snapped = None;
        s.view.hint = None;
        s.import(files, to);
    }
}

/// Track and time for something let go at a place on screen.
fn landing(s: &mut Session, rows: &[Row], pos: Pos2, shift: bool) -> (Option<Id>, Time) {
    let at = s.view.t(pos.x).max(Time::ZERO);
    let at = at + stick(s, &[at], shift);
    let track = rows.iter().find(|r| pos.y >= r.top && pos.y < r.top + r.h).map(|r| r.id);
    (track.filter(|t| s.project().track(*t).is_some_and(|t| t.kind == TrackKind::Audio)), at)
}

/// Lets a file dropped from another program land where the pointer is.
pub fn drop_files(s: &mut Session, files: Vec<PathBuf>, pos: Pos2) {
    if files.is_empty() {
        return s.complain("These files are not on this computer.");
    }
    let p = s.project().clone();
    let rows = s.view.rows(&p);
    let to = if s.view.area.contains(pos) {
        s.view.targets = snap_targets(s, &[]);
        let (track, at) = landing(s, &rows, pos, false);
        track.map_or(Place::NewTracks { at }, |track| Place::Track { track, at, peak: s.settings.snap_peak })
    } else {
        Place::Bin
    };
    s.view.targets.clear();
    s.import(files, to);
}

// ---- Everything around the clips ------------------------------------------

fn overlays(pt: &Painter, s: &Session, t: &Theme, p: &Project) {
    let (v, a) = (&s.view, s.view.area);
    if let Some((x, y)) = s.range {
        let r = Rect::from_min_max(pos2(v.x(x), a.top()), pos2(v.x(y), a.bottom()));
        pt.rect_filled(r, 0, t.accent.gamma_multiply(0.10));
        for x in [r.left(), r.right()] {
            pt.vline(x, a.y_range(), Stroke::new(1.0, t.accent.gamma_multiply(0.7)));
        }
    }
    for m in &p.markers {
        pt.vline(v.x(m.t), a.y_range(), Stroke::new(1.0, mark_color(t, m.color).gamma_multiply(0.45)));
    }
    if let Some(Drag::Box(from, _)) = &v.drag
        && let Some(pos) = pt.ctx().pointer_latest_pos()
    {
        pt.rect(Rect::from_two_pos(*from, pos), 2, t.accent.gamma_multiply(0.10), Stroke::new(1.0, t.accent), StrokeKind::Inside);
    }
    if let Some(h) = v.snapped {
        pt.vline(v.x(h.at), a.y_range(), Stroke::new(1.4, t.tones[2]));
    }
}

pub fn mark_color(t: &Theme, i: u8) -> Color32 {
    if i == 0 { t.tones[2] } else { t.track(i - 1) }
}

fn ruler(ui: &mut Ui, s: &mut Session, t: &Theme, p: &Project, r: Rect, motion: f32) {
    let pt = ui.painter().with_clip_rect(r);
    pt.rect_filled(r, 0, t.base);
    let top = Rect::from_min_size(r.min, vec2(r.width(), RULER));
    let marks = Rect::from_min_size(pos2(r.left(), top.bottom()), vec2(r.width(), MARKS));
    let bands = Rect::from_min_size(pos2(r.left(), marks.bottom() - 3.0), vec2(r.width(), MARKS));
    let step = grid_step(p, &s.view, s.settings.clock);
    for l in lines(p, &s.view, s.settings.clock) {
        let x = s.view.x(l);
        if l < Time::ZERO {
            continue;
        }
        pt.vline(x, top.top() + 13.0..=top.bottom(), Stroke::new(1.0, t.dim));
        pt.text(pos2(x + 4.0, top.top() + 9.0), Align2::LEFT_CENTER, clock_text(p, s.settings.clock, l), mono(10.0), t.dim);
        for k in 1..5 {
            let x = s.view.x(l + Time(step.0 * k / 5));
            pt.vline(x, top.bottom() - 4.0..=top.bottom(), Stroke::new(1.0, t.line));
        }
    }
    // Loop range.
    if let Some((a, b)) = p.loop_range {
        let ink = if p.looping { t.accent } else { t.dim.gamma_multiply(0.6) };
        let bar = Rect::from_min_max(pos2(s.view.x(a), top.bottom() - 6.0), pos2(s.view.x(b), top.bottom() - 1.0));
        pt.rect_filled(bar, 2, ink.gamma_multiply(if p.looping { 0.9 } else { 0.5 }));
        for (start, x) in [(true, bar.left()), (false, bar.right())] {
            let q = ui.interact(
                Rect::from_center_size(pos2(x, bar.center().y), vec2(12.0, 12.0)).intersect(r),
                ui.scope_id().with(("loop", start)),
                Sense::drag(),
            );
            if q.drag_started() {
                s.view.from = pos2(x, bar.center().y);
                s.view.targets = snap_targets(s, &[]);
                s.view.drag = Some(Drag::LoopEdge(start));
            }
            q.on_hover_and_drag_cursor(CursorIcon::ResizeHorizontal);
        }
    }
    let scrub = ui.interact(
        Rect::from_min_max(top.min, pos2(top.right(), top.bottom() - 7.0)),
        ui.scope_id().with("ruler"),
        Sense::click_and_drag(),
    );
    scrub.widget_info(|| WidgetInfo::labeled(Role::Group, true, "Ruler"));
    if let Some(pos) = scrub.interact_pointer_pos() {
        if scrub.is_pointer_button_down_on() && s.view.drag.is_none() {
            s.view.targets = snap_targets(s, &[]);
            s.view.from = pos;
            s.view.drag = Some(Drag::Scrub);
        }
        if scrub.clicked() {
            let at = s.view.t(pos.x);
            if s.playing { s.go_to(at) } else { s.scrub_to(at) }
        }
    }
    // Markers and regions.
    pt.rect_filled(Rect::from_min_max(marks.min, pos2(r.right(), r.bottom() - motion)), 0, mix(t.base, t.deep, 0.5));
    for g in &p.regions {
        let q = Rect::from_min_max(pos2(s.view.x(g.start), bands.top() + 2.0), pos2(s.view.x(g.end), bands.bottom() - 2.0));
        let ink = t.track(g.color);
        pt.rect_filled(q, 3, ink.gamma_multiply(0.55));
        let name = fit_text(ui, &g.name, body(10.5), q.width() - 10.0);
        pt.text(pos2(q.left().max(marks.left()) + 5.0, q.center().y), Align2::LEFT_CENTER, name, body(10.5), t.text);
        let all = ui.interact(q.intersect(bands), ui.scope_id().with(("region", g.id)), Sense::click());
        if all.clicked() {
            s.range = Some((g.start, g.end));
        }
        region_menu(&all, s, g);
        for (start, x) in [(true, q.left()), (false, q.right())] {
            let e = ui.interact(
                Rect::from_center_size(pos2(x, q.center().y), vec2(8.0, MARKS)).intersect(bands),
                ui.scope_id().with(("region edge", g.id, start)),
                Sense::drag(),
            );
            if e.drag_started() {
                s.view.targets = snap_targets(s, &[]);
                s.view.from = q.center();
                s.view.drag = Some(Drag::RegionEdge(g.id, start));
            }
            e.on_hover_and_drag_cursor(CursorIcon::ResizeHorizontal);
        }
    }
    let mut free = f32::MIN;
    for m in &p.markers {
        let x = s.view.x(m.t);
        if x < marks.left() - 8.0 || x > marks.right() + 8.0 {
            continue;
        }
        let ink = mark_color(t, m.color);
        let c = pos2(x, marks.center().y);
        pt.add(Shape::convex_polygon(
            vec![c + vec2(-5.0, -7.0), c + vec2(5.0, -7.0), c + vec2(5.0, 2.0), c + vec2(0.0, 8.0), c + vec2(-5.0, 2.0)],
            ink,
            Stroke::NONE,
        ));
        if let Some((id, text)) = &mut s.view.rename_mark
            && *id == m.id
        {
            let box_id = ui.scope_id().with("mark name");
            let e =
                ui.put(Rect::from_min_size(pos2(x + 6.0, marks.top()), vec2(110.0, MARKS)), egui::TextEdit::singleline(text).id(box_id));
            e.request_focus();
            if e.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let (id, text) = (*id, text.clone());
                s.history.edit("Name marker", |p| p.markers.iter_mut().filter(|m| m.id == id).for_each(|m| m.name = text.clone()));
                s.view.rename_mark = None;
            }
        } else if x > free {
            free = pt.text(c + vec2(8.0, 0.0), Align2::LEFT_CENTER, &m.name, body(10.5), t.text).right() + 4.0;
        }
        let q = ui.interact(
            Rect::from_center_size(c, vec2(13.0, MARKS)).intersect(marks),
            ui.scope_id().with(("marker", m.id)),
            Sense::click_and_drag(),
        );
        q.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Marker {}", m.name)));
        if q.drag_started() {
            s.view.targets = snap_targets(s, &[]);
            s.view.from = c;
            s.view.drag = Some(Drag::Marker(m.id));
        }
        if q.double_clicked() {
            s.view.rename_mark = Some((m.id, m.name.clone()));
        } else if q.clicked() {
            s.go_to(m.t);
        }
        marker_menu(&q, s, t, m);
        q.on_hover_text(format!("{}\nDrag to move, double-click to rename", m.name));
    }
    let blank = ui.interact(marks, ui.scope_id().with("marks"), Sense::click());
    if blank.double_clicked()
        && let Some(pos) = blank.interact_pointer_pos()
    {
        let at = p.fps.round(s.view.t(pos.x));
        s.history.edit("Add marker", |p| p.add_marker(at, ""));
    }
    // How much the picture moves, with its cuts.
    if motion > 0.0 {
        let m = Rect::from_min_max(pos2(r.left(), r.bottom() - motion), r.max);
        pt.rect_filled(m, 0, t.deep);
        pt.hline(m.x_range(), m.bottom() - 0.5, Stroke::new(1.0, t.line));
        if let (Some(st), Some(vid)) = (&s.video, &p.video) {
            if st.motion.is_empty() {
                let text = format!("Preparing the picture… {} of {} frames", st.seen, st.preview.total);
                pt.text(m.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, text, body(11.0), t.dim);
            } else {
                let top = st.motion.iter().enumerate().filter(|(i, _)| !st.cuts.contains(i)).map(|(_, v)| *v).fold(0.02, f32::max);
                let mut mesh = Mesh::default();
                let mut x = m.left();
                while x < m.right() {
                    let (a, b) = (vid.fps.frame_at(s.view.t(x) - vid.start), vid.fps.frame_at(s.view.t(x + 2.0) - vid.start));
                    if a >= 0 && (a as usize) < st.motion.len() {
                        let b = (b as usize + 1).min(st.motion.len());
                        let v = st.motion[a as usize..b.max(a as usize + 1)].iter().copied().fold(0.0, f32::max) / top;
                        mesh.add_colored_rect(
                            Rect::from_min_max(
                                pos2(x, m.bottom() - 2.0 - v.min(1.0) * (m.height() - 5.0)),
                                pos2(x + 2.0, m.bottom() - 1.0),
                            ),
                            t.good.gamma_multiply(0.65),
                        );
                    }
                    x += 2.0;
                }
                pt.add(mesh);
                for c in &st.cuts {
                    pt.vline(s.view.x(vid.start + vid.fps.at(*c as i64)), m.y_range(), Stroke::new(1.5, t.text));
                }
            }
        }
        let q = ui.interact(m, ui.scope_id().with("motion"), Sense::click());
        if q.clicked()
            && let Some(pos) = q.interact_pointer_pos()
        {
            s.go_to(s.view.t(pos.x));
        }
        q.on_hover_text("How much the picture moves. White lines are cuts; clips snap to them.");
    }
}

fn marker_menu(q: &Response, s: &mut Session, t: &Theme, m: &Marker) {
    q.context_menu(|ui| {
        if ui.button("Rename").clicked() {
            s.view.rename_mark = Some((m.id, m.name.clone()));
            ui.close();
        }
        ui.horizontal(|ui| {
            for i in 0..7u8 {
                let (r, q) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                ui.painter().rect_filled(r, 4, mark_color(t, i));
                if q.clicked() {
                    s.history.edit("Marker colour", |p| p.markers.iter_mut().filter(|x| x.id == m.id).for_each(|x| x.color = i));
                    ui.close();
                }
            }
        });
        if ui.button("Delete").clicked() {
            s.history.edit("Delete marker", |p| p.markers.retain(|x| x.id != m.id));
            ui.close();
        }
    });
}

fn region_menu(q: &Response, s: &mut Session, g: &Region) {
    q.context_menu(|ui| {
        let mut name = g.name.clone();
        if ui.text_edit_singleline(&mut name).accessible_name("Region name").changed() {
            s.live(true, "Name region", |p| p.regions.iter_mut().filter(|x| x.id == g.id).for_each(|x| x.name = name.clone()));
        }
        if ui.button("Loop this region").clicked() {
            s.history.edit("Loop region", |p| (p.loop_range, p.looping) = (Some((g.start, g.end)), true));
            ui.close();
        }
        if ui.button("Delete").clicked() {
            s.history.edit("Delete region", |p| p.regions.retain(|x| x.id != g.id));
            ui.close();
        }
    });
}

fn corner(ui: &mut Ui, s: &mut Session, t: &Theme, r: Rect) {
    ui.painter().rect_filled(r, 0, t.base);
    let mut ui =
        ui.new_child(UiBuilder::new().max_rect(r.shrink2(vec2(8.0, 4.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    if widgets::icon(&mut ui, t, ph::PLUS, &s.keys.hint(Action::AddTrack), false).clicked() {
        s.run(Action::AddTrack);
    }
    if widgets::icon(&mut ui, t, ph::TREE_STRUCTURE, &s.keys.hint(Action::AddBus), false).clicked() {
        s.run(Action::AddBus);
    }
    ui.label(egui::RichText::new(format!("{} tracks", s.project().tracks.len())).color(t.dim).size(11.0));
}

fn headers(ui: &mut Ui, s: &mut Session, t: &Theme, p: &Project, rows: &[Row], area: Rect) {
    ui.painter().rect_filled(area, 0, t.base);
    for row in rows {
        let r = Rect::from_min_size(pos2(area.left(), row.top), vec2(area.width(), row.h));
        if !r.intersects(area) {
            continue;
        }
        let Some(tr) = p.track(row.id) else { continue };
        let mut ui = ui.new_child(UiBuilder::new().id_salt(("head", row.id, row.lane)).max_rect(r));
        ui.set_clip_rect(area.intersect(r));
        match row.lane {
            Some(i) => lane_head(&mut ui, s, t, p, tr, i, r),
            None => track_head(&mut ui, s, t, p, tr, r),
        }
        ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, t.line));
    }
    ui.painter().vline(area.right() - 0.5, area.y_range(), Stroke::new(1.0, t.line));
}

fn lane_head(ui: &mut Ui, s: &mut Session, t: &Theme, p: &Project, tr: &Track, i: usize, r: Rect) {
    ui.painter().rect_filled(r, 0, mix(t.base, t.deep, 0.35));
    let l = &tr.lanes[i];
    let mut ui =
        ui.new_child(UiBuilder::new().max_rect(r.shrink2(vec2(20.0, 4.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let name = target_name(p, tr.id, &l.target);
    ui.label(egui::RichText::new(fit_text(&ui, &name, body(11.5), 110.0)).size(11.5)).on_hover_text(&name);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if widgets::icon(ui, t, ph::X, "Remove this automation", false).clicked() {
            s.history.edit("Remove automation", |p| p.track_mut(tr.id).map(|t| t.lanes.remove(i)));
        }
        if widgets::icon(ui, t, if l.on { ph::EYE } else { ph::EYE_SLASH }, "Use this automation", false).clicked() {
            s.history.edit("Automation on or off", |p| p.track_mut(tr.id).map(|t| t.lanes[i].on ^= true));
        }
    });
}

/// Adds automation for something, or shows it when it is there.
pub fn add_lane(s: &mut Session, track: Id, target: Target) {
    s.view.lanes.insert(track);
    s.history.edit("Add automation", |p| {
        if let Some(t) = p.track_mut(track)
            && t.lane(&target).is_none()
        {
            t.lanes.push(Lane { target, curve: Curve::default(), on: true });
        }
    });
}

fn lane_menu(ui: &mut Ui, s: &mut Session, tr: &Track) {
    let mut pick = None;
    for (n, x) in [("Volume", Target::Volume), ("Pan", Target::Pan)] {
        if ui.button(n).clicked() {
            pick = Some(x);
        }
    }
    for e in &tr.effects {
        let Some(sp) = spec(&e.kind) else { continue };
        ui.menu_button(sp.name, |ui| {
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for q in &sp.params {
                    if ui.button(q.name).clicked() {
                        pick = Some(Target::Effect { effect: e.id, param: q.id.into() });
                    }
                }
            });
        });
    }
    if let Some(x) = pick {
        add_lane(s, tr.id, x);
        ui.close();
    }
}

fn track_head(ui: &mut Ui, s: &mut Session, t: &Theme, p: &Project, tr: &Track, r: Rect) {
    let picked = s.track == tr.id;
    let back = ui.interact(r, ui.scope_id().with("back"), Sense::click());
    back.widget_info(|| WidgetInfo::selected(Role::Group, true, picked, format!("Track {}", tr.name)));
    if back.clicked() || back.secondary_clicked() {
        s.track = tr.id;
        s.view.rack_of_track = true;
    }
    ui.painter().rect_filled(r, 0, if picked { t.raised } else { t.base });
    ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(4.0, r.height())), 0, t.track(tr.color));
    track_menu(&back, s, t, tr);

    let level = s.levels.get(&tr.id).copied().unwrap_or_default();
    widgets::meter(
        ui,
        t,
        Rect::from_min_max(pos2(r.right() - 13.0, r.top() + 4.0), pos2(r.right() - 4.0, r.bottom() - 5.0)),
        level,
        ui.scope_id().with("meter"),
    );

    let inner = Rect::from_min_max(r.min + vec2(10.0, 4.0), pos2(r.right() - 17.0, r.bottom() - 3.0));
    let mut ui = ui.new_child(UiBuilder::new().max_rect(inner));
    ui.spacing_mut().item_spacing = vec2(4.0, 3.0);
    ui.horizontal(|ui| {
        ui.set_height(19.0);
        if let Some((id, text)) = &mut s.view.rename
            && *id == tr.id
        {
            let e = ui.add(egui::TextEdit::singleline(text).desired_width(110.0)).accessible_name("Track name");
            e.request_focus();
            if e.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let text = text.clone();
                s.history.edit("Name track", |p| p.track_mut(tr.id).map(|t| t.name = text));
                s.view.rename = None;
            }
        } else {
            let icon = if tr.kind == TrackKind::Bus { format!("{} ", ph::TREE_STRUCTURE) } else { String::new() };
            let name = fit_text(ui, &format!("{icon}{}", tr.name), medium(12.5), 118.0);
            let q = ui.add(egui::Label::new(egui::RichText::new(name).font(medium(12.5))).sense(Sense::click()).selectable(false));
            if q.clicked() {
                s.track = tr.id;
                s.view.rack_of_track = true;
            }
            if q.double_clicked() {
                s.view.rename = Some((tr.id, tr.name.clone()));
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::letter(ui, t, "S", &format!("Solo {}", tr.name), tr.solo, t.accent).clicked() {
                let only = ui.input(|i| i.modifiers.command);
                s.history.edit("Solo", |p| {
                    let on = !tr.solo;
                    if only {
                        p.tracks.iter_mut().for_each(|t| Arc::make_mut(t).solo = false);
                    }
                    p.track_mut(tr.id).map(|t| t.solo = on)
                });
            }
            if widgets::letter(ui, t, "M", &format!("Mute {}", tr.name), tr.mute, t.bad).clicked() {
                s.history.edit("Mute", |p| p.track_mut(tr.id).map(|t| t.mute ^= true));
            }
        });
    });
    if r.height() > 56.0 {
        ui.horizontal(|ui| {
            ui.set_height(20.0);
            let mut v = tr.gain_db;
            let q = widgets::db_field(ui, &mut v, 12.0)
                .on_hover_text("Track volume. Drag, or click and type")
                .accessible_name(format!("Volume of {}", tr.name));
            if q.changed() {
                s.live(widgets::held(ui), "Track volume", |p| p.with_track(tr.id, |t| t.gain_db = v));
            }
            let mut pan = tr.pan * 100.0;
            let show = |v: f64, _: std::ops::RangeInclusive<usize>| {
                if v.abs() < 0.5 { "C".into() } else { format!("{}{:.0}", if v < 0.0 { "L" } else { "R" }, v.abs()) }
            };
            let q = ui
                .add(egui::DragValue::new(&mut pan).range(-100.0..=100.0).speed(0.7).custom_formatter(show))
                .on_hover_text("Pan. Double-click to centre")
                .accessible_name(format!("Pan of {}", tr.name));
            if q.changed() {
                s.live(widgets::held(ui), "Track pan", |p| p.with_track(tr.id, |t| t.pan = pan / 100.0));
            }
            if q.double_clicked() {
                s.history.edit("Centre pan", |p| p.track_mut(tr.id).map(|t| t.pan = 0.0));
            }
            let on = tr.effects.iter().filter(|e| e.on).count();
            let text = if on > 0 { format!("fx {on}") } else { "fx".into() };
            if ui
                .add(egui::Button::new(egui::RichText::new(text).size(11.0).color(if on > 0 { t.accent } else { t.dim })).frame(false))
                .on_hover_text("Effects of this track")
                .clicked()
            {
                s.track = tr.id;
                s.view.rack_of_track = true;
                s.settings.show_right = true;
            }
        });
    }
    if r.height() > 78.0 {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let open = s.view.lanes.contains(&tr.id);
            if widgets::icon(ui, t, ph::BEZIER_CURVE, "Automation", open).clicked() {
                if tr.lanes.is_empty() { add_lane(s, tr.id, Target::Volume) } else { s.view.toggle_lanes(tr.id) }
            }
            ui.menu_button(egui::RichText::new(ph::PLUS).color(t.dim), |ui| lane_menu(ui, s, tr))
                .response
                .on_hover_text("Automate something else");
            if tr.pin != Pin::None {
                ui.label(egui::RichText::new(ph::PUSH_PIN).color(t.dim)).on_hover_text("Pinned");
            }
            if tr.sync_lock {
                ui.label(egui::RichText::new(ph::LOCK_SIMPLE).color(t.dim)).on_hover_text("Moves along with ripple edits on other tracks");
            }
            if tr.output != MASTER
                && let Some(b) = p.track(tr.output)
            {
                ui.label(egui::RichText::new(format!(" {} {}", ph::ARROW_RIGHT, b.name)).size(11.0).color(t.dim));
            }
        });
    }
    let grip = Rect::from_min_max(pos2(r.left(), r.bottom() - 5.0), r.max);
    let q = ui.interact(grip, ui.scope_id().with(("height", tr.id)), Sense::drag());
    if q.drag_started() {
        s.view.from = ui.input(|i| i.pointer.press_origin()).unwrap_or(grip.center());
        s.view.drag = Some(Drag::Height(tr.id, tr.height));
    }
    q.on_hover_and_drag_cursor(CursorIcon::ResizeVertical);
}

fn track_menu(q: &Response, s: &mut Session, t: &Theme, tr: &Track) {
    q.context_menu(|ui| {
        ui.set_min_width(210.0);
        let id = tr.id;
        if ui.button("Rename").clicked() {
            s.view.rename = Some((id, tr.name.clone()));
            ui.close();
        }
        ui.horizontal(|ui| {
            for i in 0..8u8 {
                let (r, q) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
                ui.painter().rect_filled(r, 4, t.track(i));
                if q.clicked() {
                    s.history.edit("Track colour", |p| p.track_mut(id).map(|t| t.color = i));
                    ui.close();
                }
            }
        });
        ui.separator();
        let p = s.project().clone();
        ui.menu_button("Output", |ui| {
            for b in std::iter::once(&*p.master).chain(p.tracks.iter().map(|t| &**t).filter(|t| t.kind == TrackKind::Bus && t.id != id)) {
                let free = !p.would_loop(id, b.id);
                if ui
                    .add_enabled(free, egui::Button::new(&b.name).selected(tr.output == b.id))
                    .on_disabled_hover_text("This would feed the bus back into itself")
                    .clicked()
                {
                    let _ = s.history.edit("Track output", |p| p.set_output(id, b.id));
                    ui.close();
                }
            }
        });
        ui.menu_button("Add send to", |ui| {
            let buses: Vec<&Arc<Track>> = p.tracks.iter().filter(|t| t.kind == TrackKind::Bus && !p.would_loop(id, t.id)).collect();
            if buses.is_empty() {
                ui.label("Add a bus first.");
            }
            for b in buses {
                if ui.button(&b.name).clicked() {
                    let _ = s.history.edit("Add send", |p| p.add_send(id, b.id));
                    ui.close();
                }
            }
        });
        ui.menu_button("Automate", |ui| lane_menu(ui, s, tr));
        ui.menu_button("Pin", |ui| {
            for (n, pin) in [("Not pinned", Pin::None), ("At the top", Pin::Top), ("At the bottom", Pin::Bottom)] {
                if ui.add(egui::Button::new(n).selected(tr.pin == pin)).clicked() {
                    s.history.edit("Pin track", |p| p.set_pin(id, pin));
                    ui.close();
                }
            }
        });
        for (n, on, f) in [
            ("Sync lock", tr.sync_lock, (|t: &mut Track| t.sync_lock ^= true) as fn(&mut Track)),
            ("Stay audible when others are soloed", tr.solo_safe, |t| t.solo_safe ^= true),
            ("Flip polarity", tr.flip, |t| t.flip ^= true),
        ] {
            let mut on = on;
            if ui.checkbox(&mut on, n).clicked() {
                s.history.edit(n, |p| p.track_mut(id).map(f));
                ui.close();
            }
        }
        ui.separator();
        let at = p.track_index(id).unwrap_or(0);
        if ui.add_enabled(at > 0, egui::Button::new("Move up")).clicked() {
            s.history.edit("Move track", |p| p.move_track(id, at - 1));
            ui.close();
        }
        if ui.add_enabled(at + 1 < p.tracks.len(), egui::Button::new("Move down")).clicked() {
            s.history.edit("Move track", |p| p.move_track(id, at + 1));
            ui.close();
        }
        [Action::DuplicateTrack, Action::CloseGaps, Action::DeleteTrack].into_iter().for_each(|a| item(ui, s, a));
    });
}

fn master(ui: &mut Ui, s: &mut Session, t: &Theme, p: &Project, r: Rect) {
    let head = Rect::from_min_size(r.min, vec2(HEAD, r.height()));
    let body_r = Rect::from_min_max(pos2(head.right(), r.top()), r.max);
    ui.painter().rect_filled(r, 0, t.base);
    let q = ui.interact(head, ui.scope_id().with("master"), Sense::click());
    q.widget_info(|| WidgetInfo::labeled(Role::Group, true, "Master track"));
    if q.clicked() {
        s.track = MASTER;
        s.sel.clear();
        s.view.rack_of_track = true;
    }
    if s.track == MASTER {
        ui.painter().rect_filled(head, 0, t.raised);
    }
    ui.painter().text(head.min + vec2(10.0, 14.0), Align2::LEFT_CENTER, "Master", crate::theme::semibold(12.5), t.text);
    let l = s.mix.loudness.filter(|l| l.integrated.is_finite());
    let text = l.map_or("No sound yet".into(), |l| format!("{:.1} LUFS   peak {:+.1}", l.integrated, l.true_peak));
    let ink = if l.is_some_and(|l| l.true_peak > 0.0) { t.bad } else { t.dim };
    ui.painter().text(head.min + vec2(10.0, 34.0), Align2::LEFT_CENTER, text, mono(11.0), ink);
    let level = s.levels.get(&MASTER).copied().unwrap_or_default();
    widgets::meter(
        ui,
        t,
        Rect::from_min_max(pos2(head.right() - 13.0, head.top() + 4.0), pos2(head.right() - 4.0, head.bottom() - 4.0)),
        level,
        ui.scope_id().with("master meter"),
    );
    q.on_hover_text("Loudness of the whole mix, measured after every change. Click for the master effects.");

    let pt = ui.painter().with_clip_rect(body_r);
    pt.rect_filled(body_r, 0, t.deep);
    pt.hline(r.x_range(), r.top(), Stroke::new(1.0, t.line));
    if let Some(k) = &s.mix.peaks {
        let mut m = Mesh::default();
        let rate = p.rate as f64;
        let (mid, half) = (body_r.center().y, body_r.height() * 0.5 - 3.0);
        let mut x = body_r.left();
        while x < body_r.right() {
            let a = s.view.t(x).secs() * rate;
            if let Some(q) = k.range(a, a + rate / s.view.pps) {
                let over = q.max > 1.0 || q.min < -1.0;
                let ink = if over {
                    t.bad
                } else if s.settings.wave_tint {
                    t.tone(q.tone)
                } else {
                    t.text
                };
                m.add_colored_rect(
                    Rect::from_min_max(pos2(x, mid - q.max.min(1.0) * half - 0.4), pos2(x + 1.0, mid - q.min.max(-1.0) * half + 0.4)),
                    ink.gamma_multiply(0.8),
                );
            }
            x += 1.0;
        }
        pt.add(m);
        // Loudness over time, from -40 at the bottom to 0 at the top.
        let line: Vec<Pos2> = s
            .mix
            .over_time
            .iter()
            .enumerate()
            .map(|(i, v)| {
                pos2(
                    s.view.x(Time::from_secs((i + 1) as f64 / 10.0)),
                    body_r.bottom() - 2.0 - ((v + 40.0) / 40.0).clamp(0.0, 1.0) * (body_r.height() - 4.0),
                )
            })
            .filter(|q| q.x > body_r.left() - 40.0 && q.x < body_r.right() + 40.0)
            .collect();
        pt.add(Shape::line(line, Stroke::new(1.2, t.accent.gamma_multiply(0.8))));
    }
}

fn playhead(ui: &mut Ui, s: &mut Session, t: &Theme, full: Rect) {
    let x = s.view.x(s.cursor);
    let a = s.view.area;
    if x < a.left() - 1.0 || x > a.right() + 6.0 {
        return;
    }
    let pt = ui.painter().with_clip_rect(Rect::from_min_max(pos2(a.left() - 6.0, full.top()), full.max));
    pt.vline(x, full.top() + 14.0..=full.bottom(), Stroke::new(1.5, t.accent));
    let y = full.top() + 12.0;
    pt.add(Shape::convex_polygon(
        vec![pos2(x - 6.0, y), pos2(x + 6.0, y), pos2(x + 6.0, y + 6.0), pos2(x, y + 12.0), pos2(x - 6.0, y + 6.0)],
        t.accent,
        Stroke::new(1.0, t.deep),
    ));
}

fn follow(s: &mut Session) {
    if !s.playing || s.view.drag.is_some() {
        return;
    }
    let w = s.view.area.width() as f64 / s.view.pps;
    let at = s.cursor.secs();
    match s.settings.follow {
        Follow::Page if at > s.view.left + w * 0.97 || at < s.view.left => s.view.left = (at - w * 0.04).max(0.0),
        Follow::Smooth => s.view.left = (at - w * 0.5).max(0.0),
        _ => {}
    }
}

/// The small label beside the pointer while something is dragged.
fn readout(ui: &Ui, s: &Session, t: &Theme) {
    let (Some(text), Some(pos)) = (&s.view.hint, ui.ctx().pointer_latest_pos()) else { return };
    if text.is_empty() {
        return;
    }
    let text = match s.view.snapped {
        Some(h) => format!("{text}   {}", h.target.name()),
        None => text.clone(),
    };
    let pt = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("readout")));
    let g = pt.layout_no_wrap(text, mono(11.5), t.text);
    let screen = ui.ctx().content_rect();
    let mut r = Rect::from_min_size(pos + vec2(16.0, 18.0), g.size() + vec2(14.0, 8.0));
    if r.right() > screen.right() - 4.0 {
        r = r.translate(vec2(screen.right() - 4.0 - r.right(), 0.0));
    }
    if r.bottom() > screen.bottom() - 4.0 {
        r = r.translate(vec2(0.0, -56.0));
    }
    pt.rect(r, 5, t.raised, Stroke::new(1.0, t.line), StrokeKind::Outside);
    pt.galley(r.min + vec2(7.0, 4.0), g, t.text);
}

/// The whole project in one strip. Drag to move the view.
pub fn overview(ui: &mut Ui, s: &mut Session, t: &Theme) {
    let (r, q) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click_and_drag());
    q.widget_info(|| WidgetInfo::labeled(Role::Group, true, "Overview"));
    let p = s.project().clone();
    let end = p.end().secs().max(8.0).max(s.view.left + s.view.area.width() as f64 / s.view.pps) * 1.01;
    let x = |v: f64| r.left() + (v / end) as f32 * r.width();
    let pt = ui.painter().with_clip_rect(r);
    pt.rect_filled(r, 4, t.deep);
    let n = p.tracks.len().max(1) as f32;
    let h = (r.height() - 4.0) / n;
    for (i, tr) in p.tracks.iter().enumerate() {
        for c in &tr.clips {
            let q = Rect::from_min_max(
                pos2(x(c.start.secs()), r.top() + 2.0 + i as f32 * h),
                pos2(x(c.end().secs()).max(x(c.start.secs()) + 1.5), r.top() + 2.0 + (i as f32 + 1.0) * h - 0.6),
            );
            pt.rect_filled(q, 1, if s.sel.contains(&c.id) { t.accent } else { t.track(c.color.unwrap_or(tr.color)) });
        }
    }
    let w = s.view.area.width() as f64 / s.view.pps;
    let win = Rect::from_min_max(pos2(x(s.view.left), r.top()), pos2(x(s.view.left + w), r.bottom()));
    pt.rect(win, 4, t.text.gamma_multiply(0.08), Stroke::new(1.0, t.dim), StrokeKind::Inside);
    pt.vline(x(s.cursor.secs()), r.y_range(), Stroke::new(1.5, t.accent));
    if (q.dragged() || q.clicked())
        && let Some(pos) = q.interact_pointer_pos()
    {
        let at = ((pos.x - r.left()) / r.width()) as f64 * end;
        s.view.left = (at - w * 0.5).max(0.0);
    }
    q.on_hover_text("The whole project. Drag to move the view.");
}
