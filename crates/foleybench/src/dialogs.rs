//! Windows: export, settings, shortcuts, command palette, history, about.

use crate::{
    actions::{Action, Keymap, Keys, show},
    session::{After, Picked, Session},
    settings::{Clock, Follow, Look},
    theme::{Theme, body, medium, mix, mono, semibold},
    widgets::section,
};
use egui::{Align2, Id, Key, KeyboardShortcut, Modal, RichText, Sense, Ui, vec2};
use foley_core::*;
use foley_engine::{
    Job, Render,
    loudness::{Loudness, TARGETS},
    prepare,
};
use foley_link::{
    Kind,
    keys::{Form, analyse},
};
use foley_media::{Format, Quality};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        mpsc::{Receiver, channel},
    },
};

#[derive(Copy, Clone, PartialEq)]
enum What {
    Mix,
    Video,
    Stems,
    App,
    Keys,
}

/// Where the files went, how loud the last one is, and how many there are.
type Exported = (PathBuf, Option<Loudness>, usize);

struct Running {
    progress: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    done: Receiver<Result<Exported, String>>,
}

pub struct Dialogs {
    what: What,
    kind: Kind,
    form: Form,
    /// How slowly keyframe values fall after a peak.
    fall: f32,
    /// Keyframes from the selected track instead of the whole mix.
    of_track: bool,
    part: bool,
    tail: bool,
    to: Option<PathBuf>,
    running: Option<Running>,
    finished: Option<Exported>,
    query: String,
    row: usize,
    recording: Option<Action>,
    filter: String,
    pub recover: Option<(PathBuf, Option<PathBuf>)>,
}

impl Default for Dialogs {
    fn default() -> Self {
        Dialogs {
            what: What::Mix,
            kind: Kind::AfterEffects,
            form: Form::AfterEffects,
            fall: 0.8,
            of_track: false,
            part: false,
            tail: true,
            to: None,
            running: None,
            finished: None,
            query: String::new(),
            row: 0,
            recording: None,
            filter: String::new(),
            recover: None,
        }
    }
}

fn window<R>(ui: &Ui, name: &str, width: f32, add: impl FnOnce(&mut Ui) -> R) -> bool {
    let frame = egui::Frame::popup(ui.style()).inner_margin(18).corner_radius(10);
    let m = Modal::new(Id::unique(name)).frame(frame).show(ui.ctx(), |ui| {
        ui.set_width(width);
        ui.label(RichText::new(name).font(semibold(17.0)));
        ui.add_space(8.0);
        add(ui);
    });
    m.should_close()
}

impl Dialogs {
    /// Whether a shortcut is being recorded, so keys must not do anything else.
    pub fn takes_keys(&self) -> bool {
        self.recording.is_some()
    }

