//! The mixer. Runs on the audio thread, so nothing here allocates.

use foley_core::{Clip, Curve, Gate, Id, Time};
use foley_dsp::{BLOCK, Line, Side, Slot, Smooth, cubic, gain};
use foley_media::Source;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering::Relaxed},
};

pub(crate) type Stereo = [[f32; BLOCK]; 2];

/// Levels shown in the interface. Written by the audio thread.
#[derive(Default)]
pub struct Meter {
    peak: [AtomicU32; 2],
    power: [AtomicU32; 2],
    /// How far each effect in the rack is turning the level down.
    pub reduction: [AtomicU32; 16],
}

impl Meter {
    fn add(&self, buf: &Stereo, n: usize) {
        for (ch, x) in buf.iter().enumerate() {
            let (mut peak, mut sum) = (0f32, 0f32);
            for v in &x[..n] {
                peak = peak.max(v.abs());
                sum += v * v;
            }
            let p = &self.peak[ch];
            p.store(f32::from_bits(p.load(Relaxed)).max(peak).to_bits(), Relaxed);
            let old = f32::from_bits(self.power[ch].load(Relaxed));
            self.power[ch].store((old + (sum / n.max(1) as f32 - old) * 0.02).to_bits(), Relaxed);
        }
    }
    /// The highest level since the last call.
    pub fn take_peak(&self) -> [f32; 2] {
        [0, 1].map(|c| f32::from_bits(self.peak[c].swap(0, Relaxed)))
    }
    pub fn rms(&self) -> [f32; 2] {
        [0, 1].map(|c| f32::from_bits(self.power[c].load(Relaxed)).sqrt())
    }
}

/// An effect in a rack, with what is needed to keep it going across edits.
pub(crate) struct Unit {
    pub id: Id,
    pub kind: &'static str,
    /// Differs when the effect cannot simply go on, because its file changed.
    pub tag: u64,
    /// Empty in a new graph when the old one already has this effect running.
    pub slot: Option<Box<Slot>>,
    pub vals: Vec<f32>,
    pub on: bool,
    pub mix: f32,
    pub latency: usize,
    /// Place of the node that drives it.
    pub side: Option<usize>,
    pub lanes: Vec<(usize, Arc<Curve>)>,
}

impl Unit {
    pub fn apply(&mut self, bpm: f32) {
        if let Some(s) = &mut self.slot {
            for (i, v) in self.vals.iter().enumerate() {
                s.fx.set(i, *v);
            }
            s.fx.tempo(bpm);
            s.set_mix(self.on, self.mix);
        }
    }
    fn run(&mut self, buf: &mut Stereo, n: usize, at: Time, side: Side) {
        let Some(s) = &mut self.slot else { return };
        for (param, curve) in &self.lanes {
            if let Some(v) = curve.at(at) {
                s.fx.set(*param, v);
            }
        }
        let [l, r] = buf;
        s.run(&mut l[..n], &mut r[..n], side);
    }
}

pub(crate) struct ClipNode {
    pub clip: Arc<Clip>,
    pub gate: Gate,
    pub src: Arc<Source>,
    /// Timeline samples.
    pub start: i64,
    pub end: i64,
    /// Source samples at the clip's start, in the prepared version.
    pub offset: f64,
    /// Not 1 only while the prepared version is still being made.
    pub speed: f64,
    pub reverse: bool,
    pub gain: Smooth,
    pub pan: (f32, f32),
    /// Short ramps where a clip would otherwise start or stop on a jump.
    pub soft_in: i64,
    pub soft_out: i64,
    pub units: Vec<Unit>,
    pub latency: i64,
    pub tail: i64,
}

pub(crate) struct Edge {
    pub from: usize,
    pub gain: Smooth,
    /// Taken before the fader.
    pub pre: bool,
    /// Waits so that all paths into a bus arrive together.
    pub line: [Line; 2],
    pub delay: usize,
}

pub(crate) struct Node {
    pub id: Id,
    pub clips: Vec<ClipNode>,
    pub inputs: Vec<Edge>,
    pub units: Vec<Unit>,
    pub volume: Option<Arc<Curve>>,
    pub pan_lane: Option<Arc<Curve>>,
    pub gain: Smooth,
    /// 1 when it may be heard, 0 when muted or another track is soloed.
    pub open: Smooth,
    pub pan: Smooth,
    pub width: Smooth,
    pub flip: bool,
    /// Samples by which sound entering here trails the timeline.
    pub in_lat: i64,
    pub out_lat: i64,
    pub meter: Arc<Meter>,
    /// Before and after the fader, kept for sends and side-chains.
    pub pre: Stereo,
    pub post: Stereo,
}

