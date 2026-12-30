//! The mixer, measured with signals whose result is known.

use foley_core::*;
use foley_dsp::{db, gain};
use foley_engine::*;
use foley_media::{Pcm, Pool, Source};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const RATE: u32 = 48000;

#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

fn s(x: f64) -> Time {
    Time::from_secs(x)
}
fn sine(hz: f64, amp: f64, secs: f64) -> Vec<f32> {
    (0..(secs * 48000.0) as usize).map(|i| ((i as f64 * hz / 48000.0).fract() * std::f64::consts::TAU).sin() as f32 * amp as f32).collect()
}
fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

struct Lab {
    p: Project,
    pool: Pool,
}

impl Lab {
    fn new() -> Self {
        Lab { p: Project::default(), pool: Pool::new(RATE, || {}) }
    }
    fn sound(&mut self, name: &str, x: Vec<f32>) -> Id {
        let path = PathBuf::from(format!("/{name}"));
        let len = Time::from_samples(x.len() as i64, RATE);
        self.pool.put(&path, Arc::new(Source::new(Pcm { rate: RATE, l: x, r: None }, RATE, 1)));
        self.p.add_media(Media { path, name: name.into(), len, channels: 1, rate: RATE, hash: String::new(), credit: String::new() })
    }
    fn track(&self, i: usize) -> Id {
        self.p.tracks[i].id
    }
    fn render(&mut self, o: Render) -> Rendered {
        render(&self.p, &mut self.pool, &o, |_| true).unwrap()
    }
    fn mix(&mut self) -> Vec<f32> {
        self.render(Render { tail: false, ..Render::default() }).l
    }
}

#[test]
fn a_clip_plays_exactly_what_the_file_holds() {
    let mut lab = Lab::new();
    let x = sine(440.0, 0.5, 1.0);
    let m = lab.sound("a", x.clone());
    let t = lab.track(0);
    let c = lab.p.place(t, m, s(0.5)).unwrap();
    // This file stops on a jump, so its last 3 ms are faded. The rest is untouched.
    let end = x.len() - 144;
    assert!(lab.mix()[24000..24000 + end] == x[..end]);
    // Cutting it in pieces must change nothing at all.
    let right = lab.p.split(&[c], s(0.8));
    lab.p.split(&right, s(1.1));
    let got = lab.mix();
    assert!(got[24000..].iter().zip(&x[..end]).all(|(a, b)| (a - b).abs() < 1e-6));
}

#[test]
fn levels_and_panning_are_right() {
    let mut lab = Lab::new();
    let m = lab.sound("a", sine(440.0, 0.5, 1.0));
    let (t, base) = (lab.track(0), rms(&sine(440.0, 0.5, 1.0)));
    let c = lab.p.place(t, m, Time::ZERO).unwrap();
    lab.p.clip_mut(c).unwrap().gain_db = -6.0;
    lab.p.track_mut(t).unwrap().gain_db = -3.0;
    lab.p.track_mut(MASTER).unwrap().gain_db = 2.0;
    assert!((db(rms(&lab.mix()) / base) + 7.0).abs() < 0.02);
    lab.p.track_mut(t).unwrap().pan = 1.0;
    let r = lab.render(Render::default());
    assert!(rms(&r.l) < 1e-6 && (db(rms(&r.r) / base) + 7.0).abs() < 0.02);
}

