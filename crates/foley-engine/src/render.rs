//! Making the finished mix as fast as the computer can.

use crate::{
    Builder, Missing,
    build::mix_tail,
    loudness::{self, Loudness},
};
use foley_core::{Id, Project, Time};
use foley_dsp::{BLOCK, spec};
use foley_media::Pool;
use std::sync::Arc;

pub struct Render {
    /// The part to render. `None` is everything.
    pub range: Option<(Time, Time)>,
    /// Let reverb and echoes ring out after the end.
    pub tail: bool,
    /// Only what passes through these tracks.
    pub only: Option<Vec<Id>>,
    /// Loudness to reach, and the highest true peak allowed.
    pub target: Option<(f64, f64)>,
    /// Leave out the master's effects and fader, as stems usually do.
    pub skip_master: bool,
}

impl Default for Render {
    fn default() -> Self {
        Render { range: None, tail: true, only: None, target: None, skip_master: false }
    }
}

pub struct Rendered {
    pub l: Vec<f32>,
    pub r: Vec<f32>,
    pub rate: u32,
    pub loudness: Option<Loudness>,
    pub missing: Vec<Missing>,
}

/// Renders a project. `progress` gets a share from 0 to 1, and stops the work
/// by returning false.
pub fn render(p: &Project, pool: &mut Pool, o: &Render, mut progress: impl FnMut(f32) -> bool) -> Option<Rendered> {
    let mut p = p.clone();
    if let Some(only) = &o.only {
        for t in &mut p.tracks {
            Arc::make_mut(t).solo = only.contains(&t.id);
        }
    }
    if o.skip_master {
        let m = Arc::make_mut(&mut p.master);
        (m.effects, m.gain_db, m.pan, m.width) = (vec![], 0.0, 0.0, 1.0);
        m.lanes.clear();
    }
    // The clean versions of stretched clips have to be ready first.
    Builder::default().build(&p, pool, true);
    pool.wait();
    let (mut g, missing) = Builder::default().build(&p, pool, true);
    let rate = pool.rate;
    let (from, to) = o.range.unwrap_or((Time::ZERO, p.end()));
    let (from, to) = (from.samples(rate), to.samples(rate));
    let ring = if o.tail { (mix_tail(&p) * rate as f32) as i64 } else { 0 };
    let n = (to - from + ring).max(0) as usize;
    let skip = g.latency() as usize;
    let (mut l, mut r) = (Vec::with_capacity(n + skip + BLOCK), Vec::with_capacity(n + skip + BLOCK));
    let mut buf = [[0.0; BLOCK]; 2];
    let mut pos = from;
    let mut count = 0usize;
    while l.len() < n + skip {
        g.run(pos, BLOCK, &mut buf);
        l.extend_from_slice(&buf[0]);
        r.extend_from_slice(&buf[1]);
        pos += BLOCK as i64;
        count += 1;
        if count.is_multiple_of(512) && !progress(l.len() as f32 / (n + skip) as f32 * if o.target.is_some() { 0.8 } else { 0.95 }) {
            return None;
        }
    }
    for ch in [&mut l, &mut r] {
        ch.drain(..skip);
        ch.truncate(n);
    }
    // The ring-out ends where it can no longer be heard.
    if ring > 0 {
        let end = (to - from) as usize;
        let last = l.iter().zip(&r).rposition(|(a, b)| a.abs().max(b.abs()) > 1e-4).map_or(end, |i| (i + 1).max(end));
        l.truncate(last);
        r.truncate(last);
    }
    let mut loud = loudness::measure(&l, &r, rate);
    if let (Some((lufs, ceiling)), Some(m)) = (o.target, loud)
        && m.integrated.is_finite()
    {
        fit(&mut l, &mut r, rate, m, lufs, ceiling);
        loud = loudness::measure(&l, &r, rate);
    }
    progress(1.0);
    Some(Rendered { l, r, rate, loudness: loud, missing })
}

/// Reaches a loudness without passing a peak. Limiting makes things quieter,
/// so it corrects itself a few times.
fn fit(l: &mut Vec<f32>, r: &mut Vec<f32>, rate: u32, m: Loudness, lufs: f64, ceiling: f64) {
    let mut up = lufs - m.integrated;
    if m.true_peak + up <= ceiling {
        let g = foley_dsp::gain(up as f32);
        l.iter_mut().chain(r.iter_mut()).for_each(|v| *v *= g);
        return;
    }
    let Some(s) = spec("limiter") else { return };
    let mut best = (l.clone(), r.clone());
    for _ in 0..4 {
        let mut fx = s.make(rate as f32);
        fx.set(0, up.min(24.0) as f32);
        fx.set(1, ceiling as f32);
        fx.reset();
        let d = fx.latency();
        let (mut a, mut b) = (l.clone(), r.clone());
        a.resize(l.len() + d, 0.0);
        b.resize(l.len() + d, 0.0);
        for (x, y) in a.chunks_mut(BLOCK).zip(b.chunks_mut(BLOCK)) {
            fx.run(x, y, None);
        }
        a.drain(..d);
        b.drain(..d);
        let got = loudness::measure(&a, &b, rate).map_or(lufs, |m| m.integrated);
        best = (a, b);
        if (got - lufs).abs() < 0.1 {
            break;
        }
        up += lufs - got;
    }
    (*l, *r) = best;
}
