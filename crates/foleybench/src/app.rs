//! The window: how the parts are laid out, and the bar at the top.

use crate::{
    actions::Action,
    dialogs::Dialogs,
    panels::{self, Left},
    session::{After, Place, Session, Tool, Wake},
    settings::{Clock, Look, Settings},
    theme::{self, CONTRAST, DARK, LIGHT, Theme, body, medium, mix, mono},
    timeline::{self, clock_text, item},
    widgets::{self, icon},
};
use eframe::egui;
use egui::{
    Align2, Color32, ColorImage, Event, Frame, Margin, Panel, Rect, RichText, Sense, Stroke, TextureHandle, TextureOptions, Ui, pos2, vec2,
};
use egui_phosphor::regular as ph;
use foley_core::Time;
use std::{path::PathBuf, sync::Arc};

pub struct App {
    /// Files dropped from other programs, on Wayland. First, so it ends before the window.
    drops: Option<foley_drop::Drops>,
    pub s: Session,
    left: Left,
    dialogs: Dialogs,
    look: Option<(Look, bool, f32)>,
    picture: Option<(usize, PathBuf, TextureHandle)>,
    title: String,
    full: bool,
}

pub fn theme_of(l: Look) -> &'static Theme {
    match l {
        Look::Dark => &DARK,
        Look::Light => &LIGHT,
        Look::Contrast => &CONTRAST,
    }
}

impl App {
    pub fn new(ctx: &egui::Context, settings: Settings, silent: bool, files: Vec<PathBuf>) -> Self {
        ctx.set_fonts(theme::fonts());
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let c = ctx.clone();
        let wake: Wake = Arc::new(move || c.request_repaint());
        let mut s = Session::new(settings, silent, wake);
        let mut dialogs = Dialogs::default();
        if !silent && files.is_empty() {
            dialogs.recover = Session::recoverable();
        }
        if !files.is_empty() {
            s.import(files, Place::Track { track: s.track, at: Time::ZERO, peak: false });
        }
        App { drops: None, s, left: Left::default(), dialogs, look: None, picture: None, title: String::new(), full: false }
    }

    /// Starts listening for dropped files on the window's own connection.
    pub fn listen(&mut self, cc: &eframe::CreationContext<'_>) {
        let c = cc.egui_ctx.clone();
        self.drops = foley_drop::Drops::watch(cc, move || c.request_repaint());
    }