#[test]
fn fades_and_lines_follow_their_drawing() {
    let mut lab = Lab::new();
    let m = lab.sound("dc", vec![0.5; 96000]);
    let t = lab.track(0);
    let c = lab.p.place(t, m, Time::ZERO).unwrap();
    for (shape, _) in Shape::NAMED {
        let clip = lab.p.clip_mut(c).unwrap();
        clip.fade_in = Fade { len: s(0.5), shape };
        clip.fade_out = Fade { len: s(0.25), shape };
        let out = lab.mix();
        for i in (0..24000).step_by(500) {
            assert!((out[i] - 0.5 * shape.gain(i as f32 / 24000.0)).abs() < 1e-4, "{shape:?} at {i}");
            let k = 95999 - i / 2;
            assert!((out[k] - 0.5 * shape.gain((96000 - k) as f32 / 12000.0)).abs() < 1e-3);
        }
    }
    let clip = lab.p.clip_mut(c).unwrap();
    (clip.fade_in, clip.fade_out) = Default::default();
    clip.volume.insert(s(0.5), 0.0);
    clip.volume.insert(s(1.0), -20.0);
    clip.volume.insert(s(1.5), -6.0);
    let out = lab.mix();
    for (at, want) in [(0.3, 0.0), (0.75, -10.0), (1.25, -13.0), (1.8, -6.0)] {
        let got = db(out[(at * 48000.0) as usize] / 0.5);
        assert!((got - want).abs() < 0.05, "at {at}: {got}, wanted {want}");
    }
}

#[test]
fn a_crossfade_keeps_loudness_and_a_cover_silences() {
    let mut lab = Lab::new();
    let mut rng = foley_dsp::Rng::new(1);
    let mut noise = || (0..96000).map(|_| rng.both() * 0.5).collect::<Vec<f32>>();
    let (a, b) = (noise(), noise());
    let (a, b) = (lab.sound("a", a), lab.sound("b", b));
    let t = lab.track(0);
    lab.p.place(t, a, Time::ZERO);
    lab.p.place(t, b, s(1.0));
    let out = lab.mix();
    let d = db(rms(&out[60000..84000]) / rms(&out[..40000]));
    assert!(d.abs() < 0.2, "crossfade changed loudness by {d} dB");
    let mut lab = Lab::new();
    let (tone, quiet) = (lab.sound("tone", sine(300.0, 0.5, 2.0)), lab.sound("quiet", vec![0.0; 24000]));
    let t = lab.track(0);
    lab.p.place(t, tone, Time::ZERO);
    lab.p.place(t, quiet, s(1.0));
    let out = lab.mix();
    assert!(rms(&out[48200..71800]) < 1e-6 && rms(&out[..47000]) > 0.35 && rms(&out[73000..]) > 0.35);
    let jump = out.windows(3).map(|w| (w[2] - 2.0 * w[1] + w[0]).abs()).fold(0.0, f32::max);
    assert!(jump < 0.03, "click of {jump}");
}

#[test]
fn effects_with_delay_stay_in_time() {
    let mut lab = Lab::new();
    let mut click = vec![0.0; 48000];
    click[24000] = 0.5;
    let m = lab.sound("click", click);
    let (a, b) = (lab.track(0), lab.track(1));
    let bus = lab.p.add_track("bus", TrackKind::Bus);
    lab.p.place(a, m, Time::ZERO);
    let c = lab.p.place(b, m, Time::ZERO).unwrap();
    lab.p.set_output(b, bus).unwrap();
    // One track is plain. The other passes a limiter on the clip, the track, and the bus.
    for place in [edit::Rack::Clip(c), edit::Rack::Track(b), edit::Rack::Track(bus)] {
        lab.p.add_effect(place, "limiter");
    }
    let out = lab.mix();
    let loud: Vec<usize> = out.iter().enumerate().filter(|(_, v)| v.abs() > 0.05).map(|(i, _)| i).collect();
    assert_eq!(loud, vec![24000], "arrived apart");
    assert!((out[24000] - 1.0).abs() < 0.01);
    assert_eq!(out.len(), 48000);
}

