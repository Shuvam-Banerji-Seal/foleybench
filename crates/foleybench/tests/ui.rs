//! Uses the app the way a person does: with the mouse and the keyboard.

use egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2};
use egui_kittest::{Harness, kittest::Queryable};
use foley_core::*;
use foleybench::{actions::Action, app::App, demo, session::Place, settings::Settings, timeline};

struct Desk(Harness<'static, App>);

impl Desk {
    /// Four clips on two tracks: A at 1 s and B at 4 s, both 2 s long, above C and D.
    fn new() -> Self {
        let dir = std::env::temp_dir().join("foleybench-ui-test");
        std::fs::create_dir_all(&dir).unwrap();
        let settings = Settings { snap: false, scrub: false, show_left: false, show_right: false, ..Settings::default() };
        let mut h = Harness::builder().with_size([1400.0, 900.0]).build_eframe(|cc| App::new(&cc.egui_ctx, settings, true, vec![]));
        let s = &mut h.state_mut().s;
        let tone: Vec<f32> = (0..96_000 * 2).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        let file = dir.join("tone.wav");
        // The tests run side by side and share this file.
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| foley_media::write(&file, &tone, &tone, 48_000, foley_media::Format::Wav, Default::default()).unwrap());
        s.import(vec![file], Place::Bin);
        let mut d = Desk(h);
        d.wait();
        let s = &mut d.s();
        let m = *s.project().media.keys().next().unwrap();
        let tracks: Vec<Id> = s.project().tracks.iter().map(|t| t.id).collect();
        s.history.edit("Setup", |p| {
            for (t, at) in [(0, 1.0), (0, 4.0), (1, 1.0), (1, 6.0)] {
                let id = p.place(tracks[t], m, secs(at)).unwrap();
                p.clip_mut(id).unwrap().offset = secs(1.0);
                p.clip_mut(id).unwrap().len = secs(2.0);
            }
        });
        s.history = History::new((**s.project()).clone());
        s.view.fit = false;
        (s.view.left, s.view.pps) = (0.0, 90.0);
        d.steps(3);
        d
    }
    fn s(&mut self) -> &mut foleybench::session::Session {
        &mut self.0.state_mut().s
    }
    fn steps(&mut self, n: usize) {
        for _ in 0..n {
            self.0.step();
        }
    }
    fn wait(&mut self) {
        for _ in 0..500 {
            self.0.step();
            if self.s().waiting() == 0 && self.s().pool.loading() == 0 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        panic!("the sounds never loaded");
    }
    fn clips(&mut self) -> Vec<Clip> {
        let mut v: Vec<(usize, Clip)> =
            self.s().project().tracks.iter().enumerate().flat_map(|(i, t)| t.clips.iter().map(move |c| (i, (**c).clone()))).collect();
        v.sort_by_key(|c| (c.0, c.1.start));
        v.into_iter().map(|c| c.1).collect()
    }
    /// A place in the timeline: seconds, track, and how far down the track.
    fn at(&mut self, t: f64, track: usize, down: f32) -> Pos2 {
        let s = self.s();
        let heights: Vec<f32> = s.project().tracks.iter().map(|t| t.height).collect();
        let top = s.view.area.top() - s.view.scroll + heights[..track].iter().sum::<f32>();
        pos2(s.view.x(secs(t)), top + heights[track] * down)
    }
    fn button(&mut self, pos: Pos2, pressed: bool, m: Modifiers) {
        self.0.event_modifiers(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: m }, m);
        self.0.step();
    }
    fn click(&mut self, pos: Pos2, m: Modifiers) {
        self.0.hover_at(pos);
        self.0.step();
        self.button(pos, true, m);
        self.button(pos, false, m);
        self.steps(2);
    }
    fn drag(&mut self, a: Pos2, b: Pos2, m: Modifiers) {
        self.0.hover_at(a);
        self.0.step();
        self.button(a, true, m);
        for i in 1..=8 {
            self.0.event_modifiers(Event::PointerMoved(a + (b - a) * i as f32 / 8.0), m);
            self.0.step();
        }
        self.button(b, false, m);
        self.steps(2);
    }
    fn key(&mut self, m: Modifiers, k: Key) {
        self.0.key_press_modifiers(m, k);
        self.steps(2);
    }
}

fn secs(x: f64) -> Time {
    Time::from_secs(x)
}
const NONE: Modifiers = Modifiers::NONE;