/// A whole mixer, ready to run. Nodes are in an order in which every node
/// comes after those that feed it. The last one is the master.
pub struct Graph {
    pub rate: u32,
    pub(crate) step: i64,
    pub(crate) bpm: f32,
    pub(crate) nodes: Vec<Node>,
    pub(crate) k: f32,
    pub(crate) scratch: Stereo,
    pub length: i64,
}

/// Constant-power balance: untouched in the middle, never louder than +0 dB.
pub(crate) fn balance(pan: f32) -> (f32, f32) {
    let p = pan.clamp(-1.0, 1.0);
    let side = |x: f32| (x * std::f32::consts::FRAC_PI_2).cos();
    (side(p.max(0.0)), side((-p).max(0.0)))
}

impl Graph {
    /// Samples between a moment entering the mixer and leaving it.
    pub fn latency(&self) -> i64 {
        self.nodes.last().map_or(0, |n| n.out_lat)
    }

    /// How many samples before a starting point the mixer has to begin, so that
    /// effects on clips are already filled when the point is reached.
    pub fn lead(&self) -> i64 {
        self.nodes.iter().flat_map(|n| &n.clips).map(|c| c.latency).max().unwrap_or(0)
    }

    /// Takes over running effects and moving faders from the graph before, so
    /// an edit during playback is not heard as a click. Does not allocate.
    pub fn adopt(&mut self, old: &mut Graph) {
        fn units(new: &mut [Unit], old: &mut [Unit]) {
            // An effect that was made anew stays.
            for u in new.iter_mut().filter(|u| u.slot.is_none()) {
                if let Some(o) = old.iter_mut().find(|o| o.id == u.id && o.kind == u.kind && o.tag == u.tag && o.slot.is_some()) {
                    std::mem::swap(&mut u.slot, &mut o.slot);
                }
            }
        }
        let bpm = self.bpm;
        for n in &mut self.nodes {
            if let Some(o) = old.nodes.iter_mut().find(|o| o.id == n.id) {
                units(&mut n.units, &mut o.units);
                for (a, b) in [(&mut n.gain, &o.gain), (&mut n.open, &o.open), (&mut n.pan, &o.pan), (&mut n.width, &o.width)] {
                    let to = a.target();
                    *a = *b;
                    a.set(to);
                }
                for e in &mut n.inputs {
                    let id = old_from(&o.inputs, e, o.id);
                    if let Some(i) = id {
                        let was = &mut o.inputs[i];
                        if was.delay == e.delay {
                            std::mem::swap(&mut was.line, &mut e.line);
                        }
                        let to = e.gain.target();
                        e.gain = was.gain;
                        e.gain.set(to);
                    }
                }
                for c in &mut n.clips {
                    if let Some(oc) = o.clips.iter_mut().find(|oc| oc.clip.id == c.clip.id) {
                        units(&mut c.units, &mut oc.units);
                        let to = c.gain.target();
                        c.gain = oc.gain;
                        c.gain.set(to);
                    }
                }
            }
            n.units.iter_mut().chain(n.clips.iter_mut().flat_map(|c| &mut c.units)).for_each(|u| u.apply(bpm));
        }
    }

    /// Tells every effect that it may take its time.
    pub fn offline(&mut self) {
        for u in self.nodes.iter_mut().flat_map(|n| n.units.iter_mut().chain(n.clips.iter_mut().flat_map(|c| &mut c.units))) {
            if let Some(s) = &mut u.slot {
                s.fx.offline();
            }
        }
    }

    /// Forgets all sound still in the effects.
    pub fn reset(&mut self) {
        let bpm = self.bpm;
        for n in &mut self.nodes {
            [&mut n.gain, &mut n.open, &mut n.pan, &mut n.width].into_iter().for_each(|s| s.jump());
            for u in n.units.iter_mut().chain(n.clips.iter_mut().flat_map(|c| &mut c.units)) {
                u.apply(bpm);
                if let Some(s) = &mut u.slot {
                    s.reset();
                }
            }
            for c in &mut n.clips {
                c.gain.jump();
            }
            for e in &mut n.inputs {
                e.gain.jump();
                e.line.iter_mut().for_each(|l| l.clear());
            }
        }
    }