    fn take_drops(&mut self, ctx: &egui::Context) {
        let zoom = ctx.zoom_factor();
        let place = |x: f64, y: f64| pos2(x as f32 / zoom, y as f32 / zoom);
        while let Some(e) = self.drops.as_ref().and_then(|d| d.next()) {
            match e {
                foley_drop::Event::Over(x, y) => self.s.view.drop_at = Some(place(x, y)),
                foley_drop::Event::Gone => self.s.view.drop_at = None,
                foley_drop::Event::Dropped(x, y, list) => {
                    self.s.view.drop_at = None;
                    let files = list.iter().filter_map(|l| from_uri(l)).filter(|p| p.exists()).collect();
                    timeline::drop_files(&mut self.s, files, place(x, y));
                }
            }
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        // Copy and paste arrive as their own events and not as keys.
        let events = ctx.input(|i| i.events.clone());
        let typing = ctx.egui_wants_keyboard_input();
        if self.dialogs.takes_keys() || typing || self.s.view.export || self.s.view.palette || self.s.ask.is_some() {
            return;
        }
        for e in events {
            match e {
                Event::Copy => {
                    self.s.run(Action::Copy);
                    ctx.copy_text("Foleybench clips".into());
                }
                Event::Cut => {
                    self.s.run(Action::Cut);
                    ctx.copy_text("Foleybench clips".into());
                }
                Event::Paste(text) => {
                    let files = paths_in(&text);
                    if files.is_empty() {
                        self.s.run(Action::Paste)
                    } else {
                        self.s.import(files, Place::Track { track: self.s.track, at: self.s.cursor, peak: false })
                    }
                }
                _ => {}
            }
        }
        // While something is dragged, Escape belongs to the drag.
        let dragging = self.s.view.drag.is_some();
        for a in self.s.keys.clone().pressed(ctx) {
            if !(dragging && a == Action::SelectNone) {
                self.s.run(a);
            }
        }
    }

    /// Saves the state of the window for the next start.
    fn close(&mut self) {
        self.s.settings.save();
    }
}

/// File paths in copied text, as file managers put them there.
fn paths_in(text: &str) -> Vec<PathBuf> {
    let list = text.lines().map(|l| l.trim()).filter(|l| !l.is_empty() && *l != "copy" && *l != "cut");
    list.filter_map(from_uri).filter(|p| p.is_absolute() && p.exists()).collect()
}

/// `file:///a%20b.wav` or a plain path.
pub fn from_uri(l: &str) -> Option<PathBuf> {
    let Some(rest) = l.strip_prefix("file://") else { return Some(PathBuf::from(l)) };
    let rest = &rest[rest.find('/')?..];
    let b = rest.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = rest.get(i + 1..i + 3).filter(|_| b[i] == b'%').and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).ok().map(PathBuf::from)
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let look = (self.s.settings.look, self.s.settings.calm, self.s.settings.scale);
        if self.look != Some(look) {
            theme::apply(ctx, theme_of(look.0), look.1);
            ctx.set_zoom_factor(look.2);
            self.look = Some(look);
        }
        self.keys(ctx);
        self.take_drops(ctx);
        let held = ctx.input(|i| i.pointer.any_down());
        self.s.tick(held);
        if self.s.busy() {
            ctx.request_repaint();
        } else if self.s.mix_due()
            || self.s.history.is_changed()
            || !self.s.toasts.is_empty()
            || self.s.levels.values().any(|l| l[0] + l[1] > 0.0)
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let title = format!("{}{} – Foleybench", if self.s.history.is_changed() { "• " } else { "" }, self.s.project().name);
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        if self.full != self.s.view.fullscreen {
            self.full = self.s.view.fullscreen;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.full));
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.s.quit && self.s.history.is_changed() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.s.ask = Some(After::Quit);
        }
        if self.s.quit {
            self.close();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let t = theme_of(self.s.settings.look);
        let flat = |m: i8| Frame::new().fill(t.base).inner_margin(Margin::same(m));
        let s = &mut self.s;
        Panel::top("bar").frame(Frame::new().fill(t.base).inner_margin(Margin::symmetric(8, 5))).show(ui, |ui| bar(ui, s, t));
        if s.settings.show_mixer {
            Panel::bottom("mixer")
                .resizable(true)
                .default_size(250.0)
                .size_range(170.0..=460.0)
                .frame(flat(6))
                .show(ui, |ui| panels::mixer(ui, s, t));
        }
        // In a narrow window the timeline keeps its room and the panels step aside.
        let mut room = ui.available_width() - 480.0;
        let show_left = s.settings.show_left && room >= 260.0;
        room -= if show_left { 268.0 } else { 0.0 };
        let show_right = s.settings.show_right && room >= 250.0;
        if show_left {
            Panel::left("left")
                .resizable(true)
                .default_size(268.0)
                .size_range(210.0..=440.0)
                .frame(flat(10))
                .show(ui, |ui| panels::left(ui, s, t, &mut self.left));
        }
        if show_right {
            Panel::right("right")
                .resizable(true)
                .default_size(300.0)
                .size_range(250.0..=480.0)
                .frame(flat(10))
                .show(ui, |ui| panels::right(ui, s, t));
        }
        let video = s.project().video.is_some() && s.settings.show_video && !s.view.video_window;
        if video {
            Panel::top("video")
                .resizable(true)
                .default_size(270.0)
                .size_range(110.0..=640.0)
                .frame(Frame::new().fill(t.deep))
                .show(ui, |ui| picture(ui, s, t, &mut self.picture));
        }
        egui::CentralPanel::default().frame(Frame::new().fill(t.base)).show(ui, |ui| {
            tools(ui, s, t);
            timeline::show(ui, s, t);
        });
        if s.view.video_window && s.project().video.is_some() {
            let b = egui::ViewportBuilder::default()
                .with_title("Foleybench video")
                .with_app_id("foleybench")
                .with_inner_size(vec2(960.0, 540.0));
            let open = ui.ctx().show_viewport_immediate(egui::ViewportId::from_hash_of("video"), b, |ui, _| {
                Frame::new().fill(Color32::BLACK).show(ui, |ui| picture(ui, s, t, &mut self.picture));
                // The space bar should play from here too.
                if ui.input(|i| i.key_pressed(egui::Key::Space)) {
                    s.run(Action::PlayPause);
                }
                if s.playing {
                    ui.ctx().request_repaint();
                }
                !ui.input(|i| i.viewport().close_requested())
            });
            s.view.video_window = open;
        }
        self.dialogs.show(ui, s, t);
        toasts(ui, s, t);
    }
}