#[test]
fn mute_solo_buses_and_sends() {
    let mut lab = Lab::new();
    let m = lab.sound("a", sine(440.0, 0.25, 1.0));
    let base = rms(&sine(440.0, 0.25, 1.0));
    let (a, b) = (lab.track(0), lab.track(1));
    let bus = lab.p.add_track("bus", TrackKind::Bus);
    lab.p.place(a, m, Time::ZERO);
    lab.p.place(b, m, Time::ZERO);
    let level = |lab: &mut Lab| rms(&lab.mix()) / base;
    assert!((level(&mut lab) - 2.0).abs() < 0.01);
    lab.p.track_mut(a).unwrap().mute = true;
    assert!((level(&mut lab) - 1.0).abs() < 0.01);
    lab.p.track_mut(a).unwrap().mute = false;
    lab.p.track_mut(b).unwrap().solo = true;
    assert!((level(&mut lab) - 1.0).abs() < 0.01);
    lab.p.set_output(b, bus).unwrap();
    assert!((level(&mut lab) - 1.0).abs() < 0.01, "a soloed track is cut off by its bus");
    lab.p.track_mut(b).unwrap().solo = false;
    lab.p.track_mut(bus).unwrap().solo = true;
    assert!((level(&mut lab) - 1.0).abs() < 0.01, "a soloed bus hears nothing");
    lab.p.track_mut(bus).unwrap().solo = false;
    lab.p.add_send(a, bus).unwrap();
    lab.p.track_mut(a).unwrap().sends[0].gain_db = 0.0;
    assert!((level(&mut lab) - 3.0).abs() < 0.01);
    lab.p.track_mut(a).unwrap().gain_db = MIN_DB;
    assert!((level(&mut lab) - 1.0).abs() < 0.01);
    lab.p.track_mut(a).unwrap().sends[0].pre = true;
    assert!((level(&mut lab) - 2.0).abs() < 0.01);
}

#[test]
fn one_track_can_duck_another() {
    let mut lab = Lab::new();
    let music = lab.sound("music", sine(300.0, 0.4, 3.0));
    let voice = lab.sound("voice", sine(1500.0, 0.4, 1.0));
    let (a, b) = (lab.track(0), lab.track(1));
    lab.p.place(a, music, Time::ZERO);
    lab.p.place(b, voice, s(1.0));
    let e = lab.p.add_effect(edit::Rack::Track(a), "compressor");
    let fx = &mut lab.p.track_mut(a).unwrap().effects[0];
    assert_eq!(fx.id, e);
    fx.side = Some(b);
    fx.params = [("threshold", -40.0), ("ratio", 10.0), ("release", 50.0)].map(|(k, v)| (k.to_string(), v)).into();
    let r = lab.render(Render { only: None, tail: false, ..Render::default() }).l;
    lab.p.track_mut(b).unwrap().mute = false;
    let during = rms(&foley_only(&r[72000..90000], 300.0));
    let before = rms(&foley_only(&r[24000..42000], 300.0));
    assert!(db(during / before) < -15.0, "only {} dB", db(during / before));
}

/// The part of a signal at one frequency.
fn foley_only(x: &[f32], hz: f64) -> Vec<f32> {
    let w = hz * std::f64::consts::TAU / 48000.0;
    let (mut c, mut d) = (0.0, 0.0);
    for (i, v) in x.iter().enumerate() {
        c += *v as f64 * (i as f64 * w).cos();
        d += *v as f64 * (i as f64 * w).sin();
    }
    let k = 2.0 / x.len() as f64;
    (0..x.len()).map(|i| ((c * (i as f64 * w).cos() + d * (i as f64 * w).sin()) * k) as f32).collect()
}

#[test]
fn clip_effects_come_before_the_fade_and_ring_on_after_the_end() {
    let mut lab = Lab::new();
    let m = lab.sound("tone", sine(500.0, 0.5, 1.0));
    let t = lab.track(0);
    let c = lab.p.place(t, m, Time::ZERO).unwrap();
    lab.p.add_effect(edit::Rack::Clip(c), "saturate");
    let loud = lab.mix();
    lab.p.clip_mut(c).unwrap().gain_db = -12.0;
    let soft = lab.mix();
    // Turning a clip down changes its level and nothing else.
    assert!(loud.iter().zip(&soft).all(|(a, b)| (a * gain(-12.0) - b).abs() < 1e-4));
    // The first milliseconds are not lost, although the effect takes 24 samples.
    assert!((soft[60] / gain(-12.0) - loud[60]).abs() < 1e-3 && loud[..60].iter().any(|v| v.abs() > 0.1));

    lab.p.rack_mut(edit::Rack::Clip(c)).unwrap()[0].kind = "delay".into();
    let r = lab.render(Render::default()).l;
    assert!(r.len() > 60000 && rms(&r[52000..60000]) > 0.01, "the echo stops with the clip");
    lab.p.clip_mut(c).unwrap().fade_out.len = s(0.2);
    let r = lab.render(Render::default()).l;
    assert!(r.get(52000..60000).is_none_or(|x| rms(x) < 1e-4), "a faded clip still echoes");
}