    pub fn show(&mut self, ui: &mut Ui, s: &mut Session, t: &Theme) {
        self.poll(s);
        if s.view.export {
            self.export(ui, s, t);
        }
        if s.view.settings {
            self.settings(ui, s, t);
        }
        if s.view.shortcuts {
            self.shortcuts(ui, s, t);
        }
        if s.view.palette {
            self.palette(ui, s, t);
        }
        if s.view.history {
            self.history(ui, s, t);
        }
        if s.view.about && about(ui, t) {
            s.view.about = false;
        }
        if let Some(a) = s.ask {
            ask(ui, s, a);
        }
        if let Some((file, from)) = self.recover.clone() {
            window(ui, "Recover your work?", 380.0, |ui| {
                let name =
                    from.as_ref().and_then(|p| p.file_name()).map_or("An unsaved project".into(), |n| n.to_string_lossy().to_string());
                ui.label(format!("{name} was open when Foleybench last stopped, with changes that were not saved."));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Recover").clicked() {
                        s.recover(&file, from.clone());
                        self.recover = None;
                    }
                    if ui.button("Throw away").clicked() {
                        Session::forget(&file);
                        self.recover = None;
                    }
                });
            });
        }
    }

    fn poll(&mut self, s: &mut Session) {
        if let Some(p) = s.view.export_to.take() {
            self.to = Some(p);
            self.start(s);
        }
        let Some(r) = &self.running else { return };
        match r.done.try_recv() {
            Ok(Ok(x)) => {
                self.finished = Some(x);
                self.running = None;
            }
            Ok(Err(e)) => {
                self.running = None;
                if e != "stopped" {
                    s.complain(e);
                }
            }
            Err(_) => {}
        }
    }

    fn export(&mut self, ui: &mut Ui, s: &mut Session, t: &Theme) {
        let p = s.project().clone();
        let mut close = false;
        let shut = window(ui, "Export", 520.0, |ui| {
            if let Some((path, l, n)) = &self.finished.clone() {
                ui.label(RichText::new("Done").font(semibold(15.0)).color(t.good));
                ui.label(if *n > 1 { format!("{n} files in {}", path.display()) } else { path.display().to_string() });
                if let Some(l) = l.filter(|l| l.integrated.is_finite()) {
                    ui.label(RichText::new(format!("{:.1} LUFS, true peak {:.1} dBTP", l.integrated, l.true_peak)).font(mono(12.0)));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Show in folder").clicked() {
                        let dir = if *n > 1 { path.clone() } else { path.parent().map(PathBuf::from).unwrap_or_default() };
                        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
                    }
                    if ui.button("Close").clicked() {
                        self.finished = None;
                        close = true;
                    }
                });
                return;
            }
            if let Some(r) = &self.running {
                let v = f32::from_bits(r.progress.load(Relaxed));
                ui.add(egui::ProgressBar::new(v).show_percentage()).accessible_name("Export progress");
                ui.label(RichText::new("You can keep working. Closing this window does not stop the export.").color(t.dim));
                if ui.button("Stop").clicked() {
                    r.stop.store(true, Relaxed);
                }
                ui.ctx().request_repaint();
                return;
            }
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.what, What::Mix, "Sound file");
                ui.add_enabled_ui(p.video.is_some(), |ui| {
                    ui.selectable_value(&mut self.what, What::Video, "Video with new sound").on_disabled_hover_text("Add a video first")
                });
                ui.selectable_value(&mut self.what, What::Stems, "One file per track");
                ui.selectable_value(&mut self.what, What::App, "Other apps");
                ui.selectable_value(&mut self.what, What::Keys, "Keyframes");
            });
            ui.add_space(4.0);
            let what = match self.what {
                What::Mix => "The finished mix.",
                What::Video => "A copy of your video with this mix. The picture is not encoded again, so it keeps its quality.",
                What::Stems => "Every track by itself, all equally long, so they line up in any other program.",
                What::App => "The arrangement itself, to go on working somewhere else.",
                What::Keys => "Numbers per frame that follow the sound, to drive an animation.",
            };
            ui.label(RichText::new(what).color(t.dim));
            if self.what == What::App || self.what == What::Keys {
                self.others(ui, s, t);
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let text = RichText::new("Choose where…").color(t.on_accent).font(semibold(12.5));
                    if ui.add_enabled(s.pool.loading() == 0, egui::Button::new(text).fill(t.accent)).clicked() {
                        self.choose(s);
                    }
                    close |= ui.button("Cancel").clicked();
                });
                return;
            }
            section(ui, t, "Format");
            if self.what != What::Video {
                ui.horizontal_wrapped(|ui| {
                    for f in Format::ALL {
                        ui.selectable_value(&mut s.settings.format, f, f.name());
                    }
                });
            }
            let (f, q) = (s.settings.format, &mut s.settings.quality);
            if self.what != What::Video && f.exact() {
                ui.horizontal(|ui| {
                    for (b, n) in [(16, "16 bit"), (24, "24 bit"), (32, "32 bit float")] {
                        if b < 32 || f != Format::Flac {
                            ui.selectable_value(&mut q.bits, b, n);
                        }
                    }
                    if q.bits < 32 {
                        ui.checkbox(&mut q.dither, "Dither").on_hover_text("Hides rounding under a trace of noise. Leave it on.");
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    for k in [128, 192, 256, 320] {
                        ui.selectable_value(&mut q.kbps, k, format!("{k} kbit/s"));
                    }
                });
            }
            section(ui, t, "Loudness");
            let now = s.mix.loudness.map(|l| l.integrated).filter(|l| l.is_finite());
            let name = s.settings.target.and_then(|i| TARGETS.get(i)).map_or("As mixed".into(), |x| format!("{:.0} LUFS  {}", x.1, x.0));
            let list = egui::ComboBox::from_id_salt("target").width(300.0).selected_text(name).show_ui(ui, |ui| {
                ui.selectable_value(&mut s.settings.target, None, "As mixed");
                for (i, x) in TARGETS.iter().enumerate() {
                    ui.selectable_value(&mut s.settings.target, Some(i), format!("{:.0} LUFS  {}", x.1, x.0));
                }
            });
            list.response.accessible_name("Loudness");
            if let Some(n) = now {
                ui.label(RichText::new(format!("The mix is at {n:.1} LUFS now.")).color(t.dim));
            }
            section(ui, t, "Part");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.part, false, "Everything");
                let r = s.range.or(p.loop_range);
                ui.add_enabled_ui(r.is_some(), |ui| ui.selectable_value(&mut self.part, true, "Selection or loop"));
                if r.is_none() {
                    self.part = false;
                }
                ui.checkbox(&mut self.tail, "Let the end ring out").on_hover_text("Adds time for reverb and echoes after the last sound");
            });
            // Say what is wrong before the work, not after.
            let mut warn: Vec<String> = vec![];
            if !s.missing.is_empty() {
                warn.push(format!("{} files are missing and will be silent.", s.missing.len()));
            }
            if s.settings.target.is_none()
                && s.mix.loudness.is_some_and(|l| l.true_peak > 0.0)
                && (self.what == What::Video || !f.exact() || s.settings.quality.bits < 32)
            {
                warn.push(
                    "The mix goes over full level and will distort. Lower the master, add a limiter there, or choose a loudness.".into(),
                );
            }
            if p.tracks.iter().any(|t| t.solo) {
                warn.push("Some tracks are soloed. The others will not be in the file.".into());
            }
            if p.clips().next().is_none() {
                warn.push("There is no sound in this project yet.".into());
            }
            if s.pool.loading() > 0 {
                warn.push("Some sounds are still loading.".into());
            }
            for w in warn {
                ui.add_space(4.0);
                egui::Frame::new().fill(mix(t.base, t.accent, 0.16)).corner_radius(6).inner_margin(8).show(ui, |ui| ui.label(w));
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let text = RichText::new("Choose where…").color(t.on_accent).font(semibold(12.5));
                if ui.add_enabled(s.pool.loading() == 0, egui::Button::new(text).fill(t.accent)).clicked() {
                    self.choose(s);
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
        if shut || close {
            s.view.export = false;
            self.finished = None;
            s.settings.save();
        }
    }

    fn others(&mut self, ui: &mut Ui, s: &mut Session, t: &Theme) {
        if self.what == What::App {
            section(ui, t, "Open it in");
            ui.horizontal_wrapped(|ui| {
                for k in Kind::ALL {
                    ui.selectable_value(&mut self.kind, k, k.name());
                }
            });
            ui.add_space(4.0);
            ui.label(RichText::new(self.kind.help()).color(t.dim));
            let p = s.project();
            if p.tracks.iter().chain([&p.master]).any(|t| t.effects.iter().any(|e| e.on))
                && !matches!(self.kind, Kind::Markers | Kind::CueSheet)
            {
                ui.add_space(4.0);
                egui::Frame::new().fill(mix(t.base, t.accent, 0.16)).corner_radius(6).inner_margin(8).show(ui, |ui| {
                    ui.label("Effects on tracks and on the master do not come along. Effects on clips do: those clips are rendered into new files. For the exact mix, export a sound file as well.")
                });
            }
            return;
        }
        section(ui, t, "Use them in");
        ui.horizontal_wrapped(|ui| {
            for f in Form::ALL {
                ui.selectable_value(&mut self.form, f, f.name());
            }
        });
        ui.add_space(4.0);
        ui.label(RichText::new(self.form.help()).color(t.dim));
        section(ui, t, "Follow");
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.of_track, false, "The whole mix");
            let name = s.project().track(s.track).map(|t| t.name.clone()).unwrap_or_default();
            ui.selectable_value(&mut self.of_track, true, format!("Only {name}"));
        });
        ui.horizontal(|ui| {
            ui.label("Fall back");
            ui.add(egui::Slider::new(&mut self.fall, 0.0..=0.97).show_value(false)).accessible_name("Fall back");
            ui.label(
                RichText::new(if self.fall < 0.4 {
                    "quickly"
                } else if self.fall < 0.85 {
                    "smoothly"
                } else {
                    "slowly"
                })
                .color(t.dim),
            );
        });
    }

    fn write_other(&mut self, s: &mut Session, to: PathBuf) {
        let text = if self.what == What::App {
            // Rendered clips go into a folder beside the file.
            let dir = to.with_file_name(format!("{} sounds", to.file_stem().unwrap_or_default().to_string_lossy()));
            match s.flatten(&dir) {
                Ok(p) => self.kind.write(&p),
                Err(e) => return s.complain(e),
            }
        } else {
            let (track, p) = (s.track, s.project().clone());
            let only = if self.of_track && track != MASTER { Some(vec![track]) } else { None };
            let o = Render { range: s.range.filter(|_| self.part), tail: false, only, ..Render::default() };
            let Some(r) = foley_engine::render(&p, &mut s.pool, &o, |_| true) else { return };
            analyse(&r.l, &r.r, r.rate, p.fps, o.range.map_or(Time::ZERO, |r| r.0), self.fall).write(self.form)
        };
        match std::fs::write(&to, text) {
            Ok(()) => self.finished = Some((to, None, 1)),
            Err(e) => s.complain(e.to_string()),
        }
    }

    fn choose(&self, s: &Session) {
        let (name, f) = (s.project().name.clone(), s.settings.format);
        match self.what {
            What::App | What::Keys => {
                let (e, n) =
                    if self.what == What::App { (self.kind.ending(), self.kind.name()) } else { (self.form.ending(), self.form.name()) };
                s.pick(move |d| {
                    d.set_title("Export").set_file_name(format!("{name}.{e}")).add_filter(n, &[e]).save_file().map(Picked::Export)
                })
            }
            What::Stems => s.pick(|d| d.set_title("Put the files into").pick_folder().map(Picked::Export)),
            What::Mix => s.pick(move |d| {
                d.set_title("Export")
                    .set_file_name(format!("{name}.{}", f.ending()))
                    .add_filter(f.name(), &[f.ending()])
                    .save_file()
                    .map(Picked::Export)
            }),
            What::Video => {
                let v = s.project().video.as_ref().map(|v| v.path.clone()).unwrap_or_default();
                let e = v.extension().unwrap_or_default().to_string_lossy().to_string();
                let stem = v.file_stem().unwrap_or_default().to_string_lossy().to_string();
                s.pick(move |d| d.set_title("Export video").set_file_name(format!("{stem} with sound.{e}")).save_file().map(Picked::Export))
            }
        }
    }

    fn start(&mut self, s: &mut Session) {
        let Some(to) = self.to.take() else { return };
        if self.what == What::App || self.what == What::Keys {
            return self.write_other(s, to);
        }
        let p = s.project().clone();
        let video = p.video.clone().filter(|_| self.what == What::Video);
        let range = if let Some(v) = &video {
            Some((v.start, v.start + v.len))
        } else if self.part {
            s.range.or(p.loop_range)
        } else {
            None
        };
        let target = s.settings.target.and_then(|i| TARGETS.get(i)).map(|x| (x.1, x.2));
        let tail = self.tail && video.is_none();
        let (f, q): (Format, Quality) = (s.settings.format, s.settings.quality);
        let mut jobs: Vec<(Job, PathBuf)> = vec![];
        if self.what == What::Stems {
            for (i, tr) in p.tracks.iter().enumerate().filter(|(_, t)| !t.clips.is_empty()) {
                let name: String = tr.name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).collect();
                let o = Render {
                    range: range.or(Some((Time::ZERO, p.end()))),
                    tail: false,
                    only: Some(vec![tr.id]),
                    target: None,
                    skip_master: true,
                };
                jobs.push((prepare(&p, &mut s.pool, &o), to.join(format!("{:02} {name}.{}", i + 1, f.ending()))));
            }
        } else {
            let mut path = to.clone();
            if self.what == What::Mix && Format::from_path(&path) != Some(f) {
                path.set_extension(f.ending());
            }
            jobs.push((prepare(&p, &mut s.pool, &Render { range, tail, target, ..Render::default() }), path));
        }
        if jobs.is_empty() {
            return s.toast("There is nothing to export yet.");
        }
        let (tx, done) = channel();
        let (progress, stop) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicBool::new(false)));
        let (pr, st) = (progress.clone(), stop.clone());
        self.running = Some(Running { progress, stop, done });
        std::thread::spawn(move || {
            let n = jobs.len();
            let mut last = None;
            let mut out = to;
            for (i, (job, path)) in jobs.into_iter().enumerate() {
                let r = job.run(|v| {
                    pr.store(((i as f32 + v * 0.95) / n as f32).to_bits(), Relaxed);
                    !st.load(Relaxed)
                });
                let Some(r) = r else {
                    let _ = tx.send(Err("stopped".into()));
                    return;
                };
                let done = match &video {
                    Some(v) => foley_media::mux(&v.path, &r.l, &r.r, r.rate, &path, q),
                    None => foley_media::write(&path, &r.l, &r.r, r.rate, f, q),
                };
                if let Err(e) = done {
                    let _ = tx.send(Err(e.to_string()));
                    return;
                }
                last = r.loudness;
                if n == 1 {
                    out = path;
                }
            }
            let _ = tx.send(Ok((out, last, n)));
        });
    }

    fn settings(&mut self, ui: &mut Ui, s: &mut Session, t: &Theme) {
        let before = s.settings.clone();
        let mut close = false;
        let shut = window(ui, "Settings", 470.0, |ui| {
            egui::ScrollArea::vertical().max_height(520.0).show(ui, |ui| {
                ui.set_width(ui.available_width() - 6.0);
                section(ui, t, "This project");
                let p = s.project().clone();
                ui.horizontal(|ui| {
                    ui.label("Frames per second");
                    let list = egui::ComboBox::from_id_salt("fps").selected_text(p.fps.label()).show_ui(ui, |ui| {
                        for r in FrameRate::COMMON {
                            if ui.selectable_label(p.fps == r, r.label()).clicked() {
                                s.history.edit("Frame rate", |p| p.fps = r);
                            }
                        }
                    });
                    list.response.accessible_name("Frames per second");
                    let mut bpm = p.tempo.bpm;
                    ui.label("Tempo");
                    if ui
                        .add(egui::DragValue::new(&mut bpm).range(20.0..=400.0).speed(0.1).max_decimals(2).suffix(" bpm"))
                        .accessible_name("Tempo")
                        .changed()
                    {
                        s.live(ui.input(|i| i.pointer.any_down()), "Tempo", |p| p.tempo.bpm = bpm);
                    }
                });
                let mut x = p.auto_crossfade;
                if ui.checkbox(&mut x, "Crossfade clips that overlap").changed() {
                    s.history.edit("Automatic crossfades", |p| p.auto_crossfade = x);
                }
                section(ui, t, "Look");
                ui.horizontal(|ui| {
                    for (l, n) in [(Look::Dark, "Dark"), (Look::Light, "Light"), (Look::Contrast, "High contrast")] {
                        ui.selectable_value(&mut s.settings.look, l, n);
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Size");
                    for x in [0.85, 1.0, 1.15, 1.3, 1.5] {
                        ui.selectable_value(&mut s.settings.scale, x, format!("{:.0} %", x * 100.0));
                    }
                });
                ui.checkbox(&mut s.settings.calm, "Less movement");
                ui.checkbox(&mut s.settings.wave_tint, "Colour waveforms by pitch: warm is low, blue is high");
                ui.checkbox(&mut s.settings.spectrum, "Show spectrograms: pitch upwards, brightness for level");
                ui.checkbox(&mut s.settings.wave_db, "Draw waveforms in decibels, so quiet parts are easier to see");
                section(ui, t, "Time");
                ui.horizontal_wrapped(|ui| {
                    for (c, n) in [
                        (Clock::Timecode, "Timecode"),
                        (Clock::Frames, "Frames"),
                        (Clock::Seconds, "Seconds"),
                        (Clock::Beats, "Bars and beats"),
                        (Clock::Samples, "Samples"),
                    ] {
                        ui.selectable_value(&mut s.settings.clock, c, n);
                    }
                });
                section(ui, t, "Snapping");
                ui.checkbox(&mut s.settings.snap, "Snap to clip edges, markers, cuts and the playhead. Hold Shift to turn it around");
                ui.checkbox(&mut s.settings.snap_hits, "Also to hits inside other sounds");
                ui.checkbox(&mut s.settings.snap_beats, "Also to beats");
                ui.checkbox(&mut s.settings.snap_frames, "Otherwise to whole frames");
                ui.checkbox(&mut s.settings.snap_peak, "Line up a sound by its loudest moment instead of its start");
                section(ui, t, "Playing");
                ui.checkbox(&mut s.settings.scrub, "Hear the sound while dragging the playhead");
                ui.checkbox(&mut s.settings.back_to_start, "Go back to where playing began when stopping");
                ui.horizontal(|ui| {
                    ui.label("Follow the playhead");
                    for (f, n) in [(Follow::Page, "By page"), (Follow::Smooth, "Smoothly"), (Follow::Off, "No")] {
                        ui.selectable_value(&mut s.settings.follow, f, n);
                    }
                });
                if let Some(o) = s.output.as_ref().map(|o| o.info.clone()) {
                    let mut ms = s.settings.delay.get(&o.id).copied().unwrap_or(0.0);
                    ui.horizontal(|ui| {
                        ui.label(format!("Extra delay of {}", o.name));
                        if ui
                            .add(egui::DragValue::new(&mut ms).range(-500.0..=1000.0).suffix(" ms").max_decimals(0))
                            .on_hover_text("Raise this when the picture is ahead of the sound")
                            .accessible_name("Extra delay")
                            .changed()
                        {
                            s.settings.delay.insert(o.id.clone(), ms);
                        }
                    });
                }
                section(ui, t, "Plugins");
                plugins(ui, s, t);
                section(ui, t, "Shortcuts");
                ui.horizontal(|ui| {
                    for (m, n) in Keymap::ALL {
                        ui.selectable_value(&mut s.settings.keymap, m, n);
                    }
                    if ui.button("Show and change…").clicked() {
                        s.view.shortcuts = true;
                        close = true;
                    }
                });
            });
            ui.add_space(8.0);
            close |= ui.button("Close").clicked();
        });
        if s.settings != before {
            s.keys = Keys::new(s.settings.keymap, &s.settings.keys);
        }
        if shut || close {
            s.view.settings = false;
            s.settings.save();
        }
    }

    fn shortcuts(&mut self, ui: &mut Ui, s: &mut Session, t: &Theme) {
        if let Some(a) = self.recording {
            let got = ui.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                    _ => None,
                })
            });
            if let Some((key, m)) = got {
                if key != Key::Escape {
                    let k = KeyboardShortcut::new(egui::Modifiers { mac_cmd: false, ctrl: false, ..m }, key);
                    if let Some(o) = s.keys.clash(&k, a) {
                        s.toast(format!("{} was used for \"{}\", which has no shortcut now.", show(&k), o.name()));
                        s.settings.keys.insert(o.id().into(), String::new());
                    }
                    let mut text = String::new();
                    for (on, n) in [(m.command, "Ctrl+"), (m.alt, "Alt+"), (m.shift, "Shift+")] {
                        text += if on { n } else { "" };
                    }
                    s.settings.keys.insert(a.id().into(), text + key.name());
                    s.keys = Keys::new(s.settings.keymap, &s.settings.keys);
                }
                self.recording = None;
            }
        }
        let mut close = false;
        let shut = window(ui, "Shortcuts", 500.0, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Search").desired_width(240.0))
                    .accessible_name("Search shortcuts");
                if ui.button("Reset all").clicked() {
                    s.settings.keys.clear();
                    s.keys = Keys::new(s.settings.keymap, &s.settings.keys);
                }
            });
            ui.add_space(4.0);
            egui::ScrollArea::vertical().max_height(460.0).auto_shrink(false).show(ui, |ui| {
                let f = self.filter.to_lowercase();
                let mut group = "";
                for a in Action::ALL.iter().filter(|a| a.name().to_lowercase().contains(&f)) {
                    if a.group() != group {
                        group = a.group();
                        section(ui, t, group);
                    }
                    ui.horizontal(|ui| {
                        ui.set_width(ui.available_width() - 8.0);
                        ui.label(a.name());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let text = if self.recording == Some(*a) { "Press the keys…".into() } else { s.keys.all_of(*a).join("   ") };
                            let text = if text.is_empty() { "–".to_string() } else { text };
                            if ui
                                .add(egui::Button::new(RichText::new(text).font(mono(11.5))))
                                .on_hover_text("Click, then press the new keys")
                                .clicked()
                            {
                                self.recording = Some(*a);
                            }
                        });
                    });
                }
            });
            ui.add_space(6.0);
            close = ui.button("Close").clicked();
        });
        if (shut && self.recording.is_none()) || close {
            s.view.shortcuts = false;
            self.recording = None;
            s.settings.save();
        }
    }

    fn palette(&mut self, ui: &mut Ui, s: &mut Session, t: &Theme) {
        let q = self.query.to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        let mut list: Vec<(bool, &str, String, Result<Action, &'static str>)> = Action::ALL
            .iter()
            .filter(|a| !matches!(a, Action::Palette))
            .map(|a| (a.name(), a.group().to_string(), Ok(*a)))
            .chain(foley_dsp::specs().iter().chain(foley_dsp::more()).map(|e| (e.name, format!("Add effect: {}", e.group), Err(e.kind))))
            .filter(|(n, g, _)| words.iter().all(|w| n.to_lowercase().contains(w) || g.to_lowercase().contains(w)))
            .map(|(n, g, a)| (!n.to_lowercase().starts_with(&q), n, g, a))
            .collect();
        list.sort_by_key(|x| x.0);
        let mut run = None;
        let m = Modal::new(Id::unique("palette")).show(ui.ctx(), |ui| {
            ui.set_width(460.0);
            let e = ui
                .add(
                    egui::TextEdit::singleline(&mut self.query)
                        .hint_text("Type a command or effect")
                        .desired_width(f32::INFINITY)
                        .font(body(15.0)),
                )
                .accessible_name("Command");
            e.request_focus();
            if e.changed() {
                self.row = 0;
            }
            let (up, down, enter) = ui.input(|i| (i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown), i.key_pressed(Key::Enter)));
            self.row = (self.row + down as usize).saturating_sub(up as usize).min(list.len().saturating_sub(1));
            ui.add_space(4.0);
            egui::ScrollArea::vertical().max_height(380.0).auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (i, (_, name, group, a)) in list.iter().enumerate() {
                    let (r, q) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
                    q.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, *name));
                    let on = i == self.row;
                    ui.painter().rect_filled(
                        r,
                        5,
                        if on {
                            mix(t.base, t.accent, 0.28)
                        } else if q.hovered() {
                            t.hover
                        } else {
                            t.base
                        },
                    );
                    let w = ui.painter().text(r.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, *name, medium(12.5), t.text).right();
                    ui.painter().text(egui::pos2(w + 10.0, r.center().y), Align2::LEFT_CENTER, group, body(11.0), t.dim);
                    if let Ok(a) = a {
                        ui.painter().text(
                            r.right_center() - vec2(10.0, 0.0),
                            Align2::RIGHT_CENTER,
                            s.keys.of(*a).unwrap_or_default(),
                            mono(11.0),
                            t.dim,
                        );
                    }
                    if on && (up || down) {
                        q.scroll_to_me(None);
                    }
                    if q.clicked() || (on && enter) {
                        run = Some(*a);
                    }
                }
            });
        });
        if m.should_close() || run.is_some() {
            s.view.palette = false;
            self.query.clear();
            self.row = 0;
        }
        match run {
            Some(Ok(a)) => s.run(a),
            Some(Err(kind)) => {
                let place = s.rack();
                s.history.edit("Add effect", |p| p.add_effect(place, kind));
                s.settings.show_right = true;
            }
            None => {}
        }
    }

    fn history(&mut self, ui: &mut Ui, s: &mut Session, t: &Theme) {
        let mut open = true;
        let mut to = None;
        egui::Window::new("History")
            .open(&mut open)
            .default_size(vec2(230.0, 320.0))
            .anchor(Align2::RIGHT_BOTTOM, vec2(-330.0, -90.0))
            .show(ui.ctx(), |ui| {
                let (names, now) = s.history.steps();
                egui::ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
                    for (i, n) in std::iter::once("Opened").chain(names).enumerate() {
                        let text = RichText::new(n).color(if i <= now { t.text } else { t.dim });
                        if ui.selectable_label(i == now, text).clicked() {
                            to = Some(i);
                        }
                    }
                });
            });
        if let Some(i) = to {
            s.history.go_to(i);
        }
        s.view.history = open;
    }
}