fn menus(ui: &mut Ui, s: &mut Session) {
    use Action::*;
    let mut add = |name: &str, list: &[&[Action]]| {
        ui.menu_button(name, |ui| {
            ui.set_min_width(250.0);
            for (i, g) in list.iter().enumerate() {
                if i > 0 {
                    ui.separator();
                }
                g.iter().for_each(|a| item(ui, s, *a));
            }
            if name == "File" && !s.settings.recent.is_empty() {
                ui.separator();
                ui.menu_button("Open recent", |ui| {
                    for (i, p) in s.settings.recent.clone().iter().enumerate() {
                        if ui.button(p.file_stem().unwrap_or_default().to_string_lossy()).on_hover_text(p.display().to_string()).clicked() {
                            s.safely(After::OpenRecent(i));
                            ui.close();
                        }
                    }
                });
            }
        });
    };
    add("File", &[&[New, Open, Save, SaveAs], &[Import, ReplaceVideo, Export, Collect], &[Settings, Quit]]);
    add("Edit", &[&[Undo, Redo, History], &[Cut, Copy, Paste, Duplicate, Delete, RippleDelete], &[SelectAll, SelectNone], &[Palette]]);
    add(
        "Clip",
        &[
            &[Split, SplitAll, TrimStart, TrimEnd, Crossfade, FadeIn, FadeOut, NoFades],
            &[Normalize, MatchLoudness, GainUp, GainDown, LineKey, ClearLine, MuteClip],
            &[Reverse, Loop, KeepPitch, ResetSpeed, Variation, Similar],
            &[RemoveSilence, SplitHits, Duck, PeakToPlayhead, ToPlayhead],
            &[Group, Ungroup, Bounce, Merge, CopyEffects, PasteEffects],
        ],
    );
    add("Track", &[&[AddTrack, AddBus, DuplicateTrack, DeleteTrack], &[MuteTrack, SoloTrack, ShowLanes, CloseGaps]]);
    add("Mark", &[&[AddMarker, AddRegion, LoopSelection, LoopToggle], &[Draft, CutsToMarkers, HitsToMarkers, FindTempo], &[ClearMarkers]]);
    add(
        "View",
        &[
            &[ZoomIn, ZoomOut, ZoomFit, ZoomSelection],
            &[ShowLeft, ShowRight, ShowMixer, ShowVideo, VideoWindow, Fullscreen],
            &[Spectrogram, Snap, Follow],
        ],
    );
    add("Help", &[&[Sample, Shortcuts], &[About]]);
}