#[test]
fn a_recorded_space_can_be_used_and_changed_while_playing() {
    let mut lab = Lab::new();
    let mut click = vec![0.0; 24000];
    click[4800] = 0.8;
    let m = lab.sound("click", click);
    let mut echo = vec![0.0; 24000];
    (echo[0], echo[12000]) = (0.5, 0.5);
    lab.sound("echo", echo);
    let t = lab.track(0);
    lab.p.place(t, m, Time::ZERO);
    let id = lab.p.add_effect(edit::Rack::Track(t), "convolve");
    lab.p.with_track(t, |t| {
        t.effects[0].file = Some("/echo".into());
        t.effects[0].params.insert("space".into(), 0.0);
    });
    let r = lab.render(Render::default()).l;
    let loud: Vec<usize> = (0..r.len()).filter(|i| r[*i].abs() > 0.1).collect();
    assert!(loud.contains(&4800) && loud.contains(&16800), "{loud:?}");
    // Another space while the same effect is running needs a new echo.
    let mut b = Builder::default();
    let (mut player, mut ctl) = player(RATE);
    ctl.send(b.build(&lab.p, &mut lab.pool, true).0);
    ctl.play(0);
    let mut buf = vec![0f32; 2048];
    player.fill(&mut buf, 2, Duration::ZERO);
    lab.p.with_track(t, |t| {
        assert_eq!(t.effects[0].id, id);
        t.effects[0].params.insert("space".into(), 3.0);
    });
    assert!(ctl.ready());
    ctl.send(b.build(&lab.p, &mut lab.pool, false).0);
    ctl.seek(0);
    let mut out: Vec<f32> = vec![];
    for _ in 0..60 {
        assert_no_alloc::assert_no_alloc(|| player.fill(&mut buf, 2, Duration::ZERO));
        out.extend(buf.iter().step_by(2));
    }
    assert!(rms(&out[30000..50000]) > 1e-4, "the stairwell does not ring");
}

/// A project that uses a bit of everything.
fn busy() -> Lab {
    let mut lab = Lab::new();
    let mut rng = foley_dsp::Rng::new(5);
    let a = lab.sound("a", sine(220.0, 0.3, 2.0));
    let b = lab.sound("b", (0..60000).map(|i| rng.both() * 0.4 * (-(i as f32) / 9000.0).exp()).collect());
    let (t0, t1) = (lab.track(0), lab.track(1));
    let bus = lab.p.add_track("bus", TrackKind::Bus);
    let c = lab.p.place(t0, a, s(0.1)).unwrap();
    lab.p.place(t0, b, s(1.7));
    let d = lab.p.place(t1, b, s(0.33333)).unwrap();
    lab.p.clip_mut(c).unwrap().fade_in = Fade { len: s(0.2), shape: Shape::SCurve };
    lab.p.clip_mut(c).unwrap().volume.insert(s(0.7), -9.0);
    lab.p.clip_mut(d).unwrap().speed = 1.3;
    lab.p.clip_mut(d).unwrap().reverse = true;
    lab.p.set_output(t1, bus).unwrap();
    lab.p.add_send(t0, bus).unwrap();
    for k in ["eq", "compressor", "saturate", "chorus"] {
        lab.p.add_effect(edit::Rack::Track(t0), k);
    }
    for k in ["delay", "reverb"] {
        lab.p.add_effect(edit::Rack::Track(bus), k);
    }
    lab.p.add_effect(edit::Rack::Clip(d), "tremolo");
    lab.p.add_effect(edit::Rack::Track(MASTER), "limiter");
    let e = lab.p.track(t0).unwrap().effects[0].id;
    let mut curve = Curve::default();
    curve.insert(s(0.2), -10.0);
    curve.insert(s(1.5), 12.0);
    lab.p.track_mut(t0).unwrap().lanes.push(Lane { target: Target::Effect { effect: e, param: "g3".into() }, curve, on: true });
    // Prepare the stretched clip.
    lab.mix();
    lab
}