fn near(t: Time, want: f64) -> bool {
    (t.secs() - want).abs() < 0.02
}

#[test]
fn a_clip_can_be_dragged_in_time_and_to_another_track() {
    let mut d = Desk::new();
    let (a, b) = (d.at(1.8, 0, 0.8), d.at(2.8, 0, 0.8));
    d.drag(a, b, NONE);
    assert!(near(d.clips()[0].start, 2.0), "{}", d.clips()[0].start.secs());
    assert_eq!(d.s().history.steps().0, vec!["Move clips"]);
    let (a, b) = (d.at(2.8, 0, 0.8), d.at(4.4, 1, 0.8));
    d.drag(a, b, NONE);
    assert_eq!(d.s().project().tracks[1].clips.len(), 3);
    d.key(Modifiers::COMMAND, Key::Z);
    d.key(Modifiers::COMMAND, Key::Z);
    assert!(near(d.clips()[0].start, 1.0) && d.s().project().tracks[0].clips.len() == 2);
}

#[test]
fn ctrl_drag_copies_and_dropping_below_makes_a_track() {
    let mut d = Desk::new();
    let (a, b) = (d.at(1.8, 0, 0.8), d.at(8.8, 0, 0.8));
    d.drag(a, b, Modifiers::COMMAND);
    assert_eq!(d.clips().len(), 5);
    let mut far = d.at(1.8, 1, 0.8);
    let from = far;
    far.y += 150.0;
    d.drag(from, far, NONE);
    let p = d.s().project().clone();
    assert_eq!((p.tracks.len(), p.tracks[2].clips.len()), (3, 1));
}

#[test]
fn edges_trim_and_stop_at_the_source() {
    let mut d = Desk::new();
    let (a, b) = (d.at(2.98, 0, 0.8), d.at(2.48, 0, 0.8));
    d.drag(a, b, NONE);
    assert!(near(d.clips()[0].len, 1.5), "{}", d.clips()[0].len.secs());
    // One second of source is hidden before the clip, so it stops at 0.
    let (a, b) = (d.at(4.02, 0, 0.8), d.at(1.0, 0, 0.8));
    d.drag(a, b, NONE);
    let c = &d.clips()[1];
    assert!(near(c.start, 3.0) && c.offset == Time::ZERO, "{} {}", c.start.secs(), c.offset.secs());
}

#[test]
fn overlapping_clips_crossfade() {
    let mut d = Desk::new();
    let (a, b) = (d.at(4.8, 0, 0.8), d.at(3.3, 0, 0.8));
    d.drag(a, b, NONE);
    let g = resolve(&d.s().project().tracks[0].clone(), true);
    assert!(g.iter().any(|g| g.cross_in) && g.iter().any(|g| g.cross_out));
}

#[test]
fn snapping_finds_the_neighbour() {
    let mut d = Desk::new();
    d.s().settings.snap = true;
    // Lets go 6 pixels short of the end of the first clip.
    let (a, mut b) = (d.at(4.8, 0, 0.8), d.at(3.8, 0, 0.8));
    b.x += 6.0;
    d.drag(a, b, NONE);
    assert_eq!(d.clips()[1].start, secs(3.0));
    // Holding Shift switches it off.
    let (a, mut b) = (d.at(3.8, 0, 0.8), d.at(3.8, 0, 0.8));
    b.x += 6.0;
    d.drag(a, b, Modifiers::SHIFT);
    assert!(d.clips()[1].start > secs(3.03));
}

#[test]
fn the_razor_cuts_and_keys_split() {
    let mut d = Desk::new();
    d.key(NONE, Key::C);
    let p = d.at(2.0, 0, 0.8);
    d.click(p, NONE);
    assert_eq!(d.clips().len(), 5);
    let p = d.at(1.5, 0, 0.8);
    d.click(p, Modifiers::SHIFT);
    assert_eq!(d.clips().len(), 7, "Shift cuts every track");
    d.key(NONE, Key::V);
    d.s().sel.clear();
    d.s().go_to(secs(4.7));
    d.s().track = d.s().project().tracks[0].id;
    d.key(NONE, Key::S);
    assert_eq!(d.clips().len(), 8);
}