fn bar(ui: &mut Ui, s: &mut Session, t: &Theme) {
    use Action::*;
    ui.horizontal(|ui| {
        let wide = ui.available_width() > 900.0;
        if wide {
            // The menu would otherwise claim the whole width.
            let menu = egui::UiBuilder::new().max_rect(Rect::from_min_size(ui.cursor().min, vec2(312.0, 26.0)));
            ui.scope_builder(menu, |ui| egui::MenuBar::new().ui(ui, |ui| menus(ui, s)));
        } else {
            ui.menu_button(RichText::new(ph::LIST).size(16.0), |ui| menus(ui, s)).response.on_hover_text("Menu");
        }
        ui.separator();
        ui.spacing_mut().item_spacing.x = 2.0;
        for (g, a) in [(ph::SKIP_BACK, Home), (if s.playing { ph::PAUSE } else { ph::PLAY }, PlayPause), (ph::SKIP_FORWARD, End)] {
            if icon(ui, t, g, &s.keys.hint(a), a == PlayPause && s.playing).clicked() {
                s.run(a);
            }
        }
        if icon(ui, t, ph::REPEAT, &s.keys.hint(LoopToggle), s.project().looping).clicked() {
            s.run(LoopToggle);
        }
        if icon(ui, t, ph::METRONOME, &s.keys.hint(Metronome), s.metronome).clicked() {
            s.run(Metronome);
        }
        let on = s.take.is_some();
        if icon(ui, t, ph::RECORD, &s.keys.hint(Record), on).clicked() {
            s.run(Record);
        }
        if let Some(k) = &s.take {
            // The level of the microphone, red when it is too loud.
            let (r, _) = ui.allocate_exact_size(vec2(46.0, 8.0), Sense::hover());
            ui.painter().rect_filled(r, 2, t.deep);
            let w = widgets::db_unit(foley_core::gain_to_db(k.peak)) * r.width();
            ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(w, r.height())), 2, if k.peak > 0.98 { t.bad } else { t.good });
        }
        ui.add_space(8.0);
        let (r, q) = ui.allocate_exact_size(vec2(132.0, 26.0), Sense::click());
        ui.painter().rect_filled(r, 5, t.deep);
        ui.painter().text(
            r.center(),
            Align2::CENTER_CENTER,
            clock_text(s.project(), s.settings.clock, s.cursor),
            mono(16.0),
            if s.playing { t.accent } else { t.text },
        );
        if q.clicked() {
            s.settings.clock = match s.settings.clock {
                Clock::Timecode => Clock::Frames,
                Clock::Frames => Clock::Seconds,
                Clock::Seconds => Clock::Beats,
                Clock::Beats | Clock::Samples => Clock::Timecode,
            };
        }
        q.on_hover_text("Click to show frames, seconds or beats");
        if s.playing && s.speed != 1.0 {
            ui.label(RichText::new(format!("{:+.0}×", s.speed)).font(mono(12.0)).color(t.accent));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let text = RichText::new(format!("{} Export", ph::EXPORT)).font(medium(12.5)).color(t.on_accent);
            if ui.add(egui::Button::new(text).fill(t.accent)).on_hover_text(s.keys.hint(Export)).clicked() {
                s.run(Export);
            }
            if icon(ui, t, ph::GEAR_SIX, &s.keys.hint(Settings), false).clicked() {
                s.run(Settings);
            }
            ui.add_space(4.0);
            output(ui, s, t, wide);
        });
    });
}

fn volume(ui: &mut Ui, s: &mut Session) {
    let mut v = s.settings.volume * 100.0;
    ui.spacing_mut().slider_width = 80.0;
    let q = ui
        .add(egui::Slider::new(&mut v, 0.0..=100.0).show_value(false))
        .on_hover_text(format!("Volume of this app: {v:.0} %. The export is not affected."))
        .accessible_name("App volume");
    if q.changed() {
        s.set_volume(v / 100.0);
    }
    if q.drag_stopped() {
        s.settings.save();
    }
}

