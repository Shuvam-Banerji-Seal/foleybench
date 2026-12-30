//! A small project made from generated sounds, for tests, pictures and for
//! people who want to look around first.

use crate::session::{Place, RATE, Session};
use foley_core::{edit::Rack, *};
use foley_dsp::{
    Rng,
    synth::{Recipe, Sound, make},
};
use foley_media::{Pcm, Source};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// A calm piece of music at 100 beats per minute.
pub fn music(secs: f32) -> (Vec<f32>, Vec<f32>) {
    let n = (secs * RATE as f32) as usize;
    let (mut l, mut r) = (vec![0f32; n], vec![0f32; n]);
    let beat = 0.6f32;
    let chords: [[f32; 4]; 4] =
        [[220.0, 261.63, 329.63, 392.0], [174.61, 220.0, 261.63, 349.23], [130.81, 196.0, 261.63, 329.63], [196.0, 246.94, 293.66, 392.0]];
    let mut rng = Rng::new(4);
    let mut add = |at: f32, len: f32, pan: f32, f: &mut dyn FnMut(f32) -> f32| {
        let from = (at * RATE as f32) as usize;
        for i in from..(from + (len * RATE as f32) as usize).min(n) {
            let v = f((i - from) as f32 / RATE as f32);
            l[i] += v * (1.0 - pan.max(0.0));
            r[i] += v * (1.0 + pan.min(0.0));
        }
    };
    let tau = std::f32::consts::TAU;
    for b in 0..(secs / beat) as usize {
        let t = b as f32 * beat;
        let chord = chords[(b / 4) % 4];
        if b.is_multiple_of(4) {
            for (i, hz) in chord.iter().enumerate() {
                let pan = i as f32 * 0.4 - 0.6;
                add(t, beat * 4.0, pan, &mut |x| {
                    ((x * hz * tau).sin() + 0.4 * (x * hz * 2.003 * tau).sin())
                        * 0.045
                        * (x * 2.0).min(1.0)
                        * ((beat * 4.0 - x) * 3.0).clamp(0.0, 1.0)
                });
            }
        }
        add(t, beat, 0.0, &mut |x| (x * chord[0] * 0.5 * tau).sin() * 0.20 * (-x * 3.0).exp() * (x * 200.0).min(1.0));
        add(t, 0.25, 0.0, &mut |x| ((48.0 * x + 14.0 * (1.0 - (-x * 32.0).exp()) / 4.0) * tau).sin() * 0.42 * (-x * 14.0).exp());
        for h in 0..2 {
            let mut last = 0.0;
            add(t + h as f32 * beat * 0.5, 0.06, 0.25, &mut |x| {
                let w = rng.both();
                let v = w - last;
                last = w;
                v * 0.05 * (-x * 70.0).exp()
            });
        }
        if b % 2 == 1 {
            let hz = chord[(b / 2) % 4] * 2.0;
            add(t + beat * 0.5, 0.8, -0.3, &mut |x| (x * hz * tau).sin() * 0.07 * (-x * 5.0).exp() * (x * 300.0).min(1.0));
        }
    }
    (l, r)
}

