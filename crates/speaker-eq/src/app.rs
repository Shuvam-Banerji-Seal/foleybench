//! The window.

use crate::{
    measure::{Heard, PLACES, POINTS, Step, calibration, listen, pitch},
    model::{Band, MOST, READY, Settings, Shape, Speaker, curve, parse_apo, sliders},
    service::BARS,
    start,
    talk::{Ask, Client, Info, News},
};
use egui::{
    Align, Align2, Color32, CursorIcon, Key, Layout, Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2,
};
use egui_phosphor::regular as ph;
use foleybench::theme::{self, DARK, LIGHT, Theme, medium, mix, semibold};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};

/// The curve goes this far up and down, in decibels.
const REACH: f32 = 18.0;
const LOW: f32 = 20.0;
const HIGH: f32 = 20_000.0;

#[derive(Clone)]
pub struct Levels {
    input: [f32; 2],
    output: [f32; 2],
    cut: f32,
    bars: Vec<i16>,
}

enum Event {
    News(News),
    /// The background part ended.
    Gone,
    /// A file was chosen: its name and what is inside.
    File(String, Result<String, String>),
    Calibration(String, Result<String, String>),
    Note(String),
}

/// Listening to a speaker with a microphone.
struct Listening {
    node: String,
    output: String,
    name: String,
    /// Which microphone, or the one the system uses.
    mic: Option<String>,
    mics: Vec<(String, String)>,
    calibration: Option<(String, Vec<(f32, f32)>)>,
    stage: Stage,
    /// Settings to go back to, because the equaliser is off while listening.
    resume: Option<Speaker>,
}

enum Stage {
    Ready,
    Running { news: Receiver<Told>, stop: Arc<AtomicBool>, step: Step, done: f32 },
    Done(Heard, Vec<Band>),
    Failed(String),
}

enum Told {
    Step(Step, f32),
    End(Box<Result<Heard, String>>),
}

/// Which value of a band a drag began with.
#[derive(Copy, Clone, PartialEq)]
enum Grab {
    None,
    Band(usize),
}

pub struct App {
    client: Option<Client>,
    news: (Sender<Event>, Receiver<Event>),
    try_at: Option<Instant>,
    tries: u32,
    pub settings: Settings,
    pub speakers: Vec<Info>,
    levels: HashMap<String, Levels>,
    /// The speaker that is shown. Follows the system until one is chosen.
    chosen: Option<String>,
    band: usize,
    grab: Grab,
    /// Earlier settings, and which speaker they belong to.
    past: Vec<(String, Speaker)>,
    future: Vec<(String, Speaker)>,
    /// Settings when the mouse button went down.
    before: Option<(String, Speaker)>,
    /// The equaliser is off for as long as a button is held.
    without: bool,
    name: String,
    note: Option<(String, Instant)>,
    starts: bool,
    listening: Option<Listening>,
    theme: Option<Theme>,
}

impl App {
    /// `alone` neither looks for the background part nor starts it. For tests.
    pub fn new(ctx: &egui::Context, alone: bool) -> Self {
        ctx.set_fonts(theme::fonts());
        let note = (!alone && start::too_old()).then(|| {
            ("This needs WirePlumber 0.5 or later. Yours is older, so the equaliser will not be heard.".to_string(), Instant::now())
        });
        App {
            client: None,
            news: channel(),
            try_at: (!alone).then(Instant::now),
            tries: 0,
            settings: Settings::default(),
            speakers: vec![],
            levels: HashMap::new(),
            chosen: None,
            band: 0,
            grab: Grab::None,
            past: vec![],
            future: vec![],
            before: None,
            without: false,
            name: String::new(),
            note,
            starts: !alone && start::enabled(),
            listening: None,
            theme: None,
        }
    }

    /// Takes in one piece of news.
    pub fn hear(&mut self, n: News) {
        match n {
            News::Settings(s) => self.settings = s,
            News::Speakers(l) => self.speakers = l,
            News::Levels { node, input, output, cut, bars } => {
                self.levels.insert(node, Levels { input, output, cut, bars });
            }
        }
    }