fn output(ui: &mut Ui, s: &mut Session, t: &Theme, wide: bool) {
    if wide {
        volume(ui, s);
    }
    let o = s.output.as_ref().map(|o| o.info.clone());
    let glyph = match &o {
        Some(o) if o.bluetooth => ph::BLUETOOTH,
        Some(_) => ph::SPEAKER_HIGH,
        None => ph::SPEAKER_SLASH,
    };
    if s.listen > 0 {
        // A reminder, so that nobody mixes for a phone by mistake.
        let text = RichText::new(format!("{} {}", ph::EAR, crate::session::LISTEN[s.listen].0)).color(t.on_accent);
        if ui
            .add(egui::Button::new(text).fill(t.accent))
            .on_hover_text("The export is not affected. Click to hear the mix normally again")
            .clicked()
        {
            s.listen_as(0);
        }
    }
    let name =
        o.as_ref().map_or("No output".into(), |o| if wide { widgets::fit_text(ui, &o.name, body(12.0), 110.0) } else { String::new() });
    ui.menu_button(RichText::new(format!("{glyph} {name}")), |ui| {
        ui.set_min_width(250.0);
        if ui.selectable_label(s.settings.device.is_none(), "Same as the system").clicked() {
            s.set_device(None);
            ui.close();
        }
        for d in s.devices.clone() {
            let on = s.settings.device.as_deref() == Some(&d.id);
            let text = format!("{} {}", if d.bluetooth { ph::BLUETOOTH } else { ph::SPEAKER_HIGH }, d.name);
            if ui.selectable_label(on, text).clicked() {
                s.set_device(Some(d.id.clone()));
                ui.close();
            }
        }
        ui.separator();
        if let Some(o) = s.output.as_ref().map(|o| o.info.clone()) {
            let known = s.settings.delay.get(&o.id).copied();
            let text = known.map_or("Measure its delay with the microphone".into(), |ms| format!("Measure its delay again ({ms:.0} ms)"));
            let b = ui.add_enabled(!s.is_measuring(), egui::Button::new(text));
            if b.on_hover_text(
                "Plays five short chirps and listens for them, so that picture and sound stay together. The recording is not kept.",
            )
            .clicked()
            {
                s.run(Action::MeasureDelay);
                ui.close();
            }
        }
        ui.menu_button(format!("{} Listen as if on", ph::EAR), |ui| {
            for (i, l) in crate::session::LISTEN.iter().enumerate() {
                if ui.selectable_label(s.listen == i, l.0).clicked() {
                    s.listen_as(i);
                    ui.close();
                }
            }
        });
        ui.menu_button(format!("{} Microphone", ph::MICROPHONE), |ui| {
            if ui.selectable_label(s.settings.input.is_none(), "Same as the system").clicked() {
                s.settings.input = None;
                ui.close();
            }
            for d in s.inputs.clone() {
                if ui.selectable_label(s.settings.input.as_deref() == Some(&d.id), &d.name).clicked() {
                    s.settings.input = Some(d.id.clone());
                    ui.close();
                }
            }
        });
        ui.separator();
        if ui.button("Look again").clicked() {
            s.open_output();
        }
        if let Some(o) = &s.output {
            ui.label(RichText::new(format!("{:.0} % of the time used, {} dropouts", s.load * 100.0, o.dropouts())).size(11.0).color(t.dim));
        }
    });
}

fn tools(ui: &mut Ui, s: &mut Session, t: &Theme) {
    Frame::new().fill(t.base).inner_margin(Margin::symmetric(8, 4)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            use Action::*;
            for (tool, g, a) in [
                (Tool::Select, ph::CURSOR, ToolSelect),
                (Tool::Range, ph::SELECTION, ToolRange),
                (Tool::Razor, ph::SCISSORS, ToolRazor),
                (Tool::Ripple, ph::ARROW_LINE_RIGHT, ToolRipple),
                (Tool::Roll, ph::ARROWS_HORIZONTAL, ToolRoll),
                (Tool::Slip, ph::SWAP, ToolSlip),
                (Tool::Slide, ph::ARROWS_OUT_LINE_HORIZONTAL, ToolSlide),
                (Tool::Stretch, ph::ARROWS_IN_LINE_HORIZONTAL, ToolStretch),
                (Tool::Pen, ph::PEN_NIB, ToolPen),
                (Tool::Hand, ph::HAND, ToolHand),
            ] {
                if icon(ui, t, g, &s.keys.hint(a), s.tool == tool).clicked() {
                    s.run(a);
                }
            }
            ui.add_space(6.0);
            if icon(ui, t, ph::MAGNET, &s.keys.hint(Snap), s.settings.snap).clicked() {
                s.run(Snap);
            }
            if icon(ui, t, ph::TARGET, "Line up sounds by their loudest moment", s.settings.snap_peak).clicked() {
                s.settings.snap_peak ^= true;
            }
            if icon(ui, t, ph::MAP_PIN, &s.keys.hint(AddMarker), false).clicked() {
                s.run(AddMarker);
            }
            ui.add_space(6.0);
            if icon(ui, t, ph::MAGNIFYING_GLASS_MINUS, &s.keys.hint(ZoomOut), false).clicked() {
                s.run(ZoomOut);
            }
            if icon(ui, t, ph::MAGNIFYING_GLASS_PLUS, &s.keys.hint(ZoomIn), false).clicked() {
                s.run(ZoomIn);
            }
            if icon(ui, t, ph::ARROWS_OUT, &s.keys.hint(ZoomFit), false).clicked() {
                s.run(ZoomFit);
            }
            ui.add_space(8.0);
            let right = 118.0;
            if ui.available_width() < right + 60.0 {
                return;
            }
            ui.allocate_ui(vec2((ui.available_width() - right).max(60.0), 24.0), |ui| timeline::overview(ui, s, t));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 1.0;
                for (g, a, on) in [
                    (ph::SLIDERS_HORIZONTAL, ShowRight, s.settings.show_right),
                    (ph::FADERS, ShowMixer, s.settings.show_mixer),
                    (ph::FILM_STRIP, ShowVideo, s.settings.show_video),
                    (ph::MUSIC_NOTES, ShowLeft, s.settings.show_left),
                ] {
                    if icon(ui, t, g, &s.keys.hint(a), on).clicked() {
                        s.run(a);
                    }
                }
            });
        });
    });
}