    /// Makes `n` samples starting at timeline position `pos`. Because effects
    /// take time, what comes out belongs to `pos - self.latency()`.
    pub fn run(&mut self, pos: i64, n: usize, out: &mut Stereo) {
        let n = n.min(BLOCK);
        let count = self.nodes.len();
        for i in 0..count {
            let (before, rest) = self.nodes.split_at_mut(i);
            let node = &mut rest[0];
            let mut buf: Stereo = [[0.0; BLOCK]; 2];
            for c in &mut node.clips {
                clip(c, pos - node.in_lat, n, self.step, self.k, &mut self.scratch, &mut buf);
            }
            for e in &mut node.inputs {
                let Some(from) = before.get(e.from) else { continue };
                let src = if e.pre { &from.pre } else { &from.post };
                for k in 0..n {
                    let g = e.gain.next(self.k);
                    for ch in 0..2 {
                        e.line[ch].push(src[ch][k]);
                        buf[ch][k] += e.line[ch].get(e.delay) * g;
                    }
                }
            }
            let mut at = pos - node.in_lat;
            for (u, unit) in node.units.iter_mut().enumerate() {
                let side = unit.side.and_then(|s| before.get(s)).map(|s| (&s.pre[0][..n], &s.pre[1][..n]));
                unit.run(&mut buf, n, Time(at * self.step), side);
                at -= unit.latency as i64;
                if let (Some(m), Some(s)) = (node.meter.reduction.get(u), &unit.slot) {
                    m.store(if unit.on { s.fx.reduction() } else { 0.0 }.to_bits(), Relaxed);
                }
            }
            node.pre = buf;
            let t = Time(at * self.step);
            if let Some(v) = node.volume.as_ref().and_then(|c| c.at(t)) {
                node.gain.set(foley_core::db_to_gain(v));
            }
            if let Some(v) = node.pan_lane.as_ref().and_then(|c| c.at(t)) {
                node.pan.set(v);
            }
            let sign = if node.flip { -1.0 } else { 1.0 };
            let steady = node.pan.value() == node.pan.target();
            let mut b = balance(node.pan.value());
            for k in 0..n {
                let g = node.gain.next(self.k) * node.open.next(self.k) * sign;
                if !steady {
                    b = balance(node.pan.next(self.k));
                }
                let w = node.width.next(self.k);
                let (m, s) = ((buf[0][k] + buf[1][k]) * 0.5, (buf[0][k] - buf[1][k]) * 0.5 * w);
                buf[0][k] = (m + s) * g * b.0;
                buf[1][k] = (m - s) * g * b.1;
            }
            // Settle exactly, so that a steady mix is bit for bit the same every time.
            for s in [&mut node.gain, &mut node.open, &mut node.pan, &mut node.width] {
                if (s.value() - s.target()).abs() < 1e-6 {
                    s.jump();
                }
            }
            node.meter.add(&buf, n);
            node.post = buf;
        }
        if let Some(m) = self.nodes.last() {
            for ch in 0..2 {
                out[ch][..n].copy_from_slice(&m.post[ch][..n]);
            }
        }
    }
}

fn old_from(old: &[Edge], new: &Edge, _node: Id) -> Option<usize> {
    old.iter().position(|o| o.from == new.from && o.pre == new.pre)
}

/// Adds one clip to a track: the sound itself, then its effects, then its
/// level and fades, so that the line on the clip is what is heard.
fn clip(c: &mut ClipNode, pos: i64, n: usize, step: i64, k: f32, buf: &mut Stereo, out: &mut Stereo) {
    // Effects that take time are fed early, so the clip stays where it is.
    let at = pos + c.latency;
    if c.gate.silent || at + n as i64 <= c.start || pos >= c.end + c.tail || (c.units.is_empty() && at >= c.end) {
        c.gain.jump();
        return;
    }
    buf.iter_mut().for_each(|b| b[..n].fill(0.0));
    let (a, b) = ((c.start - at).clamp(0, n as i64) as usize, (c.end - at).clamp(0, n as i64) as usize);
    if a < b {
        read(c, at, a, b, buf);
        soften(c, at, a, b, buf);
    }
    let mut t = at;
    for u in &mut c.units {
        u.run(buf, n, Time(t * step), None);
        t -= u.latency as i64;
    }
    shape(c, pos, n, step, k, buf);
    for ch in 0..2 {
        for i in 0..n {
            out[ch][i] += buf[ch][i];
        }
    }
}

