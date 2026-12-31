//! The window, with simulated clicks. `SHOTS=FOLDER` also saves pictures.

use egui::vec2;
use egui_kittest::{Harness, kittest::Queryable};
use speaker_eq::{
    app::App,
    measure::{Heard, POINTS, pitch},
    model::{READY, Settings, Speaker, curve, sliders},
    service::BARS,
    talk::{Info, News},
};

const LAPTOP: &str = "alsa_output.laptop";
const BAR: &str = "bluez_output.bar";

fn open(size: [f32; 2]) -> Harness<'static, App> {
    let b = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(std::env::var("SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(1.0))
        .with_max_steps(60)
        .with_step_dt(1.0 / 60.0);
    // Only pictures need a graphics card, and test machines often have none.
    let b = if std::env::var_os("SHOTS").is_some() { b.wgpu() } else { b };
    let mut h = b.build_eframe(|cc| App::new(&cc.egui_ctx, true));
    let a = h.state_mut();
    let mut s = Settings::default();
    s.speakers.insert(LAPTOP.into(), Speaker { name: "Built-in Audio Analog Stereo".into(), ..Default::default() });
    let bar =
        Speaker { name: "EnBar Pro".into(), on: true, bands: sliders(READY[1].2), preset: Some(READY[1].0.into()), ..Default::default() };
    s.speakers.insert(BAR.into(), bar);
    a.hear(News::Settings(s));
    let info = |node: &str, name: &str, current| Info {
        node: node.into(),
        output: node.into(),
        name: name.into(),
        current,
        running: true,
        shared: false,
        volume: -12.0,
        channels: 2,
    };
    a.hear(News::Speakers(vec![info(LAPTOP, "Built-in Audio Analog Stereo", false), info(BAR, "EnBar Pro", true)]));
    let bars = (0..BARS).map(|i| (-22.0 - i as f32 * 0.35 - (i as f32 * 0.7).sin() * 7.0 - (i as f32 * 0.23).cos() * 6.0) as i16).collect();
    a.hear(News::Levels { node: BAR.into(), input: [0.4, 0.33], output: [0.31, 0.27], cut: 0.0, bars });
    h.run_steps(8);
    h
}

fn save(h: &mut Harness<App>, name: &str) {
    if let Ok(dir) = std::env::var("SHOTS") {
        std::fs::create_dir_all(&dir).unwrap();
        h.render().unwrap().save(format!("{dir}/{name}.png")).unwrap();
    }
}

fn click(h: &mut Harness<App>, name: &str) {
    h.get_by_label(name).click();
    h.run_steps(4);
}

#[test]
fn the_speaker_in_use_is_shown_first() {
    let mut h = open([940.0, 700.0]);
    h.state_mut().edit(false, |s| (s.loudness, s.deep) = (0.5, 0.25));
    h.run_steps(3);
    save(&mut h, "bar");
    assert_eq!(h.state().node().as_deref(), Some(BAR));
    assert_eq!(h.state().speaker().preset.as_deref(), Some("Bass up"));
    click(&mut h, "Built-in Audio Analog Stereo");
    assert_eq!(h.state().node().as_deref(), Some(LAPTOP));
    assert!(!h.state().speaker().on);
    save(&mut h, "laptop");
}

#[test]
fn presets_switch_it_on_and_can_be_undone() {
    let mut h = open([940.0, 700.0]);
    click(&mut h, "Built-in Audio Analog Stereo");
    click(&mut h, "Clear voices");
    let s = h.state().speaker();
    assert!(s.on && s.preset.as_deref() == Some("Clear voices"));
    assert!(curve(&s.bands, 2000.0) > 3.0);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run_steps(4);
    assert!(!h.state().speaker().on);
    h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::Z);
    h.run_steps(4);
    assert!(h.state().speaker().on);
}

#[test]
fn sliders_move_with_the_mouse_and_the_keys() {
    let mut h = open([940.0, 700.0]);
    click(&mut h, "Flat");
    let r = h.get_by_label("1000 Hz").rect();
    let from = r.center();
    h.drag_at(from);
    h.run_steps(2);
    for i in 1..=6 {
        h.hover_at(from - vec2(0.0, i as f32 * 5.0));
        h.run_steps(1);
    }
    h.drop_at(from - vec2(0.0, 30.0));
    h.run_steps(3);
    let s = h.state().speaker();
    assert!(s.bands[5].db > 5.0, "{}", s.bands[5].db);
    assert!(s.bands.iter().enumerate().all(|(i, b)| i == 5 || b.db == 0.0));
    assert_eq!(s.preset, None);
    let was = s.bands[5].db;
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    assert!((h.state().speaker().bands[5].db - was + 0.5).abs() < 0.11);
    // The whole drag is one step back.
    for _ in 0..2 {
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        h.run_steps(3);
    }
    assert_eq!(h.state().speaker().bands[5].db, 0.0);
    save(&mut h, "flat");
}