#[test]
fn fades_and_volume_can_be_drawn() {
    let mut d = Desk::new();
    let id = d.clips()[0].id;
    d.s().sel = vec![id];
    d.steps(2);
    let mut a = d.at(1.0, 0, 0.0);
    a += egui::vec2(5.0, 7.0);
    let b = pos2(a.x + 45.0, a.y);
    d.drag(a, b, NONE);
    let f = d.clips()[0].fade_in.len.secs();
    assert!((f - 0.55).abs() < 0.03, "fade in {f}");
    // The volume line lies at 0 dB; Alt+click puts a point on it.
    let line = |d: &mut Desk| {
        let top = d.at(2.0, 0, 0.0).y;
        let h = d.s().project().tracks[0].height;
        let body = (top + 16.0, top + h - 2.0);
        pos2(d.s().view.x(secs(2.2)), body.1 - 2.0 - 0.8 * (body.1 - body.0 - 4.0))
    };
    let p = line(&mut d);
    d.click(p, Modifiers::ALT);
    assert_eq!(d.clips()[0].volume.keys.len(), 1);
    d.drag(p, p + egui::vec2(0.0, 13.0), NONE);
    let v = d.clips()[0].volume.keys[0].v;
    assert!((-15.0..-9.0).contains(&v), "moved to {v} dB");
    d.key(NONE, Key::Delete);
    assert!(d.clips()[0].volume.keys.is_empty() && d.clips().len() == 4, "Delete removes the point and not the clip");
}

#[test]
fn a_box_selects_and_delete_closes_gaps() {
    let mut d = Desk::new();
    let (a, b) = (d.at(0.5, 0, 0.5), d.at(3.4, 1, 0.5));
    d.drag(a, b, NONE);
    assert_eq!(d.s().sel.len(), 2);
    d.key(Modifiers::SHIFT, Key::Delete);
    let c = d.clips();
    assert_eq!(c.len(), 2);
    assert!(near(c[0].start, 2.0) && near(c[1].start, 4.0));
}

#[test]
fn the_ruler_and_markers_work() {
    let mut d = Desk::new();
    let x = d.at(2.5, 0, 0.0).x;
    let y = d.s().view.area.top() - 38.0;
    d.click(pos2(x, y), NONE);
    assert!(near(d.s().cursor, 2.5), "{}", d.s().cursor.secs());
    d.key(NONE, Key::Enter);
    assert_eq!(d.s().project().markers.len(), 1);
    let m = pos2(x, d.s().view.area.top() - 10.0);
    d.drag(m, m + egui::vec2(90.0, 0.0), NONE);
    assert!(near(d.s().project().markers[0].t, 3.5), "{}", d.s().project().markers[0].t.secs());
}

#[test]
fn every_tool_changes_what_it_should() {
    let mut d = Desk::new();
    // Slip: same place, other content.
    d.key(NONE, Key::Y);
    let (a, b) = (d.at(1.8, 0, 0.8), d.at(2.3, 0, 0.8));
    d.drag(a, b, NONE);
    let c = d.clips()[0].clone();
    assert!(near(c.start, 1.0) && near(c.offset, 0.5), "slip {}", c.offset.secs());
    // Stretch: same content, other length.
    d.key(NONE, Key::T);
    let (a, b) = (d.at(2.98, 0, 0.8), d.at(3.98, 0, 0.8));
    d.drag(a, b, NONE);
    let c = d.clips()[0].clone();
    assert!(near(c.len, 3.0) && (c.speed - 0.667).abs() < 0.01, "stretch {} {}", c.len.secs(), c.speed);
    // Ripple: what follows moves along.
    d.key(NONE, Key::B);
    let (a, b) = (d.at(3.98, 0, 0.8), d.at(2.98, 0, 0.8));
    d.drag(a, b, NONE);
    assert!(near(d.clips()[1].start, 3.0), "ripple {}", d.clips()[1].start.secs());
    // Roll: the join moves, the ends stay.
    let end = d.clips()[1].end();
    let (a, b) = (d.at(3.0, 0, 0.8), d.at(3.4, 0, 0.8));
    d.key(NONE, Key::N);
    d.drag(a, b, NONE);
    let c = d.clips();
    assert!(near(c[1].start, 3.4) && c[1].end() == end && near(c[0].end(), 3.4), "roll {} {}", c[0].end().secs(), c[1].start.secs());
}