fn about(ui: &Ui, t: &Theme) -> bool {
    let mut close = false;
    window(ui, "Foleybench", 380.0, |ui| {
        ui.label(RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION"))).color(t.dim));
        ui.label("Puts sound to motion graphics. Free software under the MIT licence.");
        ui.hyperlink_to("Source code and guide", env!("CARGO_PKG_REPOSITORY"));
        ui.add_space(6.0);
        ui.label(RichText::new("Typefaces: Inter and JetBrains Mono (SIL Open Font License). Icons: Phosphor (MIT). Time-stretching: Signalsmith Stretch (MIT).").size(11.0).color(t.dim));
        ui.add_space(8.0);
        close = ui.button("Close").clicked();
    }) || close
}

fn ask(ui: &Ui, s: &mut Session, a: After) {
    let mut cancel = false;
    let shut = window(ui, "Save your changes?", 360.0, |ui| {
        ui.label(format!("\"{}\" has changes that are not saved.", s.project().name));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.button("Save").clicked() {
                let has_path = s.path.is_some();
                s.save();
                // Without a path, saving goes on after the file dialog.
                if has_path && !s.history.is_changed() {
                    s.after(a);
                }
            }
            if ui.button("Don't save").clicked() {
                s.after(a);
            }
            cancel = ui.button("Cancel").clicked();
        });
    });
    if shut || cancel {
        s.ask = None;
    }
}

