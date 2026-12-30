//! Plays chirps through a speaker while recording them with the microphone,
//! and says how far the recording lies from the original on the timeline.
//! `cargo run --example roundtrip -- OUTPUT-ID VOLUME(0..1)`

use foley_core::*;
use foley_engine::input::{chirp, find_chirps};
use foleybench::{actions::Action, session::*, settings::Settings};
use std::{sync::Arc, time::*};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let volume: f32 = a[2].parse().expect("volume");
    let mut s = Session::new(Settings { device: Some(a[1].clone()), volume, ..Settings::default() }, false, Arc::new(|| ()));
    let wait = |s: &mut Session, secs: f32, done: &dyn Fn(&Session) -> bool| {
        let t = Instant::now();
        while t.elapsed().as_secs_f32() < secs && !done(s) {
            s.tick(false);
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let c = chirp(RATE);
    let at: Vec<usize> = (0..5).map(|i| 40_000 + i * 30_000).collect();
    let mut x = vec![0f32; 200_000];
    at.iter().for_each(|a| x[*a..*a + c.len()].copy_from_slice(&c));
    let track = s.track;
    s.path = Some(std::env::temp_dir().join("roundtrip/x.foley"));
    s.keep_sound("Chirps", x.clone(), x, Place::Track { track, at: Time::ZERO, peak: false });
    wait(&mut s, 2.0, &|s| s.project().clips().next().is_some());
    wait(&mut s, 0.3, &|_| false);
    if std::env::var("MEASURE").is_ok() {
        s.run(Action::MeasureDelay);
        wait(&mut s, 8.0, &|s| !s.is_measuring());
        s.toasts.drain(..).for_each(|t| println!("{}", t.text));
    }
    s.track = s.project().tracks[1].id;
    s.run(Action::Record);
    wait(&mut s, 4.6, &|_| false);
    s.run(Action::Record);
    wait(&mut s, 1.0, &|s| s.project().clips().count() == 2);
    let p = s.project().clone();
    let take = p.tracks[1].clips.first().expect("a recording");
    let src = s.source(take).expect("its sound");
    let found = find_chirps(&src.pcm.mono(), &c, 5, RATE);
    let clear = found.iter().map(|f| f.1).fold(f32::MAX, f32::min);
    let start = take.start.samples(RATE) as f64;
    let mut off: Vec<f64> = found.iter().zip(&at).map(|(f, a)| (f.0 + start - *a as f64) / 48.0).collect();
    off.sort_by(f64::total_cmp);
    println!(
        "clearness {clear:.1}; the recording lies {:?} ms from the original",
        off.iter().map(|x| (x * 10.0).round() / 10.0).collect::<Vec<_>>()
    );
    s.toasts.iter().for_each(|t| println!("{}", t.text));
}