fn play(lab: &mut Lab, sizes: &[usize], n: usize) -> Vec<f32> {
    let (mut player, mut ctl) = player(RATE);
    let (g, missing) = Builder::default().build(&lab.p, &mut lab.pool, true);
    assert!(missing.is_empty());
    ctl.send(g);
    ctl.play(0);
    let mut out = vec![0f32; n * 2];
    let (mut at, mut i) = (0, 0);
    while at < out.len() {
        let k = (sizes[i % sizes.len()] * 2).min(out.len() - at);
        assert_no_alloc::assert_no_alloc(|| player.fill(&mut out[at..at + k], 2, Duration::ZERO));
        at += k;
        i += 1;
    }
    out.iter().step_by(2).copied().collect()
}

#[test]
fn playback_is_the_same_at_any_buffer_size_and_matches_the_export() {
    let mut lab = busy();
    let n = 90000;
    let whole = play(&mut lab, &[1024], n);
    for sizes in [&[1][..], &[64], &[37, 511, 3], &[4096]] {
        assert_eq!(play(&mut lab, sizes, n), whole, "{sizes:?}");
    }
    let (g, _) = Builder::default().build(&lab.p, &mut lab.pool, true);
    let lat = g.latency() as usize;
    assert!(lat > 0);
    let file = lab.render(Render::default()).l;
    // Playback opens with a very short fade, then every sample is equal.
    let worst = (2000..n - lat).map(|i| (whole[i + lat] - file[i]).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-6, "differs by {worst}");
    assert!(rms(&file) > 0.05);
}

#[test]
fn edits_during_playback_do_not_click_or_allocate() {
    let mut lab = Lab::new();
    let m = lab.sound("a", sine(200.0, 0.3, 4.0));
    let t = lab.track(0);
    lab.p.place(t, m, Time::ZERO);
    lab.p.add_effect(edit::Rack::Track(t), "tone");
    lab.p.add_effect(edit::Rack::Track(t), "reverb");
    lab.p.track_mut(t).unwrap().effects[1].mix = 0.3;
    let (mut player, mut ctl) = player(RATE);
    let mut b = Builder::default();
    ctl.send(b.build(&lab.p, &mut lab.pool, true).0);
    ctl.play(0);
    let mut out: Vec<f32> = vec![];
    let mut buf = [0f32; 512];
    let mut sent = 0;
    for i in 0..400 {
        if i % 7 == 3 && ctl.ready() {
            sent += 1;
            let tr = lab.p.track_mut(t).unwrap();
            tr.gain_db = -((sent % 5) as f32) * 2.0;
            tr.effects[0].params.insert("bass".into(), (sent % 4) as f32 * 3.0);
            tr.effects[1].on = sent % 3 != 0;
            ctl.send(b.build(&lab.p, &mut lab.pool, false).0);
        }
        assert_no_alloc::assert_no_alloc(|| player.fill(&mut buf, 2, Duration::ZERO));
        out.extend(buf.iter().step_by(2));
    }
    assert!(sent > 40);
    let bend = out[4000..].windows(4).map(|w| (w[3] - 3.0 * w[2] + 3.0 * w[1] - w[0]).abs()).fold(0.0, f32::max);
    // The largest gain change here, 0.6 over 6 ms on a signal of 0.85, bends by about 0.0035.
    assert!(bend < 0.006, "click of {bend}");
    assert!(rms(&out[50000..]) > 0.05);
}