#[test]
fn a_point_is_added_with_a_double_click_and_dragged() {
    let mut h = open([940.0, 700.0]);
    click(&mut h, "Flat");
    let r = h.get_by_label("Curve of the equaliser").rect();
    let at = r.center() + vec2(12.0, -60.0);
    // Long enough after the click on the preset, or this counts as a triple click.
    h.run_steps(45);
    h.hover_at(at);
    for pressed in [true, false, true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
    let n = h.state().speaker().bands.len();
    assert_eq!(n, 11);
    assert!(h.state().speaker().bands[10].db > 4.0);
    h.drag_at(at);
    h.run_steps(2);
    for i in 1..=5 {
        h.hover_at(at + vec2(i as f32 * 10.0, i as f32 * 16.0));
        h.run_steps(1);
    }
    h.drop_at(at + vec2(50.0, 80.0));
    h.run_steps(3);
    let b = h.state().speaker().bands[10];
    assert!(b.db < 0.0 && b.hz > 900.0, "{b:?}");
    click(&mut h, "Remove");
    assert_eq!(h.state().speaker().bands.len(), 10);
}

#[test]
fn files_of_other_equalisers_become_presets() {
    let mut h = open([940.0, 700.0]);
    h.state_mut().import(
        "My headphones",
        "Preamp: -6 dB\nFilter 1: ON PK Fc 105 Hz Gain 5.5 dB Q 0.70\nFilter 2: ON HSC Fc 9000 Hz Gain -3 dB Q 0.7",
    );
    h.run_steps(4);
    let s = h.state().speaker();
    assert_eq!((s.bands.len(), s.preset.as_deref()), (2, Some("My headphones")));
    assert!(h.state().settings.presets.contains_key("My headphones"));
    save(&mut h, "import");
}

#[test]
fn it_fits_a_small_window() {
    let mut h = open([830.0, 580.0]);
    let mut list = h.state().speakers.clone();
    for i in 1..4 {
        list.push(Info {
            node: format!("hdmi{i}"),
            output: format!("hdmi{i}"),
            name: format!("Radeon High Definition Audio Controller Pro {i}"),
            current: false,
            running: false,
            shared: false,
            volume: 0.0,
            channels: 2,
        });
    }
    h.state_mut().hear(News::Speakers(list));
    h.run_steps(3);
    save(&mut h, "small");
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(830.0, 580.0));
    for name in [
        "3 more \u{e136}",
        "Night",
        "Mono",
        "Make room for boosts",
        "Settings",
        "Equaliser",
        "Remove",
        "Save",
        "Headphone blend",
        "Measure this speaker…",
    ] {
        let r = h.get_by_label(name).rect();
        assert!(window.contains_rect(r), "{name} is outside: {r:?}");
    }
}

#[test]
fn a_measurement_becomes_a_preset() {
    let mut h = open([940.0, 700.0]);
    click(&mut h, "Measure this speaker…");
    save(&mut h, "listen");
    assert!(h.query_by_label("Start").is_some());
    // A speaker that is loud at 200 Hz and weak at 2 kHz.
    let level = |i: usize| {
        let bump = |at: f32| (-((pitch(i) / at).log2() * 1.6).powi(2)).exp();
        -0.8 * (pitch(i) / 1000.0).log2() + 7.0 * bump(200.0) - 5.0 * bump(2000.0) + (i as f32 * 1.9).sin() * 0.8
    };
    let heard = Heard { db: (0..POINTS).map(level).collect(), clear: vec![true; POINTS], exact: false };
    h.state_mut().show_heard(heard);
    h.run_steps(4);
    save(&mut h, "heard");
    click(&mut h, "Use this curve");
    let s = h.state().speaker();
    assert_eq!(s.preset.as_deref(), Some("EnBar Pro (measured)"));
    assert!(curve(&s.bands, 200.0) < -4.0 && curve(&s.bands, 2000.0) > 2.0, "{:?}", s.bands);
    assert!(h.query_by_label("Use this curve").is_none());
}

#[test]
fn surround_outputs_are_left_alone() {
    let mut h = open([940.0, 700.0]);
    let mut list = h.state().speakers.clone();
    list.iter_mut().for_each(|s| s.channels = 6);
    h.state_mut().hear(News::Speakers(list));
    h.run_steps(3);
    assert!(h.query_by_label("This output has 6 channels").is_some());
    assert!(h.query_by_label("Equaliser").is_none());
}

#[test]
fn a_failed_measurement_puts_everything_back() {
    let mut h = open([940.0, 700.0]);
    let before = h.state().speaker();
    assert!(before.on);
    click(&mut h, "Measure this speaker…");
    // This speaker exists in the test only, so it cannot be opened.
    h.get_by_label("Start").click();
    h.run_steps(1);
    h.run_steps(1);
    let s = h.state().speaker();
    assert!(s.skip && s.on, "it has to be heard without the equaliser, for this moment only");
    for _ in 0..200 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        h.run_steps(1);
        if h.query_by_label("Try again").is_some() {
            break;
        }
    }
    assert!(h.query_by_label("Try again").is_some());
    assert_eq!(h.state().speaker(), before);
    click(&mut h, "Close");
    assert!(h.query_by_label("Try again").is_none());
}

#[test]
fn a_shared_speaker_says_when_it_works() {
    let mut h = open([940.0, 700.0]);
    let mut list = h.state().speakers.clone();
    list.iter_mut().for_each(|s| s.shared = true);
    h.state_mut().hear(News::Speakers(list));
    h.run_steps(3);
    // The one in use has its equaliser as always.
    assert!(h.query_by_label_contains("part of a combined output").is_none());
    click(&mut h, "Built-in Audio Analog Stereo");
    click(&mut h, "Bass up");
    assert!(h.query_by_label_contains("part of a combined output").is_some());
    save(&mut h, "shared");
}