#[test]
fn shifted_keys_arrive_under_another_name() {
    let mut d = Desk::new();
    let id = d.clips()[0].id;
    d.s().sel = vec![id];
    d.s().cursor = secs(3.0);
    let peak = |d: &mut Desk| {
        let c = d.s().project().clip(id).unwrap().clone();
        d.s().clip_peak(&c).unwrap()
    };
    // Shift+[ on most keyboards.
    d.key(Modifiers::SHIFT, Key::OpenCurlyBracket);
    assert!(near(peak(&mut d), 3.0), "{}", peak(&mut d).secs());
}

#[test]
fn buttons_and_the_palette_do_things() {
    let mut d = Desk::new();
    d.0.get_by_label("Mute Track 1").click();
    d.steps(3);
    assert!(d.s().project().tracks[0].mute);
    d.key(Modifiers::COMMAND | Modifiers::SHIFT, Key::P);
    assert!(d.s().view.palette);
    d.0.event(Event::Text("add bus".into()));
    d.steps(2);
    d.key(NONE, Key::Enter);
    assert_eq!(d.s().project().tracks.len(), 3);
    assert!(!d.s().view.palette);
}

#[test]
fn files_from_other_programs_land_under_the_pointer() {
    let mut d = Desk::new();
    let file = std::env::temp_dir().join("foleybench-ui-test/tone.wav");
    let p = d.at(8.0, 1, 0.5);
    timeline::drop_files(d.s(), vec![file], p);
    d.wait();
    let t = d.s().project().tracks[1].clips.last().unwrap().clone();
    assert!(near(t.start, 8.0));
}