fn picture(ui: &mut Ui, s: &mut Session, t: &Theme, tex: &mut Option<(usize, PathBuf, TextureHandle)>) {
    let r = ui.available_rect_before_wrap();
    let q = ui.allocate_rect(r, Sense::click());
    q.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, true, "Video"));
    if q.clicked() {
        s.run(Action::PlayPause);
    }
    let Some(v) = &s.video else { return };
    let want = s.frame_index().map(|i| i.min(v.preview.ready().saturating_sub(1)));
    if let Some(i) = want
        && tex.as_ref().is_none_or(|x| x.0 != i || x.1 != v.path)
        && let Some(f) = v.preview.frame(i)
    {
        let img = ColorImage::from_rgb([f.width, f.height], &f.rgb);
        match tex {
            Some((n, p, h)) => {
                h.set(img, TextureOptions::LINEAR);
                (*n, *p) = (f.index, v.path.clone());
            }
            None => *tex = Some((f.index, v.path.clone(), ui.ctx().load_texture("video", img, TextureOptions::LINEAR))),
        }
    }
    match tex {
        Some((_, p, h)) if *p == v.path && want.is_some() => {
            let size = h.resolution_vec2();
            let k = (r.width() / size.x).min(r.height() / size.y);
            let at = Rect::from_center_size(r.center(), size * k);
            ui.painter().image(h.id(), at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        _ => {
            let text = if want.is_none() { "The video has ended here" } else { "Preparing the picture…" };
            ui.painter().text(r.center(), Align2::CENTER_CENTER, text, body(13.0), t.dim);
        }
    }
    q.context_menu(|ui| {
        item(ui, s, Action::VideoWindow);
        item(ui, s, Action::Draft);
        item(ui, s, Action::CutsToMarkers);
        if ui.button("Remove the video").clicked() {
            s.history.edit("Remove video", |p| p.video = None);
            ui.close();
        }
    });
}

fn toasts(ui: &Ui, s: &mut Session, t: &Theme) {
    let screen = ui.ctx().content_rect();
    let mut y = screen.bottom() - 74.0;
    let mut gone = None;
    for (i, m) in s.toasts.iter().enumerate().rev().take(4) {
        let a = egui::Area::new(egui::Id::unique(("toast", i)))
            .order(egui::Order::Foreground)
            .sense(Sense::click())
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(pos2(screen.center().x, y));
        let r = a.show(ui.ctx(), |ui| {
            let fill = if m.bad { mix(t.raised, t.bad, 0.25) } else { t.raised };
            Frame::new()
                .fill(fill)
                .stroke(Stroke::new(1.0, if m.bad { t.bad } else { t.line }))
                .corner_radius(8)
                .inner_margin(Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.set_max_width(520.0);
                    ui.label(RichText::new(&m.text).color(t.text));
                })
        });
        if r.response.clicked() {
            gone = Some(i);
        }
        y -= r.response.rect.height() + 6.0;
    }
    if let Some(i) = gone {
        s.toasts.remove(i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_files_are_recognised() {
        assert_eq!(from_uri("file:///tmp/a%20b.wav"), Some(PathBuf::from("/tmp/a b.wav")));
        assert_eq!(from_uri("file://host/tmp/x"), Some(PathBuf::from("/tmp/x")));
        assert_eq!(from_uri("/tmp/100%.wav"), Some(PathBuf::from("/tmp/100%.wav")));
        assert!(paths_in("just some words\nnothing").is_empty());
    }
}
