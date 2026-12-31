//! Draws the app off-screen and saves pictures of it.
//! `cargo run --example shots -- FOLDER [VIDEO]`

use egui_kittest::Harness;
use foleybench::{
    actions::Action,
    app::App,
    demo,
    settings::{Look, Settings},
};
use std::path::PathBuf;

fn main() {
    let mut a = std::env::args().skip(1);
    let dir = PathBuf::from(a.next().unwrap_or("shots".into()));
    let video = a.next().map(PathBuf::from);
    std::fs::create_dir_all(&dir).expect("folder");
    let shot = |name: &str, size: [f32; 2], set: &dyn Fn(&mut Settings), act: &dyn Fn(&mut App)| {
        let mut st = Settings::default();
        set(&mut st);
        let sounds = std::env::temp_dir().join("foleybench-demo");
        let mut h = Harness::builder()
            .with_size(size)
            .with_pixels_per_point(std::env::var("SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(1.0))
            .with_max_steps(400)
            .wgpu()
            .build_eframe(|cc| App::new(&cc.egui_ctx, st, true, vec![]));
        demo::fill(&mut h.state_mut().s, &sounds);
        if let Some(v) = &video {
            h.state_mut().s.add_video(v);
        }
        act(h.state_mut());
        for _ in 0..140 {
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
        match h.render() {
            Ok(i) => i.save(dir.join(format!("{name}.png"))).expect("save"),
            Err(e) => panic!("{name}: {e}"),
        }
        println!("{name}");
    };
    let only = std::env::var("ONLY").unwrap_or_default();
    let want = |n: &str| only.is_empty() || only.split(',').any(|o| o == n);
    if want("main") {
        shot("main", [1440.0, 860.0], &|_| (), &|_| ());
    }
    if want("mixer") {
        shot("mixer", [1440.0, 860.0], &|s| s.show_mixer = true, &|a| a.s.view.rack_of_track = true);
    }
    if want("track") {
        shot("track", [1440.0, 860.0], &|_| (), &|a| {
            a.s.track = a.s.project().tracks[0].id;
            a.s.view.rack_of_track = true;
        });
    }
    // Needs an installed plugin: PLUGIN=in.lsp-plug.compressor_stereo
    if let Ok(id) = std::env::var("PLUGIN") {
        foley_plugins::set_program(PathBuf::from("target/release/foleybench"));
        shot("plugin", [1440.0, 860.0], &|_| (), &|a| {
            a.s.find_plugins(false);
            let kind = format!("clap:{id}");
            let place = foley_core::edit::Rack::Track(a.s.project().tracks[0].id);
            a.s.track = a.s.project().tracks[0].id;
            a.s.view.rack_of_track = true;
            a.s.history.edit("Add effect", |p| {
                p.rack_mut(place).into_iter().for_each(|r| r.clear());
                p.add_effect(place, &kind)
            });
            a.s.history.edit("Add effect", |p| p.add_effect(place, "clap:com.example.gone"));
            a.s.view.settings = std::env::var_os("SETTINGS").is_some();
        });
    }
    if want("light") {
        shot("light", [1440.0, 860.0], &|s| s.look = Look::Light, &|_| ());
    }
    if want("export") {
        shot("export", [1440.0, 860.0], &|_| (), &|a| a.s.run(Action::Export));
    }
    if want("palette") {
        shot("palette", [1440.0, 860.0], &|_| (), &|a| a.s.run(Action::Palette));
    }
    if want("settings") {
        shot("settings", [1440.0, 860.0], &|_| (), &|a| a.s.run(Action::Settings));
    }
    if want("empty") {
        shot("empty", [1180.0, 700.0], &|_| (), &|a| a.s.replace(foley_core::Project::default()));
    }
    if want("draft") {
        shot("draft", [1440.0, 860.0], &|_| (), &|a| {
            let v = a.s.project().video.clone();
            a.s.replace(foley_core::Project { video: v, ..Default::default() });
            for _ in 0..200 {
                a.s.tick(false);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            a.s.run(Action::Draft);
        });
    }
    if want("spectrum") {
        shot("spectrum", [1440.0, 860.0], &|s| s.spectrum = true, &|_| ());
    }
    if want("check") {
        shot("check", [1440.0, 860.0], &|_| (), &|a| {
            a.s.listen_as(2);
            a.s.track = foley_core::MASTER;
            a.s.view.rack_of_track = true;
            // A mix with problems.
            a.s.history.edit("Worse", |p| {
                p.with_track(foley_core::MASTER, |t| {
                    t.effects.clear();
                    t.gain_db = 7.0;
                });
            });
        });
    }
    if want("master") {
        shot("master", [1440.0, 860.0], &|_| (), &|a| {
            a.s.track = foley_core::MASTER;
            a.s.view.rack_of_track = true;
        });
    }
}