/// Short ramps at edges that would otherwise click.
fn soften(c: &ClipNode, at: i64, a: usize, b: usize, buf: &mut Stereo) {
    if at + a as i64 >= c.start + c.soft_in && at + b as i64 <= c.end - c.soft_out {
        return;
    }
    for i in a..b {
        let (head, tail) = (at + i as i64 - c.start, c.end - 1 - at - i as i64);
        let mut g = 1.0;
        if head < c.soft_in {
            g *= head as f32 / c.soft_in as f32;
        }
        if tail < c.soft_out {
            g *= tail as f32 / c.soft_out as f32;
        }
        buf[0][i] *= g;
        buf[1][i] *= g;
    }
}

/// Copies source samples into `buf[a..b]`.
fn read(c: &ClipNode, at: i64, a: usize, b: usize, buf: &mut Stereo) {
    let pcm = &c.src.pcm;
    let len = pcm.len() as i64;
    let first = c.offset + (at + a as i64 - c.start) as f64 * c.speed;
    let plain = c.speed == 1.0 && !c.reverse;
    let whole = first.round();
    for (ch, data) in [&pcm.l[..], pcm.right()].into_iter().enumerate() {
        let out = &mut buf[ch][a..b];
        if plain && (first - whole).abs() < 1e-3 {
            let from = whole as i64;
            if from >= 0 && from + out.len() as i64 <= len {
                out.copy_from_slice(&data[from as usize..from as usize + out.len()]);
                continue;
            }
            for (i, o) in out.iter_mut().enumerate() {
                let p = from + i as i64;
                let p = if c.clip.looped && len > 0 { p.rem_euclid(len) } else { p };
                *o = usize::try_from(p).ok().and_then(|p| data.get(p)).copied().unwrap_or(0.0);
            }
            continue;
        }
        let get = |i: i64| {
            let i = if c.clip.looped && len > 0 { i.rem_euclid(len) } else { i };
            let i = if c.reverse { len - 1 - i } else { i };
            usize::try_from(i).ok().and_then(|i| data.get(i)).copied().unwrap_or(0.0)
        };
        for (i, o) in out.iter_mut().enumerate() {
            let p = first + i as f64 * c.speed;
            let j = p.floor();
            let f = (p - j) as f32;
            let j = j as i64;
            *o = cubic(get(j - 1), get(j), get(j + 1), get(j + 2), f);
        }
    }
}

/// Applies gain, volume line, fades and covered stretches. After the clip's
/// end, what its effects still sound like keeps the level the clip ended with.
fn shape(c: &mut ClipNode, pos: i64, n: usize, step: i64, k: f32, buf: &mut Stereo) {
    let last = c.clip.end() - Time(1);
    let inside = |t: Time| t.max(c.clip.start).min(last);
    let (from, to) = (Time(pos * step), Time((pos + n as i64) * step));
    let line = |t: Time| if c.clip.volume.is_empty() { 1.0 } else { gain(c.clip.line_db(inside(t))) };
    let (g0, g1) = (line(from), line(to));
    let still = c.gain.value() == c.gain.target();
    let flat = c.gate.fade_in <= from - c.clip.start
        && (c.gate.fade_out <= c.clip.end() - to || c.gate.fade_out == Time::ZERO)
        && c.gate.holes.iter().all(|h| h.1 <= from || h.0 >= to);
    for i in 0..n {
        let mut g = if still { c.gain.value() } else { c.gain.next(k) };
        if g0 != 1.0 || g1 != 1.0 {
            g *= g0 + (g1 - g0) * i as f32 / n as f32;
        }
        if !flat {
            g *= c.gate.gain(&c.clip, inside(Time((pos + i as i64) * step)));
        }
        buf[0][i] *= g * c.pan.0;
        buf[1][i] *= g * c.pan.1;
    }
    if (c.gain.value() - c.gain.target()).abs() < 1e-6 {
        c.gain.jump();
    }
}