    fn connect(&mut self, ctx: &egui::Context) {
        if self.try_at.is_none_or(|t| t > Instant::now()) {
            return;
        }
        self.try_at = None;
        let made = Client::connect().and_then(|mut c| {
            c.ask(&Ask::Hello(0))?;
            let news = c.news()?;
            let (tx, ctx) = (self.news.0.clone(), ctx.clone());
            std::thread::spawn(move || {
                for n in news {
                    if tx.send(Event::News(n)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
                let _ = tx.send(Event::Gone);
                ctx.request_repaint();
            });
            Ok(c)
        });
        match made {
            Ok(c) => {
                self.client = Some(c);
                self.tries = 0;
            }
            Err(_) => {
                if self.tries == 0
                    && let Err(e) = start::service()
                {
                    self.say(format!("The background part could not be started: {e}"));
                }
                self.tries += 1;
                self.try_at = Some(Instant::now() + Duration::from_millis(if self.tries < 20 { 150 } else { 2000 }));
            }
        }
        ctx.request_repaint_after(Duration::from_millis(160));
    }

    fn say(&mut self, text: impl Into<String>) {
        self.note = Some((text.into(), Instant::now()));
    }

    /// The speaker on show.
    pub fn node(&self) -> Option<String> {
        let there = |n: &String| self.speakers.iter().any(|s| s.node == *n);
        self.chosen
            .clone()
            .filter(there)
            .or_else(|| self.speakers.iter().find(|s| s.current).or(self.speakers.first()).map(|s| s.node.clone()))
    }
    pub fn speaker(&self) -> Speaker {
        self.node().and_then(|n| self.settings.speakers.get(&n).cloned()).unwrap_or_default()
    }

    fn info(&self) -> Option<&Info> {
        let n = self.node();
        self.speakers.iter().find(|s| Some(&s.node) == n.as_ref())
    }
    /// Volume of the speaker on show, in decibels.
    fn volume(&self) -> f32 {
        self.info().map_or(0.0, |s| s.volume)
    }
    fn channels(&self) -> Option<u32> {
        self.info().map(|s| s.channels)
    }

    fn tell(&mut self, a: &Ask) {
        if let Some(c) = &mut self.client
            && c.ask(a).is_err()
        {
            self.client = None;
            self.try_at = Some(Instant::now());
        }
    }

    /// Changes the speaker on show. During a drag, all changes are one step.
    pub fn edit(&mut self, held: bool, f: impl FnOnce(&mut Speaker)) {
        let Some(node) = self.node() else { return };
        let old = self.speaker();
        let mut new = old.clone();
        f(&mut new);
        if new == old {
            return;
        }
        if held {
            self.before.get_or_insert((node.clone(), old));
        } else {
            self.past.push((node.clone(), old));
            self.future.clear();
        }
        self.put(node, new);
    }

    /// Changes the sound itself: this is no longer the preset it came from.
    fn shape(&mut self, held: bool, f: impl FnOnce(&mut Speaker)) {
        self.edit(held, |s| {
            let before = s.clone();
            f(s);
            if *s != before {
                s.preset = None;
                // Whoever moves a point wants to hear it.
                s.on = true;
            }
        });
    }

    fn put(&mut self, node: String, s: Speaker) {
        self.tell(&Ask::Speaker(0, node.clone(), s.clone()));
        self.settings.speakers.insert(node, s);
    }

    fn step(&mut self, back: bool) {
        let (from, to) = if back { (&mut self.past, &mut self.future) } else { (&mut self.future, &mut self.past) };
        let Some((node, s)) = from.pop() else { return };
        if let Some(now) = self.settings.speakers.get(&node) {
            to.push((node.clone(), now.clone()));
        }
        self.chosen = Some(node.clone());
        self.put(node, s);
    }

    fn presets(&mut self, f: impl FnOnce(&mut Settings)) {
        f(&mut self.settings);
        let p = self.settings.presets.clone();
        self.tell(&Ask::Presets(0, p));
    }

    fn load(&mut self, name: &str, bands: Vec<Band>) {
        self.band = 0;
        self.edit(false, |s| {
            s.bands = bands;
            s.preset = Some(name.into());
            s.on = true;
        });
    }

    /// Takes in a file of Equalizer APO or AutoEq as a preset.
    pub fn import(&mut self, name: &str, text: &str) {
        let Some((level, bands)) = parse_apo(text) else {
            return self.say(format!(
                "{name} has no filters that can be read. It should have lines like \"Filter 1: ON PK Fc 105 Hz Gain 5.5 dB Q 0.7\"."
            ));
        };
        let b = bands.clone();
        self.presets(|s| {
            s.presets.insert(name.into(), b);
        });
        self.load(name, bands);
        // The level in such files makes room for boosts, which happens by itself here.
        let _ = level;
        self.say(format!("{name} is in your presets now."));
    }

    pub fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let t = if ctx.system_theme() == Some(egui::Theme::Light) { LIGHT } else { DARK };
        if self.theme != Some(t) {
            theme::apply(&ctx, &t, false);
            self.theme = Some(t);
        }
        while let Ok(e) = self.news.1.try_recv() {
            match e {
                Event::News(n) => self.hear(n),
                Event::Gone => {
                    self.client = None;
                    self.levels.clear();
                    self.tries = 1;
                    self.try_at = Some(Instant::now() + Duration::from_millis(400));
                }
                Event::Note(text) => self.say(text),
                Event::File(name, Ok(text)) => self.import(&name, &text),
                Event::Calibration(name, text) => match text.as_deref().map(calibration) {
                    Ok(Some(c)) => {
                        if let Some(l) = &mut self.listening {
                            l.calibration = Some((name, c));
                        }
                    }
                    Ok(None) => self.say(format!("{name} has no lines with a pitch and a level.")),
                    Err(e) => self.say(format!("{name} could not be opened: {e}")),
                },
                Event::File(name, Err(e)) => self.say(format!("{name} could not be opened: {e}")),
            }
        }
        self.connect(&ctx);
        if !ctx.text_edit_focused() {
            let (undo, redo) = ctx.input_mut(|i| {
                let shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
                let redo = i.consume_key(shift, Key::Z) || i.consume_key(egui::Modifiers::COMMAND, Key::Y);
                (i.consume_key(egui::Modifiers::COMMAND, Key::Z), redo)
            });
            if undo || redo {
                self.step(undo);
            }
        }
        egui::Frame::new().fill(t.base).inner_margin(14).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            self.top(ui, &t);
            ui.add_space(10.0);
            if self.node().is_none() {
                self.nothing(ui, &t);
                return;
            }
            if let Some(n) = self.channels().filter(|n| *n > 2) {
                ui.add_space(ui.available_height() * 0.35);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(format!("This output has {n} channels")).font(semibold(17.0)));
                    ui.label(
                        RichText::new("The equaliser works with two. It stays away from this one, so surround sound is not folded down.")
                            .color(t.dim),
                    );
                });
                return;
            }
            if self.speaker().on && self.info().is_some_and(|i| i.shared && !i.current) {
                ui.label(RichText::new("This speaker is also part of a combined output. The equaliser works here once you choose this speaker itself as your output.").color(t.dim));
                ui.add_space(4.0);
            }
            let size = ui.available_size();
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                ui.allocate_ui_with_layout(vec2(168.0, size.y), Layout::top_down(Align::Min), |ui| self.list(ui, &t));
                let w = ui.available_width() - 60.0;
                ui.allocate_ui_with_layout(vec2(w, size.y), Layout::top_down(Align::Min), |ui| self.middle(ui, &t));
                ui.allocate_ui_with_layout(vec2(46.0, size.y), Layout::top_down(Align::Min), |ui| self.meters(ui, &t));
            });
        });
        self.listen(&ctx, &t);
        // The frame in which the button goes up can still move something.
        if !ctx.input(|i| i.pointer.any_down()) {
            self.grab = Grab::None;
            if let Some(b) = self.before.take() {
                self.past.push(b);
                self.future.clear();
            }
        }
        self.toast(&ctx, &t);
    }

    fn top(&mut self, ui: &mut Ui, t: &Theme) {
        let shown = self.node();
        let s = self.speaker();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            // The one in use first, then those with an equaliser. The rest, such
            // as monitors without speakers, goes into a menu if space is short.
            let mut list = self.speakers.clone();
            let rank = |i: &Info| match self.settings.speakers.get(&i.node) {
                _ if i.current => 0,
                Some(s) if s.on || s.bands != Speaker::default().bands => 1,
                // Outputs of monitors, which often have nothing to play with.
                _ if ["hdmi", "pro-output", "aloop"].iter().any(|x| i.node.contains(x)) => 3,
                _ => 2,
            };
            list.sort_by_key(rank);
            let end = ui.max_rect().right() - 330.0;
            let mut more = vec![];
            for (n, i) in list.into_iter().enumerate() {
                if n > 0 && ui.cursor().left() + tab_width(ui, &i.name) > end {
                    more.push(i);
                    continue;
                }
                let on = shown.as_ref() == Some(&i.node);
                let eq = self.settings.speakers.get(&i.node).is_some_and(|s| s.on);
                let q = tab(ui, t, &i.name, on, i.current, eq);
                if q.clicked() {
                    self.chosen = Some(i.node.clone());
                    self.band = 0;
                }
                q.on_hover_text(match (i.current, eq) {
                    (true, true) => "Your computer plays here, with the equaliser",
                    (true, false) => "Your computer plays here, without the equaliser",
                    (false, true) => "Equaliser is on for when you play here",
                    (false, false) => "No equaliser",
                });
            }
            if !more.is_empty() {
                let here = more.iter().find(|i| shown.as_ref() == Some(&i.node));
                let text = here.map_or(format!("{} more", more.len()), |i| tidy_name(&i.name));
                ui.menu_button(RichText::new(format!("{text} {}", ph::CARET_DOWN)).font(medium(13.0)), |ui| {
                    for i in &more {
                        if ui.selectable_label(shown.as_ref() == Some(&i.node), &i.name).clicked() {
                            self.chosen = Some(i.node.clone());
                            self.band = 0;
                            ui.close();
                        }
                    }
                });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(RichText::new(ph::GEAR_SIX).size(16.0), |ui| self.menu(ui)).response.accessible_name("Settings");
                if shown.is_none() || self.channels() > Some(2) {
                    return;
                }
                let q = switch(ui, t, s.on, "Equaliser");
                if q.clicked() {
                    self.edit(false, |s| s.on ^= true);
                }
                q.on_hover_text(if s.on {
                    "Switch the equaliser off for this speaker"
                } else {
                    "Switch the equaliser on for this speaker"
                });
                // Held down, it shows what the equaliser does.
                let q = ui.add_enabled(s.on || self.without, egui::Button::new("Hold to hear without").sense(Sense::click_and_drag()));
                let q = q.on_hover_text("Without the equaliser, but just as loud. Otherwise the louder one would always seem better.");
                let down = q.is_pointer_button_down_on();
                if down != self.without
                    && let Some(node) = shown
                {
                    self.without = down;
                    self.put(node, Speaker { plain: down, ..s });
                }
            });
        });
    }

    fn menu(&mut self, ui: &mut Ui) {
        ui.set_min_width(230.0);
        let mut on = self.starts;
        if ui.checkbox(&mut on, "Start with the computer").changed() {
            match start::enable(on) {
                Ok(()) => {
                    self.starts = on;
                    self.say(if on {
                        "It will be on after every login, without this window."
                    } else {
                        "It will no longer start by itself."
                    });
                }
                Err(e) => self.say(format!("This could not be changed: {e}")),
            }
        }
        ui.label(RichText::new("The equaliser keeps working when you close this window.").small());
        ui.separator();
        if ui.button("Import a file of Equalizer APO or AutoEq…").clicked() {
            self.pick(ui.ctx().clone());
            ui.close();
        }
        if ui
            .button("Save this curve as a file…")
            .on_hover_text("In the format of Equalizer APO, which many other equalisers read")
            .clicked()
        {
            let (tx, ctx, text) = (self.news.0.clone(), ui.ctx().clone(), crate::model::write_apo(&self.speaker()));
            let name = format!("{}.txt", self.speaker().preset.unwrap_or("My curve".into()).replace('/', "-"));
            std::thread::spawn(move || {
                let Some(p) = rfd::FileDialog::new().set_title("Save this curve").set_file_name(name).save_file() else { return };
                let _ = tx.send(Event::Note(match std::fs::write(&p, text) {
                    Ok(()) => format!("Saved as {}.", p.display()),
                    Err(e) => format!("{} could not be written: {e}", p.display()),
                }));
                ctx.request_repaint();
            });
            ui.close();
        }
        if ui.button("Stop the equaliser and quit").clicked() {
            self.tell(&Ask::Quit);
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn pick(&self, ctx: egui::Context) {
        let tx = self.news.0.clone();
        std::thread::spawn(move || {
            let Some(p) = rfd::FileDialog::new().set_title("Import an equaliser").add_filter("Text", &["txt"]).pick_file() else { return };
            let name = p.file_stem().unwrap_or_default().to_string_lossy().trim_end_matches(" ParametricEQ").to_string();
            let _ = tx.send(Event::File(name, std::fs::read_to_string(&p).map_err(|e| e.to_string())));
            ctx.request_repaint();
        });
    }

    fn nothing(&mut self, ui: &mut Ui, t: &Theme) {
        ui.add_space(ui.available_height() * 0.35);
        ui.vertical_centered(|ui| {
            let (head, text) = if self.client.is_some() {
                ("No speakers found", "Connect or switch on a speaker. It appears here by itself.")
            } else if self.tries < 20 {
                ("Starting…", "")
            } else {
                ("The background part does not answer", "Run \"speaker-eq --service\" in a terminal to see why.")
            };
            ui.label(RichText::new(head).font(semibold(17.0)));
            ui.label(RichText::new(text).color(t.dim));
        });
    }

    fn list(&mut self, ui: &mut Ui, t: &Theme) {
        let now = self.speaker().preset;
        ui.label(RichText::new("Presets").font(medium(12.5)).color(t.dim));
        ui.add_space(2.0);
        let mut load: Option<(String, Vec<Band>)> = None;
        let mut forget = None;
        let mine = self.settings.presets.clone();
        egui::ScrollArea::vertical().max_height(ui.available_height() - 74.0).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for (name, bands) in &mine {
                let q = row(ui, t, name, now.as_ref() == Some(name));
                if q.clicked() {
                    load = Some((name.clone(), bands.clone()));
                }
                q.context_menu(|ui| {
                    if ui.button("Delete").clicked() {
                        forget = Some(name.clone());
                        ui.close();
                    }
                });
            }
            if !mine.is_empty() {
                ui.add_space(4.0);
                ui.separator();
            }
            for (name, about, g) in READY {
                let q = row(ui, t, name, now.as_deref() == Some(name));
                if q.clicked() {
                    load = Some((name.into(), sliders(g)));
                }
                q.on_hover_text(about);
            }
        });
        if let Some((n, b)) = load {
            self.load(&n, b);
        }
        if let Some(n) = forget {
            self.presets(|s| {
                s.presets.remove(&n);
            });
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let e = ui
                .add(egui::TextEdit::singleline(&mut self.name).hint_text("Name").desired_width(ui.available_width() - 54.0))
                .accessible_name("Name for a new preset");
            let enter = e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let name = self.name.trim().to_string();
            let free = !name.is_empty() && READY.iter().all(|r| r.0 != name);
            let q = ui.add_enabled(free, egui::Button::new("Save")).on_disabled_hover_text("Type a name that is not taken");
            if (q.clicked() || enter) && free {
                let bands = self.speaker().bands;
                self.presets(|s| {
                    s.presets.insert(name.clone(), bands);
                });
                self.edit(false, |s| s.preset = Some(name.clone()));
                self.name.clear();
                self.say(format!("Saved as {name}."));
            }
        });
        ui.add_space(2.0);
        let q = ui.add_sized([ui.available_width(), 26.0], egui::Button::new("Measure this speaker…"));
        if q.on_hover_text("Plays a tone, hears with a microphone how the speaker sounds where you sit, and suggests a curve").clicked() {
            self.start_listening();
        }
    }

    fn middle(&mut self, ui: &mut Ui, t: &Theme) {
        let h = ui.available_height();
        let faders = (h * 0.26).clamp(128.0, 260.0);
        self.graph(ui, t, (h - faders - 188.0).max(140.0));
        ui.add_space(8.0);
        self.faders(ui, t, faders);
        ui.add_space(6.0);
        self.detail(ui, t);
        ui.add_space(8.0);
        self.whole(ui, t);
    }

    /// The curve, with points to drag.
    fn graph(&mut self, ui: &mut Ui, t: &Theme, h: f32) {
        let (outer, q) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click_and_drag());
        let s = self.speaker();
        q.widget_info(|| WidgetInfo::labeled(egui::Role::Image, true, "Curve of the equaliser"));
        let p = ui.painter().with_clip_rect(outer);
        p.rect_filled(outer, 8, t.deep);
        let r = Rect::from_min_max(outer.min + vec2(30.0, 8.0), outer.max - vec2(8.0, 18.0));
        let x = |hz: f32| r.left() + (hz / LOW).ln() / (HIGH / LOW).ln() * r.width();
        let hz = |x: f32| (LOW * (HIGH / LOW).powf((x - r.left()) / r.width())).clamp(LOW, HIGH);
        let y = |db: f32| r.center().y - db / REACH * r.height() * 0.5;
        let gain = |y: f32| ((r.center().y - y) / (r.height() * 0.5) * REACH).clamp(-REACH, REACH);
        for d in [-12.0, -6.0, 0.0, 6.0, 12.0] {
            p.hline(r.x_range(), y(d), Stroke::new(1.0, if d == 0.0 { mix(t.line, t.dim, 0.35) } else { t.line }));
            p.text(pos2(r.left() - 6.0, y(d)), Align2::RIGHT_CENTER, format!("{d:+.0}").replace("+0", "0"), theme::mono(10.0), t.dim);
        }
        for f in [50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10_000.0] {
            p.vline(x(f), r.y_range(), Stroke::new(1.0, t.line));
            p.text(pos2(x(f), r.bottom() + 4.0), Align2::CENTER_TOP, short(f), theme::mono(10.0), t.dim);
        }
        // What is playing right now.
        if let Some(l) = self.node().and_then(|n| self.levels.get(&n)) {
            let w = r.width() / BARS as f32;
            for (i, b) in l.bars.iter().enumerate() {
                let v = ((*b as f32 + 90.0) / 90.0).clamp(0.0, 1.0);
                if v > 0.0 {
                    let left = r.left() + i as f32 * w;
                    let bar = Rect::from_min_max(pos2(left + 0.5, r.bottom() - v * r.height()), pos2(left + w - 0.5, r.bottom()));
                    p.rect_filled(bar, 1, mix(t.deep, t.tones[2], 0.28));
                }
            }
        }
        let on = s.on && !self.without;
        let color = if on { t.accent } else { t.dim };
        let n = (r.width() / 2.0) as usize;
        let line: Vec<Pos2> =
            (0..=n).map(|i| r.left() + i as f32 * 2.0).map(|px| pos2(px, y(curve(&s.bands, hz(px)).clamp(-30.0, 30.0)))).collect();
        for w in line.windows(2) {
            let area = [w[0], w[1], pos2(w[1].x, y(0.0)), pos2(w[0].x, y(0.0))];
            let mut m = egui::Mesh::default();
            area.iter().for_each(|a| m.colored_vertex(*a, color.gamma_multiply(0.13)));
            m.add_triangle(0, 1, 2);
            m.add_triangle(0, 2, 3);
            p.add(m);
        }
        p.add(egui::Shape::line(line, Stroke::new(2.0, color)));
        if on && s.loudness > 0.0 {
            // With what low volume adds, as it is right now.
            let all: Vec<Band> = s.bands.iter().copied().chain(s.quiet(self.volume())).collect();
            let line = (0..=n).map(|i| r.left() + i as f32 * 2.0).map(|px| pos2(px, y(curve(&all, hz(px)).clamp(-30.0, 30.0)))).collect();
            p.add(egui::Shape::line(line, Stroke::new(1.0, mix(t.accent, t.text, 0.5))));
        }

        let spot = |b: &Band| pos2(x(b.hz), y(if b.shape.has_gain() { b.db } else { 0.0 }));
        let near = |at: Pos2| {
            let far = |b: &Band| spot(b).distance(at);
            s.bands.iter().map(far).enumerate().min_by(|a, b| a.1.total_cmp(&b.1)).filter(|b| b.1 < 18.0).map(|b| b.0)
        };
        if q.is_pointer_button_down_on()
            && self.grab == Grab::None
            && let Some(b) = ui.input(|i| i.pointer.press_origin()).and_then(near)
        {
            self.grab = Grab::Band(b);
            self.band = b;
        }
        if let (Grab::Band(b), true, Some(at)) = (self.grab, q.dragged(), q.interact_pointer_pos()) {
            // Shift keeps the pitch, so only the level moves.
            let shift = ui.input(|i| i.modifiers.shift);
            self.shape(true, |s| {
                if let Some(b) = s.bands.get_mut(b) {
                    if !shift {
                        b.hz = hz(at.x);
                    }
                    if b.shape.has_gain() {
                        b.db = tidy(gain(at.y));
                    }
                }
            });
        }
        if q.double_clicked()
            && let Some(at) = q.interact_pointer_pos()
        {
            match near(at) {
                Some(b) => self.shape(false, |s| s.bands[b].db = 0.0),
                None if s.bands.len() < MOST => {
                    self.band = s.bands.len();
                    self.shape(false, |s| s.bands.push(Band::new(Shape::Bell, hz(at.x), tidy(gain(at.y)), 1.4)));
                }
                None => self.say(format!("{MOST} points are the most there can be.")),
            }
        }
        let over = q.hover_pos().and_then(near);
        if q.hovered() {
            let turn = ui.input(|i| i.smooth_scroll_delta().y);
            if turn != 0.0 {
                let b = over.unwrap_or(self.band);
                self.shape(false, |s| {
                    if let Some(b) = s.bands.get_mut(b) {
                        b.q = (b.q * (turn / 240.0).exp2()).clamp(0.2, 12.0);
                    }
                });
            }
        }
        for (i, b) in s.bands.iter().enumerate() {
            let (c, me) = (spot(b), i == self.band);
            let size = if me || over == Some(i) { 7.0 } else { 5.0 };
            let fill = match (me, b.on) {
                (true, true) => color,
                _ => t.raised,
            };
            p.circle(c, size, fill, Stroke::new(1.5, if b.on { color } else { t.line }));
        }
        if over.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }
        if s.bands.is_empty() {
            p.text(r.center() - vec2(0.0, 20.0), Align2::CENTER_CENTER, "Double-click to add a point", theme::body(13.0), t.dim);
        }
        q.on_hover_text_at_pointer(
            "Drag a point. Double-click adds one, or flattens one.\nScroll makes it wider or narrower. Shift keeps its pitch.",
        );
    }

    /// One slider per band, from low to high.
    fn faders(&mut self, ui: &mut Ui, t: &Theme, h: f32) {
        let s = self.speaker();
        let mut order: Vec<usize> = (0..s.bands.len()).collect();
        order.sort_by(|a, b| s.bands[*a].hz.total_cmp(&s.bands[*b].hz));
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
        let on = s.on && !self.without;
        let w = (r.width() / order.len().max(1) as f32).min(130.0);
        let left = r.left() + (r.width() - w * order.len() as f32) * 0.5;
        for (n, i) in order.into_iter().enumerate() {
            let b = s.bands[i];
            let cell = Rect::from_min_size(pos2(left + n as f32 * w, r.top()), vec2(w, h));
            let q = ui.interact(cell, ui.scope_id().with(("fader", i)), Sense::click_and_drag());
            let name = format!("{} Hz", b.hz.round());
            q.widget_info(|| WidgetInfo::slider(b.shape.has_gain(), b.db as f64, &name));
            let me = i == self.band;
            let track = Rect::from_center_size(pos2(cell.center().x, cell.top() + 14.0 + (h - 34.0) * 0.5), vec2(4.0, h - 40.0));
            let y = |db: f32| track.center().y - (db / REACH).clamp(-1.0, 1.0) * track.height() * 0.5;
            if q.clicked() || q.drag_started() {
                self.band = i;
                q.request_focus();
            }
            if b.shape.has_gain() {
                if q.dragged() && q.drag_delta().y != 0.0 {
                    let fine = if ui.input(|i| i.modifiers.shift) { 0.2 } else { 1.0 };
                    let by = -q.drag_delta().y / track.height() * 2.0 * REACH * fine;
                    self.shape(true, |s| s.bands[i].db = (s.bands[i].db + by).clamp(-REACH, REACH));
                }
                if q.double_clicked() {
                    self.shape(false, |s| s.bands[i].db = 0.0);
                }
                if q.hovered() {
                    let turn = ui.input(|i| i.smooth_scroll_delta().y);
                    if turn != 0.0 {
                        self.shape(false, |s| s.bands[i].db = (s.bands[i].db + turn / 40.0).clamp(-REACH, REACH));
                    }
                }
                if q.has_focus() {
                    // Otherwise the arrows go on to the next control.
                    let keep = egui::EventFilter { vertical_arrows: true, ..Default::default() };
                    ui.memory_mut(|m| m.set_focus_lock_filter(q.id, keep));
                    let by = ui.input_mut(|i| {
                        i.count_and_consume_key(egui::Modifiers::NONE, Key::ArrowUp) as f32
                            - i.count_and_consume_key(egui::Modifiers::NONE, Key::ArrowDown) as f32
                    });
                    if by != 0.0 {
                        self.shape(false, |s| s.bands[i].db = tidy(s.bands[i].db + by * 0.5).clamp(-REACH, REACH));
                    }
                }
            }
            let p = ui.painter();
            if me || q.has_focus() {
                p.rect_filled(cell.shrink2(vec2(3.0, 0.0)), 6, t.raised);
            }
            if q.has_focus() {
                p.rect_stroke(cell.shrink2(vec2(3.0, 0.0)), 6, Stroke::new(1.0, t.accent), StrokeKind::Inside);
            }
            let color = if on && b.on { t.accent } else { t.dim };
            p.rect_filled(track, 2, if me { mix(t.raised, t.dim, 0.35) } else { t.deep });
            let text =
                if b.shape.has_gain() { format!("{:+.1}", b.db).replace("+0.0", "0").replace("-0.0", "0") } else { b.shape.name().into() };
            p.text(
                pos2(cell.center().x, cell.top() + 9.0),
                Align2::CENTER_CENTER,
                text,
                theme::mono(10.5),
                if me { t.text } else { t.dim },
            );
            p.text(
                pos2(cell.center().x, cell.bottom() - 9.0),
                Align2::CENTER_CENTER,
                short(b.hz),
                medium(11.0),
                if me { t.text } else { t.dim },
            );
            if b.shape.has_gain() {
                let (a, z) = (y(b.db), y(0.0));
                p.rect_filled(Rect::from_x_y_ranges(track.x_range(), a.min(z)..=a.max(z)), 2, color);
                let grip = Rect::from_center_size(pos2(track.center().x, a), vec2(22.0, 9.0));
                p.rect(
                    grip,
                    3,
                    if q.hovered() || q.dragged() { t.text } else { mix(t.text, t.base, 0.15) },
                    Stroke::NONE,
                    StrokeKind::Inside,
                );
                p.hline(grip.shrink2(vec2(5.0, 0.0)).x_range(), a, Stroke::new(1.0, t.base));
            }
        }
    }

    /// Exact values of the chosen band.
    fn detail(&mut self, ui: &mut Ui, t: &Theme) {
        let s = self.speaker();
        let held = ui.input(|i| i.pointer.any_down());
        ui.horizontal(|ui| {
            ui.set_min_height(26.0);
            let Some(mut b) = s.bands.get(self.band).copied() else {
                ui.label(RichText::new("Choose a slider or a point to see its values.").color(t.dim));
                return;
            };
            let i = self.band;
            let was = b;
            ui.checkbox(&mut b.on, "").on_hover_text("Whether this point is heard").accessible_name("Point is on");
            egui::ComboBox::from_id_salt("shape").width(96.0).selected_text(b.shape.name()).show_ui(ui, |ui| {
                for (x, n) in Shape::ALL {
                    ui.selectable_value(&mut b.shape, x, n);
                }
            });
            let speed = (b.hz * 0.008) as f64;
            ui.add(egui::DragValue::new(&mut b.hz).range(LOW..=HIGH).speed(speed).suffix(" Hz").max_decimals(0))
                .accessible_name("Frequency");
            if b.shape.has_gain() {
                ui.add(egui::DragValue::new(&mut b.db).range(-REACH..=REACH).speed(0.05).suffix(" dB").fixed_decimals(1))
                    .accessible_name("Gain");
            }
            ui.add(egui::DragValue::new(&mut b.q).range(0.2..=12.0).speed(0.01).prefix("Q ").fixed_decimals(2))
                .on_hover_text("Higher is narrower")
                .accessible_name("Q");
            if b != was {
                self.shape(held, |s| s.bands[i] = b);
            }
            if ui.button("Remove").clicked() {
                self.shape(false, |s| {
                    s.bands.remove(i);
                });
                self.band = i.saturating_sub(1);
            }
        });
    }

    /// What applies to the sound as a whole.
    fn whole(&mut self, ui: &mut Ui, t: &Theme) {
        let was = self.speaker();
        let mut s = was.clone();
        let held = ui.input(|i| i.pointer.any_down());
        let volume = self.volume();
        let share = |v: f64| if v < 0.005 { "off".to_string() } else { format!("{:.0} %", v * 100.0) };
        let half = (ui.available_width() - 14.0) * 0.5;
        // Name, value, range, resting place, and how it is written.
        type Row<'a> = (&'a str, &'a mut f32, std::ops::RangeInclusive<f32>, f32, &'a dyn Fn(f64) -> String, String);
        let rows: [[Row; 2]; 3] = [
            [
                ("Level", &mut s.level, -18.0..=12.0, 0.0, &|v| format!("{v:+.1} dB"), "Louder or quieter as a whole".into()),
                (
                    "Balance",
                    &mut s.balance,
                    -1.0..=1.0,
                    0.0,
                    &|v| match (v * 100.0).round() as i32 {
                        0 => "middle".into(),
                        v if v < 0 => format!("{} left", -v),
                        v => format!("{v} right"),
                    },
                    "More of the left or the right side".into(),
                ),
            ],
            [
                (
                    "Fuller when quiet",
                    &mut s.loudness,
                    0.0..=1.0,
                    0.0,
                    &share,
                    format!(
                        "Ears hear less bass at low volume. This gives it back, following the volume of this speaker, which is {} right now. The thin line shows it. Everything else gets quieter to make room, so turn the volume up a bit.",
                        if volume < -0.5 { format!("{volume:.0} dB") } else { "at full".into() }
                    ),
                ),
                (
                    "Bass for small speakers",
                    &mut s.deep,
                    0.0..=1.0,
                    0.0,
                    &share,
                    "Adds overtones of deep notes. You hear the note although the speaker cannot play it.".into(),
                ),
            ],
            [
                (
                    "Width",
                    &mut s.width,
                    0.0..=2.0,
                    1.0,
                    &|v| format!("{:.0} %", v * 100.0),
                    "How far apart left and right are. Voices in the middle stay as they are".into(),
                ),
                (
                    "Headphone blend",
                    &mut s.blend,
                    0.0..=1.0,
                    0.0,
                    &share,
                    "Lets each ear hear some of the other side, as it does with speakers. Less tiring with headphones".into(),
                ),
            ],
        ];
        for row in rows {
            ui.horizontal(|ui| {
                for (name, v, range, rest, show, about) in row {
                    ui.allocate_ui_with_layout(vec2(half, 22.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_min_width(half);
                        ui.spacing_mut().item_spacing.x = 5.0;
                        let (r, q) = ui.allocate_exact_size(vec2(146.0, 20.0), Sense::hover());
                        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, name, theme::body(12.5), t.dim);
                        q.on_hover_text(&about);
                        ui.spacing_mut().slider_width = (half - 146.0 - 82.0).clamp(30.0, 220.0);
                        let q = ui.add(egui::Slider::new(v, range).custom_formatter(|v, _| show(v))).accessible_name(name);
                        // Easy to find the resting place again.
                        if q.double_clicked() || (*v - rest).abs() < 0.03 {
                            *v = rest;
                        }
                        q.on_hover_text(about);
                    });
                }
            });
        }
        ui.horizontal(|ui| {
            ui.checkbox(&mut s.night, "Night").on_hover_text("Evens out loud and quiet, so voices stay clear and effects do not wake anybody");
            ui.checkbox(&mut s.same, "Same loudness")
                .on_hover_text("Brings videos, music and calls to the same loudness. Loud ones get quieter, and quiet ones up to 10 dB louder. Turn the volume up once, then leave it.");
            ui.checkbox(&mut s.mono, "Mono").on_hover_text("Both speakers play the same. For one ear, or speakers far apart");
            ui.checkbox(&mut s.room, "Make room for boosts").on_hover_text(
                "Boosts can push loud music past what a speaker can take. This turns everything down by as much. Without it, a limiter catches the peaks.",
            );
            let room = s.headroom(volume);
            if room > 0.05 {
                ui.label(RichText::new(format!("{room:.1} dB lower")).color(t.dim).size(11.5));
            }
        });
        if s != was {
            self.edit(held, |to| *to = Speaker { on: true, ..s });
        }
    }

    // ---- Listening with a microphone --------------------------------------

    fn start_listening(&mut self) {
        let Some(i) = self.info().cloned() else { return };
        let mics = foley_engine::input::inputs().into_iter().map(|m| (m.id, m.name)).collect();
        self.listening = Some(Listening {
            node: i.node,
            output: i.output,
            name: i.name,
            mic: None,
            mics,
            calibration: None,
            stage: Stage::Ready,
            resume: None,
        });
    }

    /// Shows a finished measurement. For tests, and for the real thing.
    pub fn show_heard(&mut self, heard: Heard) {
        if self.listening.is_none() {
            self.start_listening();
        }
        if let Some(l) = &mut self.listening {
            let mut heard = heard;
            if let Some((_, c)) = &l.calibration {
                heard.correct(c);
            }
            let bands = heard.suggest();
            l.stage = Stage::Done(heard, bands);
        }
    }

    fn listen(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(mut l) = self.listening.take() else { return };
        // News of a running measurement.
        let mut heard = None;
        if let Stage::Running { news, step, done, .. } = &mut l.stage {
            while let Ok(n) = news.try_recv() {
                match n {
                    Told::Step(s, d) => (*step, *done) = (s, d),
                    Told::End(r) => heard = Some(*r),
                }
            }
            ctx.request_repaint_after(Duration::from_millis(40));
        }
        if let Some(r) = heard {
            if let Some(s) = l.resume.take() {
                self.put(l.node.clone(), s);
            }
            match r {
                Ok(h) => {
                    self.listening = Some(l);
                    self.show_heard(h);
                    let Some(back) = self.listening.take() else { return };
                    l = back;
                }
                Err(e) => l.stage = Stage::Failed(e),
            }
        }
        let (mut close, mut begin, mut take) = (false, false, false);
        let shown = egui::Modal::new(egui::Id::unique("listen")).frame(egui::Frame::popup(&ctx.global_style()).inner_margin(18)).show(ctx, |ui| {
            ui.set_width(480.0);
            ui.label(RichText::new(format!("How {} sounds", tidy_name(&l.name))).font(semibold(16.0)));
            ui.add_space(6.0);
            match &l.stage {
                Stage::Ready => {
                    ui.label("A tone rises through all pitches, three times. The microphone hears what arrives where you sit, and you get a curve that evens it out.");
                    ui.add_space(4.0);
                    for x in [
                        "Put the microphone, or the laptop, where your head usually is.",
                        "Set the volume as you usually have it.",
                        "Keep the room quiet for half a minute.",
                    ] {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(ph::CHECK).color(t.accent));
                            ui.label(x);
                        });
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Microphone").color(t.dim));
                        let name = l.mic.as_ref().and_then(|m| l.mics.iter().find(|x| x.0 == *m)).map_or("The one the system uses", |m| m.1.as_str());
                        let list = egui::ComboBox::from_id_salt("mic").width(300.0).selected_text(name).show_ui(ui, |ui| {
                            ui.selectable_value(&mut l.mic, None, "The one the system uses");
                            for (id, name) in &l.mics {
                                ui.selectable_value(&mut l.mic, Some(id.clone()), name);
                            }
                        });
                        list.response.accessible_name("Microphone");
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Calibration").color(t.dim));
                        let name = l.calibration.as_ref().map_or("None. Highs are corrected less, to be safe", |c| c.0.as_str());
                        ui.label(name);
                        if ui.button("Open…").on_hover_text("The text file that comes with a measuring microphone").clicked() {
                            let (tx, ctx) = (self.news.0.clone(), ctx.clone());
                            std::thread::spawn(move || {
                                let Some(p) = rfd::FileDialog::new().set_title("Calibration of the microphone").pick_file() else { return };
                                let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                                let _ = tx.send(Event::Calibration(name, std::fs::read_to_string(&p).map_err(|e| e.to_string())));
                                ctx.request_repaint();
                            });
                        }
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        begin = ui.add(egui::Button::new(RichText::new("Start").color(t.on_accent)).fill(t.accent)).clicked();
                        close = ui.button("Cancel").clicked();
                    });
                }
                Stage::Running { stop, step, done, .. } => {
                    let text = match step {
                        Step::Tone(i) => format!("Listening, {} of {PLACES}. Please be quiet.", i + 1),
                        Step::Move(_) => "Now move the microphone a hand's width.".into(),
                    };
                    let strong = matches!(step, Step::Move(_));
                    ui.label(RichText::new(text).font(medium(14.0)).color(if strong { t.accent } else { t.text }));
                    ui.add_space(4.0);
                    ui.add(egui::ProgressBar::new(*done).desired_height(8.0).fill(t.accent));
                    ui.add_space(8.0);
                    if ui.button("Stop").clicked() {
                        stop.store(true, Relaxed);
                    }
                }
                Stage::Done(h, bands) => {
                    picture(ui, t, h, bands);
                    let (low, high) = h.range();
                    let (now, then) = (h.uneven(&[]), h.uneven(bands));
                    ui.add_space(4.0);
                    ui.label(format!("It plays from about {} to {} Hz here.", short(low), short(high)));
                    if bands.is_empty() {
                        ui.label("It sounds even already. There is nothing to correct.");
                    } else {
                        ui.label(format!("It is uneven by {now:.1} dB. With the suggested curve, it should be about {then:.1} dB."));
                    }
                    ui.label(
                        RichText::new("A starting point for your ears, not the last word. Built-in microphones are not exact.").color(t.dim).size(11.5),
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if !bands.is_empty() {
                            take = ui.add(egui::Button::new(RichText::new("Use this curve").color(t.on_accent)).fill(t.accent)).clicked();
                        }
                        begin = ui.button("Measure again").clicked();
                        close = ui.button("Close").clicked();
                    });
                }
                Stage::Failed(e) => {
                    ui.label(e);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        begin = ui.button("Try again").clicked();
                        close = ui.button("Close").clicked();
                    });
                }
            }
        });
        let running = matches!(l.stage, Stage::Running { .. });
        close |= shown.should_close() && !running;
        if begin {
            // The speaker has to be heard as it is.
            let s = self.settings.speakers.get(&l.node).cloned().unwrap_or_default();
            if s.on {
                self.put(l.node.clone(), Speaker { skip: true, ..s.clone() });
                l.resume = Some(s);
            }
            let ((tx, news), stop) = (channel(), Arc::new(AtomicBool::new(false)));
            let (output, mic, halt) = (l.output.clone(), l.mic.clone(), stop.clone());
            std::thread::spawn(move || {
                // Long enough for the change to be heard.
                std::thread::sleep(Duration::from_millis(250));
                let r = listen(&output, mic.as_deref(), 1.0, |s, d| tx.send(Told::Step(s, d)).is_ok() && !halt.load(Relaxed));
                let _ = tx.send(Told::End(Box::new(r)));
            });
            l.stage = Stage::Running { news, stop, step: Step::Tone(0), done: 0.0 };
        }
        if take && let Stage::Done(_, bands) = &l.stage {
            let name = format!("{} (measured)", tidy_name(&l.name));
            let b = bands.clone();
            self.presets(|s| {
                s.presets.insert(name.clone(), b);
            });
            self.chosen = Some(l.node.clone());
            self.load(&name, bands.clone());
            close = true;
        }
        if !close {
            self.listening = Some(l);
        }
    }

    fn meters(&mut self, ui: &mut Ui, t: &Theme) {
        let l = self.node().and_then(|n| self.levels.get(&n).cloned());
        let (r, q) = ui.allocate_exact_size(vec2(46.0, ui.available_height() - 4.0), Sense::hover());
        let (input, output, cut) = l.map_or(([0.0; 2], [0.0; 2], 0.0), |l| (l.input, l.output, l.cut));
        let p = ui.painter();
        let body = Rect::from_min_max(r.min, r.max - vec2(0.0, 18.0));
        for (k, (v, name)) in [(input, "in"), (output, "out")].into_iter().enumerate() {
            let left = r.left() + k as f32 * 25.0;
            for (c, v) in v.into_iter().enumerate() {
                let bar = Rect::from_min_size(pos2(left + c as f32 * 11.0, body.top()), vec2(9.0, body.height()));
                p.rect_filled(bar, 2, t.deep);
                let db = foley_dsp::db(v);
                let v = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
                let fill = Rect::from_min_max(pos2(bar.left(), bar.bottom() - v * bar.height()), bar.max);
                p.rect_filled(fill, 2, if db > -0.1 { t.bad } else { mix(t.tones[2], t.accent, ((db + 12.0) / 12.0).clamp(0.0, 1.0)) });
            }
            p.text(pos2(left + 10.0, r.bottom()), Align2::CENTER_BOTTOM, name, theme::body(11.0), t.dim);
        }
        if cut > 0.3 {
            // The limiter pushes from above.
            let h = (cut / 24.0).clamp(0.0, 1.0) * body.height();
            p.rect_filled(Rect::from_min_size(pos2(r.left() + 25.0, body.top()), vec2(20.0, h)), 2, t.bad);
        }
        q.on_hover_text(if cut > 0.3 {
            format!("The limiter turns peaks down by {cut:.1} dB. Lower the level if it sounds squashed.")
        } else {
            "Level before and after the equaliser".into()
        });
    }

    fn toast(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some((text, at)) = &self.note else { return };
        if at.elapsed() > Duration::from_secs(6) {
            self.note = None;
            return;
        }
        egui::Area::new(egui::Id::unique("note")).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -16.0)).show(ctx, |ui| {
            egui::Frame::new()
                .fill(t.raised)
                .stroke(Stroke::new(1.0, t.line))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(14, 9))
                .show(ui, |ui| {
                    ui.set_max_width(520.0);
                    ui.label(text);
                });
        });
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.draw(ui);
    }
    fn on_exit(&mut self) {
        // Closing the window in the middle must not leave it off.
        if let Some(l) = &mut self.listening
            && let (node, Some(s)) = (l.node.clone(), l.resume.take())
        {
            self.put(node, s);
        }
        if self.without
            && let Some(node) = self.node()
        {
            let s = Speaker { plain: false, ..self.speaker() };
            self.put(node, s);
        }
    }
}