#[test]
fn rendering_a_clip_keeps_its_sound_and_place() {
    let mut d = Desk::new();
    let dir = std::env::temp_dir().join(format!("foleybench-bounce-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    d.s().path = Some(dir.join("x.foley"));
    let id = d.clips()[0].id;
    d.s().history.edit("Prepare", |p| {
        p.set_speed(id, 2.0);
        p.reverse(&[id]);
        p.add_effect(edit::Rack::Clip(id), "saturate");
        p.each_clip(&[id], |c| c.gain_db = -6.0);
    });
    d.steps(2);
    d.wait();
    let mix = |d: &mut Desk| {
        let p = d.s().project().clone();
        foley_engine::render(&p, &mut d.s().pool, &foley_engine::Render { tail: false, ..Default::default() }, |_| true).unwrap().l
    };
    let before = mix(&mut d);
    d.s().sel = vec![id];
    d.s().run(Action::Bounce);
    let c = d.s().project().clip(id).unwrap().clone();
    assert!(c.effects.is_empty() && c.speed == 1.0 && !c.reverse && c.gain_db == -6.0 && near(c.start, 1.0));
    let after = mix(&mut d);
    let n = before.len().min(after.len());
    // The joins fade differently for a moment, everything else is the same.
    let off = (0..n).filter(|i| (before[*i] - after[*i]).abs() > 1e-3).count();
    assert!(off < 400, "{off} samples differ");
    d.s().run(Action::Undo);
    assert_eq!(d.s().project().clip(id).unwrap().effects.len(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn clips_can_be_merged() {
    let mut d = Desk::new();
    let dir = std::env::temp_dir().join(format!("foleybench-merge-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    d.s().path = Some(dir.join("x.foley"));
    let ids: Vec<Id> = d.clips()[..2].iter().map(|c| c.id).collect();
    d.s().sel = ids;
    d.s().run(Action::Merge);
    let c = d.clips();
    assert_eq!(c.len(), 3);
    assert!(near(c[0].start, 1.0) && near(c[0].len, 5.0), "{} {}", c[0].start.secs(), c[0].len.secs());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn sounds_follow_a_new_version_of_the_video() {
    let dir = std::env::temp_dir().join(format!("foleybench-swap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Three scenes. In the new version the first one is a second shorter and
    // the last one is gone.
    let film = |name: &str, parts: &[(&str, f64)]| {
        let mut c = std::process::Command::new("ffmpeg");
        c.args(["-v", "error", "-y"]);
        for (src, d) in parts {
            c.args(["-f", "lavfi", "-t", &d.to_string(), "-i", src]);
        }
        let join: String = (0..parts.len()).map(|i| format!("[{i}]")).collect();
        c.args(["-filter_complex", &format!("{join}concat=n={}:v=1[v]", parts.len()), "-map", "[v]", "-pix_fmt", "yuv420p"])
            .arg(dir.join(name));
        assert!(c.status().unwrap().success());
        dir.join(name)
    };
    let (a, b, c) = ("testsrc=s=320x180:r=30", "mandelbrot=s=320x180:r=30", "testsrc2=s=320x180:r=30");
    let old = film("old.mp4", &[(a, 3.0), (b, 3.0), (c, 2.0)]);
    let new = film("new.mp4", &[(a, 2.0), (b, 3.0)]);
    let mut d = Desk::new();
    let ids: Vec<Id> = d.clips().iter().map(|c| c.id).collect();
    d.s().history.edit("Place", |p| {
        // Short sounds in each scene, and one long one.
        for (id, at, len) in [(ids[0], 0.5, 0.4), (ids[1], 4.0, 0.4), (ids[2], 6.5, 0.4)] {
            p.each_clip(&[id], |c| (c.start, c.len) = (secs(at), secs(len)));
        }
        p.each_clip(&[ids[3]], |c| (c.start, c.offset, c.len) = (secs(0.0), secs(0.0), secs(4.0)));
        p.set_speed(ids[3], 0.3);
        p.add_marker(secs(4.0), "In scene two");
    });
    let done = |d: &mut Desk, ok: &dyn Fn(&mut Desk) -> bool| {
        for _ in 0..2000 {
            d.steps(1);
            if ok(d) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("took too long");
    };
    d.s().history.edit("Video", |p| {
        p.video = Some(Video { path: old, start: Time::ZERO, len: secs(8.0), fps: FrameRate::whole(30), width: 320, height: 180 })
    });
    done(&mut d, &|d| d.s().video.as_ref().is_some_and(|v| !v.preview.signs().is_empty()));
    d.s().replace_video(&new);
    done(&mut d, &|d| d.s().project().video.as_ref().is_some_and(|v| v.path == new));
    let at = |d: &mut Desk, i: usize| d.s().project().clip(ids[i]).unwrap().clone();
    assert!(near(at(&mut d, 0).start, 0.5), "first scene: {}", at(&mut d, 0).start.secs());
    assert!(near(at(&mut d, 1).start, 3.0), "second scene: {}", at(&mut d, 1).start.secs());
    assert!(at(&mut d, 2).mute, "its scene is gone");
    assert!(near(at(&mut d, 3).start, 0.0), "music stays");
    assert!(near(d.s().project().markers[0].t, 3.0));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn every_action_runs_without_trouble() {
    let mut d = Desk::new();
    for a in Action::ALL {
        // These open system windows or end the program.
        if matches!(
            a,
            Action::Open
                | Action::SaveAs
                | Action::Save
                | Action::Import
                | Action::Collect
                | Action::Quit
                | Action::New
                | Action::ReplaceVideo
                | Action::VideoWindow
                | Action::Fullscreen
        ) {
            continue;
        }
        let all: Vec<Id> = d.clips().iter().map(|c| c.id).take(2).collect();
        d.s().sel = all;
        d.s().cursor = secs(1.7);
        d.s().run(*a);
        d.steps(2);
        let s = d.s();
        (s.view.export, s.view.settings, s.view.palette, s.view.shortcuts, s.view.about, s.view.history) = Default::default();
        if s.project().tracks.is_empty() || s.project().clips().next().is_none() {
            s.history.undo();
        }
    }
    while d.s().history.undo().is_some() {}
    assert_eq!(d.clips().len(), 4);
}

#[test]
fn the_demo_plays_and_every_panel_draws() {
    let mut d = Desk::new();
    let dir = std::env::temp_dir().join("foleybench-demo-test");
    demo::fill(d.s(), &dir);
    d.wait();
    d.s().settings.show_mixer = true;
    d.s().toggle();
    let sound = d.s().pretend(48_000);
    assert!(sound.iter().any(|v| v.abs() > 0.05));
    d.steps(4);
    assert!(d.s().playing);
    // Every effect's panel, on a track and on a clip.
    let track = d.s().project().tracks[0].id;
    for e in foley_dsp::specs() {
        d.s().history.edit("All", |p| p.add_effect(edit::Rack::Track(track), e.kind));
    }
    d.s().track = track;
    d.s().view.rack_of_track = true;
    d.steps(4);
    d.s().track = MASTER;
    d.steps(4);
}
