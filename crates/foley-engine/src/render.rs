//! Making the finished mix as fast as the computer can.

use crate::{
    Builder, Graph, Missing,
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

/// A render with everything it needs, so it can run on any thread.
pub struct Job {
    graph: Graph,
    from: i64,
    /// Samples asked for, and samples to wait for the tail after them.
    len: usize,
    ring: usize,
    target: Option<(f64, f64)>,
    pub missing: Vec<Missing>,
}

/// Collects what a render needs. Clips that are still being stretched play in
/// their rough version, so call this once [`Pool::loading`] is 0.
pub fn prepare(p: &Project, pool: &mut Pool, o: &Render) -> Job {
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
    let (mut graph, missing) = Builder::default().build(&p, pool, true);
    graph.offline();
    let rate = pool.rate;
    let (from, to) = o.range.unwrap_or((Time::ZERO, p.end()));
    let (from, to) = (from.samples(rate), to.samples(rate));
    let ring = if o.tail { (mix_tail(&p) * rate as f32) as usize } else { 0 };
    Job { graph, from, len: (to - from).max(0) as usize, ring, target: o.target, missing }
}

/// A render of one clip by itself, with its effects, speed and pitch, but
/// without its level, fades and volume line. Those stay editable.
pub fn prepare_clip(p: &Project, pool: &mut Pool, clip: Id) -> Option<Job> {
    let mut c = p.clip(clip)?.clone();
    let mut q = Project { media: p.media.clone(), rate: p.rate, tempo: p.tempo, ..Project::default() };
    (c.start, c.gain_db, c.pan, c.mute) = (Time::ZERO, 0.0, 0.0, false);
    (c.fade_in, c.fade_out) = Default::default();
    c.volume.keys.clear();
    let t = q.tracks[0].id;
    q.with_track(t, |t| t.clips.push(Arc::new(c)));
    Some(prepare(&q, pool, &Render::default()))
}

/// Renders a project, waiting for its sounds first.
pub fn render(p: &Project, pool: &mut Pool, o: &Render, progress: impl FnMut(f32) -> bool) -> Option<Rendered> {
    // Asking for a graph starts any stretching that is needed.
    prepare(p, pool, o);
    pool.wait();
    prepare(p, pool, o).run(progress)
}

impl Job {
    pub fn rate(&self) -> u32 {
        self.graph.rate
    }

    /// `progress` gets a share from 0 to 1, and stops the work by returning false.
    pub fn run(mut self, mut progress: impl FnMut(f32) -> bool) -> Option<Rendered> {
        let rate = self.graph.rate;
        let n = self.len + self.ring;
        let lead = self.graph.lead();
        let skip = (self.graph.latency() + lead) as usize;
        let (mut l, mut r) = (Vec::with_capacity(n + skip + BLOCK), Vec::with_capacity(n + skip + BLOCK));
        let mut buf = [[0.0; BLOCK]; 2];
        let mut pos = self.from - lead;
        let mut count = 0usize;
        while l.len() < n + skip {
            self.graph.run(pos, BLOCK, &mut buf);
            l.extend_from_slice(&buf[0]);
            r.extend_from_slice(&buf[1]);
            pos += BLOCK as i64;
            count += 1;
            if count.is_multiple_of(512) && !progress(l.len() as f32 / (n + skip) as f32 * if self.target.is_some() { 0.8 } else { 0.95 }) {
                return None;
            }
        }
        for ch in [&mut l, &mut r] {
            ch.drain(..skip);
            ch.truncate(n);
        }
        // The ring-out ends where it can no longer be heard.
        if self.ring > 0 {
            let last = l.iter().zip(&r).rposition(|(a, b)| a.abs().max(b.abs()) > 1e-4).map_or(self.len, |i| (i + 1).max(self.len));
            l.truncate(last);
            r.truncate(last);
        }
        let mut loud = loudness::measure(&l, &r, rate);
        if let (Some((lufs, ceiling)), Some(m)) = (self.target, loud)
            && m.integrated.is_finite()
        {
            fit(&mut l, &mut r, rate, m, lufs, ceiling);
            loud = loudness::measure(&l, &r, rate);
        }
        progress(1.0);
        Some(Rendered { l, r, rate, loudness: loud, missing: self.missing })
    }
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