fn tidy(db: f32) -> f32 {
    let v = (db * 10.0).round() / 10.0;
    // Close to flat means flat.
    if v.abs() < 0.25 { 0.0 } else { v }
}

/// 63, 125, 1k, 2.5k
fn short(hz: f32) -> String {
    match hz {
        h if h >= 10_000.0 => format!("{:.0}k", h / 1000.0),
        h if h >= 1000.0 => format!("{:.1}k", h / 1000.0).replace(".0k", "k"),
        h => format!("{h:.0}"),
    }
}

fn row(ui: &mut Ui, t: &Theme, name: &str, on: bool) -> Response {
    let (r, q) = ui.allocate_exact_size(vec2(ui.available_width(), 27.0), Sense::click());
    q.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, on, name));
    let p = ui.painter().with_clip_rect(r);
    if on || q.hovered() || q.has_focus() {
        p.rect_filled(r, 6, if on { t.accent } else { t.raised });
    }
    p.text(
        r.left_center() + vec2(10.0, 0.0),
        Align2::LEFT_CENTER,
        name,
        if on { medium(13.0) } else { theme::body(13.0) },
        if on { t.on_accent } else { t.text },
    );
    q
}

/// What was heard, and what the suggested curve makes of it.
fn picture(ui: &mut Ui, t: &Theme, h: &Heard, bands: &[Band]) {
    let (outer, q) = ui.allocate_exact_size(vec2(ui.available_width(), 190.0), Sense::hover());
    q.widget_info(|| WidgetInfo::labeled(egui::Role::Image, true, "What was heard"));
    let p = ui.painter().with_clip_rect(outer);
    p.rect_filled(outer, 8, t.deep);
    let r = Rect::from_min_max(outer.min + vec2(30.0, 24.0), outer.max - vec2(8.0, 18.0));
    let x = |hz: f32| r.left() + (hz / 30.0).ln() / (20_000f32 / 30.0).ln() * r.width();
    let y = |db: f32| r.center().y - (db / 16.0).clamp(-1.1, 1.1) * r.height() * 0.5;
    for d in [-12.0, 0.0, 12.0] {
        p.hline(r.x_range(), y(d), Stroke::new(1.0, t.line));
        p.text(pos2(r.left() - 6.0, y(d)), Align2::RIGHT_CENTER, format!("{d:+.0}").replace("+0", "0"), theme::mono(10.0), t.dim);
    }
    for f in [50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10_000.0] {
        p.vline(x(f), r.y_range(), Stroke::new(1.0, t.line));
        p.text(pos2(x(f), r.bottom() + 4.0), Align2::CENTER_TOP, short(f), theme::mono(10.0), t.dim);
    }
    let line = |with: bool| -> Vec<Pos2> {
        (0..POINTS)
            .filter(|i| h.clear[*i])
            .map(|i| pos2(x(pitch(i)), y(h.db[i] + if with { curve(bands, pitch(i)) } else { 0.0 })))
            .collect()
    };
    p.add(egui::Shape::line(line(false), Stroke::new(1.5, t.tones[2])));
    if !bands.is_empty() {
        p.add(egui::Shape::line(line(true), Stroke::new(2.0, t.accent)));
    }
    let mut at = outer.min + vec2(32.0, 12.0);
    for (color, text) in [(t.tones[2], "as it is"), (t.accent, "with the curve")] {
        p.hline(at.x..=at.x + 16.0, at.y, Stroke::new(2.0, color));
        let g = p.text(at + vec2(22.0, 0.0), Align2::LEFT_CENTER, text, theme::body(11.0), t.dim);
        at.x = g.right() + 16.0;
    }
}