#[test]
fn transport_stops_jumps_loops_and_scrubs_cleanly() {
    let mut lab = Lab::new();
    // A slow ramp, so the output says which moment is playing.
    let m = lab.sound("ramp", (0..96000).map(|i| i as f32 / 96000.0 * 0.9 + 0.01).collect());
    let t = lab.track(0);
    lab.p.place(t, m, Time::ZERO);
    let (mut player, mut ctl) = player(RATE);
    ctl.send(Builder::default().build(&lab.p, &mut lab.pool, true).0);
    let mut buf = vec![0f32; 2048];
    let mut go = |ctl: &mut Controls, n: usize| {
        let mut last: Vec<f32> = vec![];
        for _ in 0..n {
            player.fill(&mut buf, 2, Duration::ZERO);
            last.extend(buf.iter().step_by(2));
        }
        ctl.heard();
        last
    };
    assert!(go(&mut ctl, 2).iter().all(|v| *v == 0.0));
    ctl.play(48000);
    let out = go(&mut ctl, 4);
    assert!((out[4000] - (0.45 + 0.01 + 4000.0 / 96000.0 * 0.9)).abs() < 0.001, "{}", out[4000]);
    assert!(ctl.last.unwrap().playing);
    ctl.seek(9600);
    let out = go(&mut ctl, 4);
    assert!(out[4000] > 0.1 && out[4000] < 0.15, "{}", out[4000]);
    assert!(out.windows(2).all(|w| (w[1] - w[0]).abs() < 0.03));
    ctl.set_loop(Some((9600, 14400)));
    ctl.seek(9600);
    let out = go(&mut ctl, 40);
    let (lo, hi) = out[2000..].iter().fold((9f32, 0f32), |m, v| (m.0.min(*v), m.1.max(*v)));
    assert!(lo > 0.0999 && hi < 0.1451, "left the loop: {lo} to {hi}");
    ctl.stop();
    let out = go(&mut ctl, 4);
    assert_eq!(out[4000], 0.0);
    assert!(out.windows(2).all(|w| (w[1] - w[0]).abs() < 0.03));
    ctl.scrub(48000);
    let out = go(&mut ctl, 6);
    assert!(out[1500] > 0.4 && out[5000] == 0.0);
    ctl.set_loop(None);
    ctl.speed(-1.0);
    ctl.play(48000);
    let out = go(&mut ctl, 8);
    assert!(out[6000] < out[2000] && out[6000] > 0.2, "backwards: {} then {}", out[2000], out[6000]);
}

#[test]
fn exports_reach_their_loudness() {
    let mut lab = Lab::new();
    let mut rng = foley_dsp::Rng::new(8);
    let beats: Vec<f32> =
        (0..480_000).map(|i| rng.both() * 0.5 * (-((i % 24000) as f32) / 4000.0).exp() + (i as f32 * 0.03).sin() * 0.05).collect();
    let m = lab.sound("beats", beats);
    let t = lab.track(0);
    lab.p.place(t, m, Time::ZERO);
    for (_, lufs, peak) in loudness::TARGETS {
        let r = lab.render(Render { target: Some((*lufs, *peak)), ..Render::default() });
        let l = r.loudness.unwrap();
        assert!((l.integrated - lufs).abs() < 0.3, "asked {lufs}, got {}", l.integrated);
        assert!(l.true_peak <= peak + 0.1, "peak {} over {peak}", l.true_peak);
    }
}

#[test]
fn loudness_matches_the_standard() {
    // A 1 kHz stereo sine at -23 dBFS has to read -23 LUFS.
    let x = sine(1000.0, gain(-23.0) as f64, 20.0);
    let m = loudness::measure(&x, &x, RATE).unwrap();
    assert!((m.integrated + 23.0).abs() < 0.1, "{}", m.integrated);
    assert!((m.true_peak + 23.0).abs() < 0.2);
}

#[test]
fn missing_sounds_are_named_and_the_rest_plays() {
    let mut lab = Lab::new();
    let m = lab.sound("a", sine(440.0, 0.5, 1.0));
    let gone = lab.p.add_media(Media {
        path: "/gone.wav".into(),
        name: "gone".into(),
        len: s(1.0),
        channels: 1,
        rate: RATE,
        hash: String::new(),
        credit: String::new(),
    });
    let t = lab.track(0);
    lab.p.place(t, m, Time::ZERO);
    lab.p.place(t, gone, s(1.0));
    let r = lab.render(Render::default());
    assert_eq!(r.missing, vec![Missing(Path::new("/gone.wav").into())]);
    assert!(rms(&r.l[..48000]) > 0.3);
}