/// Fills an empty session. The files are written into `dir`.
pub fn fill(s: &mut Session, dir: &Path) {
    let _ = std::fs::create_dir_all(dir);
    let sound = |s: &mut Session, name: &str, (l, r): (Vec<f32>, Vec<f32>)| -> PathBuf {
        let path = dir.join(format!("{name}.wav"));
        if !path.exists() {
            let _ = foley_media::write(&path, &l, &r, RATE, foley_media::Format::Wav, foley_media::Quality::default());
        }
        s.pool.put(&path, Arc::new(Source::new(Pcm { rate: RATE, l, r: Some(r) }, RATE, 2)));
        path
    };
    let gen_ = |k: Sound, f: fn(&mut Recipe)| {
        let mut r = k.recipe();
        f(&mut r);
        make(&r, RATE)
    };
    let t = Time::from_secs;
    s.replace(Project::default());
    s.history.edit("Demo", |p| {
        p.name = "Logo reveal".into();
        let ids: Vec<Id> = p.tracks.iter().map(|t| t.id).collect();
        for (i, n) in ids.iter().zip(["Music", "Movement"]) {
            if let Some(t) = p.track_mut(*i) {
                t.name = n.into();
            }
        }
        p.add_track("Hits", TrackKind::Audio);
        p.add_track("Interface", TrackKind::Audio);
        let bus = p.add_track("Room", TrackKind::Bus);
        p.add_effect(Rack::Track(bus), "reverb");
        for (i, tr) in p.tracks.iter_mut().enumerate() {
            Arc::make_mut(tr).color = [0, 4, 2, 3, 7][i % 5];
        }
    });
    let ids: Vec<Id> = s.project().tracks.iter().map(|t| t.id).collect();
    let put = |s: &mut Session, track: usize, at: f64, path: PathBuf| {
        s.import(vec![path], Place::Track { track: ids[track], at: t(at), peak: false });
        s.sel.first().copied().unwrap_or(0)
    };
    let bed = sound(s, "Calm bed 100 bpm", music(14.4));
    let whoosh = sound(s, "Whoosh left to right", gen_(Sound::Whoosh, |_| ()));
    let heavy = sound(s, "Heavy whoosh", gen_(Sound::Heavy, |_| ()));
    let riser = sound(s, "Riser", gen_(Sound::Riser, |r| r.secs = 2.4));
    let boom = sound(s, "Deep boom", gen_(Sound::Boom, |_| ()));
    let hit = sound(s, "Impact", gen_(Sound::Impact, |_| ()));
    let pop = sound(s, "Pop", gen_(Sound::Pop, |_| ()));
    let click = sound(s, "Click", gen_(Sound::Click, |r| r.secs = 0.05));
    let chime = sound(s, "Chime", gen_(Sound::Chime, |_| ()));
    let m = put(s, 0, 0.0, bed);
    let a = put(s, 1, 0.9, whoosh.clone());
    let b = put(s, 1, 1.62, heavy);
    put(s, 1, 4.6, riser);
    let c = put(s, 1, 9.3, whoosh);
    put(s, 2, 2.4, hit.clone());
    put(s, 2, 7.0, boom);
    put(s, 2, 9.75, hit);
    for i in 0..5 {
        put(s, 3, 3.6 + i as f64 * 0.3, if i % 2 == 0 { pop.clone() } else { click.clone() });
    }
    put(s, 3, 11.0, chime);
    s.history.edit("Demo", |p| {
        let bus = ids[4];
        for (i, db) in [(1, -10.0), (2, -14.0)] {
            let _ = p.add_send(ids[i], bus);
            if let Some(t) = p.track_mut(ids[i]) {
                t.sends[0].gain_db = db;
            }
        }
        p.each_clip(&[m], |c| {
            c.gain_db = -5.0;
            c.fade_in = Fade { len: t(0.8), shape: Shape::SCurve };
            c.fade_out = Fade { len: t(2.2), shape: Shape::EqualPower };
            for (at, v) in [(6.4, 0.0), (6.95, -11.0), (8.2, -11.0), (9.0, 0.0)] {
                c.volume.insert(t(at), v);
            }
        });
        p.each_clip(&[a, b, c], |c| c.gain_db = -4.0);
        p.with_track(ids[0], |t| {
            t.effects.push(Effect {
                id: 9000,
                kind: "eq".into(),
                on: true,
                mix: 1.0,
                side: None,
                file: None,
                params: [("g3".to_string(), -3.5), ("f3".to_string(), 320.0), ("g7".to_string(), 2.5)].into(),
            })
        });
        p.add_effect(Rack::Track(MASTER), "limiter");
        p.next_id = p.next_id.max(9001);
        for (x, n) in [(2.4, "Logo hits"), (7.0, "Title"), (11.0, "End card")] {
            p.add_marker(t(x), n);
        }
        p.add_region(t(3.5), t(5.2), "Icons");
        p.tempo.bpm = 100.0;
    });
    s.sel = vec![b];
    s.track = ids[1];
    s.cursor = t(2.4);
    s.history = History::new((**s.project()).clone());
}