/// Which plugins there are, and where they are looked for.
fn plugins(ui: &mut Ui, s: &mut Session, t: &Theme) {
    let n = s.plugins.names.len();
    let text = match n {
        _ if s.finding_plugins() => "Looking for CLAP effects…".to_string(),
        0 => "No CLAP effects found. They belong into ~/.clap or /usr/lib/clap.".into(),
        1 => "1 CLAP effect found. It is under Plugins when you add an effect.".into(),
        _ => format!("{n} CLAP effects found. They are under Plugins when you add an effect."),
    };
    ui.label(text).on_hover_text(s.plugins.names.join("\n"));
    for (p, why) in &s.plugins.bad {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        ui.label(egui::RichText::new(format!("{name} does not work. {why}")).color(t.dim)).on_hover_text(p.display().to_string());
    }
    let mut gone = None;
    for (i, f) in s.settings.plugin_folders.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.label(f.display().to_string());
            if ui.small_button("Remove").clicked() {
                gone = Some(i);
            }
        });
    }
    if let Some(i) = gone {
        s.settings.plugin_folders.remove(i);
    }
    ui.horizontal(|ui| {
        if ui.button("Add a folder…").clicked() {
            s.pick(|d| d.set_title("Folder with CLAP plugins").pick_folder().map(crate::session::Picked::Plugins));
        }
        if ui.add_enabled(!s.finding_plugins(), egui::Button::new("Look again")).clicked() {
            s.find_plugins(true);
        }
    });
}