/// What every speaker is called at the end says nothing.
fn tidy_name(name: &str) -> String {
    name.replace("Analog Stereo", "").replace("Digital Stereo", "").trim().into()
}
fn tab_width(ui: &Ui, name: &str) -> f32 {
    ui.painter().layout_no_wrap(tidy_name(name), medium(13.5), Color32::WHITE).size().x + 42.0
}

/// A speaker to choose. The sign in front shows where the computer plays.
fn tab(ui: &mut Ui, t: &Theme, name: &str, on: bool, current: bool, eq: bool) -> Response {
    let text = ui.painter().layout_no_wrap(tidy_name(name), medium(13.5), if on { t.text } else { t.dim });
    let (r, q) = ui.allocate_exact_size(vec2(text.size().x + 42.0, 32.0), Sense::click());
    q.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, on, name));
    let p = ui.painter();
    if on || q.hovered() {
        p.rect_filled(r, 8, if on { t.raised } else { mix(t.base, t.raised, 0.5) });
    }
    if q.has_focus() {
        p.rect_stroke(r, 8, Stroke::new(1.0, t.accent), StrokeKind::Inside);
    }
    let icon = match (name.contains("Headphone"), current) {
        (true, _) => ph::HEADPHONES,
        (_, true) => ph::SPEAKER_HIGH,
        _ => ph::SPEAKER_NONE,
    };
    p.text(r.left_center() + vec2(18.0, 0.0), Align2::CENTER_CENTER, icon, theme::body(16.0), if eq { t.accent } else { t.dim });
    p.galley(pos2(r.left() + 32.0, r.center().y - text.size().y * 0.5), text, Color32::WHITE);
    q
}

fn switch(ui: &mut Ui, t: &Theme, on: bool, name: &str) -> Response {
    let (r, q) = ui.allocate_exact_size(vec2(46.0, 26.0), Sense::click());
    q.widget_info(|| WidgetInfo::selected(egui::Role::Switch, true, on, name));
    let a = ui.ctx().animate_bool_with_time(q.id, on, 0.12);
    let p = ui.painter();
    p.rect_filled(r, 13, mix(t.raised, t.accent, a));
    if q.has_focus() {
        p.rect_stroke(r.expand(2.0), 15, Stroke::new(1.0, t.text), StrokeKind::Inside);
    }
    p.circle_filled(pos2(egui::lerp(r.left() + 13.0..=r.right() - 13.0, a), r.center().y), 9.0, if on { t.on_accent } else { t.dim });
    q
}

/// Opens the window.
pub fn window() -> Result<(), String> {
    let viewport = egui::ViewportBuilder::default()
        .with_title("Speaker EQ")
        .with_app_id("speaker-eq")
        .with_inner_size([940.0, 700.0])
        .with_min_inner_size([830.0, 580.0]);
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native("speaker-eq", options, Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx, false)))))
        .map_err(|e| format!("The window could not be opened: {e}"))
}
