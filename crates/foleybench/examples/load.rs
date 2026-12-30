//! How fast the app is with a big project: 50 tracks, each with an equaliser
//! and a compressor, and 1,000 clips.

use egui_kittest::Harness;
use foley_core::{edit::Rack, *};
use foley_engine::{Builder, Render, player, render};
use foley_media::{Pcm, Source};
use foleybench::{app::App, settings::Settings};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

fn main() {
    let mut h = Harness::builder()
        .with_size([1920.0, 1080.0])
        .with_max_steps(500)
        .wgpu()
        .build_eframe(|cc| App::new(&cc.egui_ctx, Settings::default(), true, vec![]));
    let s = &mut h.state_mut().s;
    let mut rng = foley_dsp::Rng::new(1);
    let mut p = Project { tracks: vec![], ..Project::default() };
    let mut media = vec![];
    for i in 0..20 {
        let path = std::path::PathBuf::from(format!("/load/{i}.wav"));
        let x: Vec<f32> = (0..48_000 * 4).map(|k| rng.both() * 0.1 * (-(k as f32) / 40_000.0).exp()).collect();
        s.pool.put(&path, Arc::new(Source::new(Pcm { rate: 48_000, l: x.clone(), r: Some(x) }, 48_000, 2)));
        media.push(p.add_media(Media {
            path,
            name: format!("Sound {i}"),
            len: Time::from_secs(4.0),
            channels: 2,
            rate: 48_000,
            hash: String::new(),
            credit: String::new(),
        }));
    }
    for t in 0..50 {
        let id = p.add_track(&format!("Track {}", t + 1), TrackKind::Audio);
        for c in 0..20 {
            p.place(id, media[(t + c) % 20], Time::from_secs(c as f64 * 3.0 + t as f64 * 0.05));
        }
        p.add_effect(Rack::Track(id), "eq");
        p.add_effect(Rack::Track(id), "compressor");
        p.with_track(id, |t| t.effects[0].params.extend([("g3".to_string(), 3.0), ("g5".to_string(), -2.0)]));
    }
    let t = Instant::now();
    let (g, _) = Builder::default().build(&p, &mut s.pool, true);
    println!("mixer built in {:.1} ms for {} clips", t.elapsed().as_secs_f64() * 1000.0, p.clips().count());
    let (mut pl, mut ctl) = player(48_000);
    ctl.send(g);
    ctl.play(0);
    let (mut buf, mut worst, mut all) = (vec![0f32; 2048], 0f64, 0f64);
    let n = 48_000 * 20 / 1024;
    for _ in 0..n {
        let t = Instant::now();
        pl.fill(&mut buf, 2, Duration::ZERO);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        (worst, all) = (worst.max(ms), all + ms);
    }
    println!(
        "playback: {:.1} % of the time on average, {:.1} % at worst (1024 samples)",
        all / n as f64 / 21.333 * 100.0,
        worst / 21.333 * 100.0
    );
    let t = Instant::now();
    let r = render(&p, &mut s.pool, &Render::default(), |_| true).expect("render");
    println!("export: {:.0} s of sound in {:.1} s", r.l.len() as f64 / 48_000.0, t.elapsed().as_secs_f64());
    s.replace(p);
    (0..10).for_each(|_| h.step());
    let t = Instant::now();
    (0..60).for_each(|_| h.step());
    println!("interface: {:.1} ms per frame without drawing on screen", t.elapsed().as_secs_f64() * 1000.0 / 60.0);
    let t = Instant::now();
    let _ = h.render();
    println!("one frame drawn in {:.1} ms, including reading it back", t.elapsed().as_secs_f64() * 1000.0);
}
