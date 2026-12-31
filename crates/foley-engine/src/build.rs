//! Turning a project into a [`Graph`]. Runs on the interface thread.

use crate::graph::{ClipNode, Edge, Graph, Meter, Node, Unit, balance};
use foley_core::{Effect, FLICKS, Id, Lane, MASTER, Project, Target, Time, Track, db_to_gain, overlap::resolve};
use foley_dsp::{BLOCK, Line, Slot, Smooth, smooth_k, spec};
use foley_media::{Pool, Variant};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

/// A sound that is not loaded, so it cannot be heard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing(pub PathBuf);

/// Builds graphs, and remembers what the last one contained.
#[derive(Default)]
pub struct Builder {
    /// Effects running in the last graph that was handed over.
    running: HashMap<(Id, &'static str, u64), usize>,
    /// Echoes of spaces that were built before.
    echoes: HashMap<u64, Arc<foley_dsp::convolve::Echo>>,
    meters: HashMap<Id, Arc<Meter>>,
}

impl Builder {
    /// Has all effects of a kind made anew with the next graph.
    pub fn renew(&mut self, kind: &str) {
        self.running.retain(|(_, k, _), _| *k != kind);
    }

    pub fn meter(&mut self, id: Id) -> Arc<Meter> {
        self.meters.entry(id).or_default().clone()
    }

    /// The echo a convolution needs, from its file or built.
    fn echo(&mut self, e: &Effect, tag: u64, pool: &mut Pool) -> Option<Arc<foley_dsp::convolve::Echo>> {
        if let Some(x) = self.echoes.get(&tag) {
            return Some(x.clone());
        }
        let space = e.params.get("space").map_or(1, |v| v.round().max(0.0) as usize);
        let echo = if space > 0 {
            foley_dsp::convolve::space(space, pool.rate)
        } else {
            let path = e.file.as_ref()?;
            pool.request(path);
            let s = pool.get(path)?;
            foley_dsp::convolve::prepare(&s.pcm.l, s.pcm.right(), pool.rate, pool.rate)
        };
        let echo = Arc::new(echo);
        self.echoes.insert(tag, echo.clone());
        Some(echo)
    }

    #[allow(clippy::too_many_arguments)]
    fn unit(
        &mut self,
        pool: &mut Pool,
        e: &Effect,
        lanes: &[Lane],
        rate: f32,
        place: &HashMap<Id, usize>,
        before: usize,
        fresh: bool,
    ) -> Option<Unit> {
        let s = spec(&e.kind)?;
        let vals: Vec<f32> = s.params.iter().map(|p| e.params.get(p.id).map_or(p.default, |v| p.clamp(*v))).collect();
        let mut tag = 0;
        let mut echo = None;
        if s.kind == "convolve" {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut h = DefaultHasher::new();
            let space = e.params.get("space").map_or(1, |v| v.round().max(0.0) as usize);
            (space, if space == 0 { e.file.clone() } else { None }).hash(&mut h);
            tag = h.finish();
            echo = self.echo(e, tag, pool);
            // Until a file has loaded, this is another, silent effect.
            tag ^= echo.is_none() as u64;
        }
        // An effect that is running already is taken over and not made again.
        let known = self.running.get(&(e.id, s.kind, tag)).copied().filter(|_| !fresh);
        let slot = known.is_none().then(|| {
            let mut slot = Slot::new(s, rate);
            if let Some(x) = &echo {
                slot.fx.impulse(&x.0, &x.1);
            }
            Box::new(slot)
        });
        let latency = known.or(slot.as_ref().map(|s| s.latency())).unwrap_or(0);
        Some(Unit {
            id: e.id,
            kind: s.kind,
            tag,
            slot,
            vals,
            on: e.on,
            mix: e.mix,
            latency,
            side: if s.side { e.side.and_then(|t| place.get(&t)).copied().filter(|p| *p < before) } else { None },
            lanes: lanes
                .iter()
                .filter(|l| l.on && !l.curve.is_empty())
                .filter_map(|l| match &l.target {
                    Target::Effect { effect, param } if *effect == e.id => Some((s.index(param)?, Arc::new(l.curve.clone()))),
                    _ => None,
                })
                .collect(),
        })
    }

    /// Builds the mixer for a project. With `fresh`, nothing is expected from
    /// the graph before; otherwise it has to be passed to [`Graph::adopt`].
    pub fn build(&mut self, p: &Project, pool: &mut Pool, fresh: bool) -> (Graph, Vec<Missing>) {
        let rate = pool.rate;
        let (ratef, step) = (rate as f32, FLICKS / rate as i64);
        let mut missing: Vec<Missing> = vec![];
        let order = order(p);
        let place: HashMap<Id, usize> = order.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        let heard = heard(p);
        let mut nodes: Vec<Node> = Vec::with_capacity(order.len());
        let mut running = HashMap::new();
        for (i, id) in order.iter().enumerate() {
            let Some(t) = p.track(*id) else { continue };
            let mut clips = vec![];
            for (n, gate) in resolve(t, p.auto_crossfade).into_iter().enumerate() {
                let c = &t.clips[n];
                let Some(m) = p.media.get(&c.media) else { continue };
                let v = Variant::of(c);
                let (src, prepared) = match (pool.variant(&m.path, v), pool.get(&m.path)) {
                    (Some(s), _) => (s, true),
                    // Until the clean version is ready, play a rougher one.
                    (None, Some(s)) => (s.clone(), false),
                    (None, None) => {
                        let m = Missing(m.path.clone());
                        if !missing.contains(&m) {
                            missing.push(m);
                        }
                        continue;
                    }
                };
                let units: Vec<Unit> = c.effects.iter().filter_map(|e| self.unit(pool, e, &[], ratef, &place, i, fresh)).collect();
                let latency: usize = units.iter().map(|u| u.latency).sum();
                let tail: f32 = c.effects.iter().filter(|e| e.on).map(|e| tail(e, ratef)).sum();
                let offset = c.offset.secs() * rate as f64;
                let (start, end) = (c.start.samples(rate), c.end().samples(rate));
                let touching = |t: Time| {
                    p.track(*id).is_some_and(|tr| {
                        tr.clips.iter().any(|o| o.id != c.id && !o.mute && (o.end() - t).abs().min((o.start - t).abs()) < Time(step * 2))
                    })
                };
                let len = src.pcm.len();
                let sample = |i: f64| {
                    let i = (i as usize).min(len.saturating_sub(1));
                    src.pcm.l.get(i).map_or(0.0, |v| v.abs()).max(src.pcm.right().get(i).map_or(0.0, |v| v.abs()))
                };
                let offset = if prepared { offset / v.speed() } else { offset };
                let jump_in = gate.fade_in == Time::ZERO && sample(offset) > 0.004 && !touching(c.start);
                let jump_out = gate.fade_out == Time::ZERO && sample(offset + (end - start) as f64 - 1.0) > 0.004 && !touching(c.end());
                clips.push(ClipNode {
                    start,
                    end,
                    offset,
                    speed: if prepared { 1.0 } else { v.speed() },
                    reverse: !prepared && c.reverse,
                    gain: Smooth::new(db_to_gain(c.gain_db)),
                    pan: balance(c.pan),
                    soft_in: if jump_in { (ratef * 0.0005) as i64 } else { 0 },
                    soft_out: if jump_out { (ratef * 0.003) as i64 } else { 0 },
                    units,
                    latency: latency as i64,
                    tail: (tail * ratef) as i64 + latency as i64,
                    clip: c.clone(),
                    gate,
                    src,
                });
            }
            let units: Vec<Unit> = t.effects.iter().filter_map(|e| self.unit(pool, e, &t.lanes, ratef, &place, i, fresh)).collect();
            running.extend(units.iter().chain(clips.iter().flat_map(|c| &c.units)).map(|u| ((u.id, u.kind, u.tag), u.latency)));

            // Everything that flows into this one, lined up with the slowest.
            let mut inputs: Vec<(usize, f32, bool, i64)> = vec![];
            for (from, id) in order.iter().enumerate().take(i) {
                let Some(o) = p.track(*id) else { continue };
                if o.id != MASTER && o.output == t.id {
                    inputs.push((from, 1.0, false, nodes[from].out_lat));
                }
                for s in o.sends.iter().filter(|s| s.bus == t.id) {
                    inputs.push((from, db_to_gain(s.gain_db), s.pre, nodes[from].out_lat));
                }
            }
            let in_lat = inputs.iter().map(|x| x.3).max().unwrap_or(0);
            let inputs = inputs
                .into_iter()
                .map(|(from, g, pre, lat)| {
                    let delay = (in_lat - lat) as usize;
                    Edge { from, gain: Smooth::new(g), pre, line: [Line::new(delay + 1), Line::new(delay + 1)], delay }
                })
                .collect();
            let lane = |target: Target| t.lane(&target).filter(|l| l.on && !l.curve.is_empty()).map(|l| Arc::new(l.curve.clone()));
            nodes.push(Node {
                id: t.id,
                in_lat,
                out_lat: in_lat + units.iter().map(|u| u.latency as i64).sum::<i64>(),
                clips,
                inputs,
                units,
                volume: lane(Target::Volume),
                pan_lane: lane(Target::Pan),
                gain: Smooth::new(db_to_gain(t.gain_db)),
                open: Smooth::new(if heard(t) { 1.0 } else { 0.0 }),
                pan: Smooth::new(t.pan),
                width: Smooth::new(t.width),
                flip: t.flip,
                meter: self.meter(t.id),
                pre: [[0.0; BLOCK]; 2],
                post: [[0.0; BLOCK]; 2],
            });
        }
        self.running = running;
        let mut g = Graph {
            rate,
            step,
            bpm: p.tempo.bpm as f32,
            nodes,
            k: smooth_k(6.0, ratef),
            scratch: [[0.0; BLOCK]; 2],
            length: p.end().samples(rate),
        };
        if fresh {
            g.reset();
        }
        (g, missing)
    }
}

fn tail(e: &Effect, rate: f32) -> f32 {
    let Some(s) = spec(&e.kind) else { return 0.0 };
    if s.kind.starts_with("clap:") {
        return 3.0;
    }
    if s.kind == "convolve" {
        // Long enough for the largest space; silence is cut off afterwards.
        return 7.0;
    }
    let mut fx = s.make(rate);
    for (i, p) in s.params.iter().enumerate() {
        fx.set(i, e.params.get(p.id).map_or(p.default, |v| p.clamp(*v)));
    }
    fx.tail()
}

/// Seconds the mix may ring on after its last sound.
pub(crate) fn mix_tail(p: &Project) -> f32 {
    let rack = |l: &[Effect]| l.iter().filter(|e| e.on).map(|e| tail(e, 48000.0)).sum::<f32>();
    let tracks =
        p.tracks.iter().map(|t| rack(&t.effects) + t.clips.iter().map(|c| rack(&c.effects)).fold(0.0, f32::max)).fold(0.0, f32::max);
    (tracks + rack(&p.master.effects)).min(30.0)
}

/// Tracks in an order in which each comes after everything that feeds it. The
/// master is last.
fn order(p: &Project) -> Vec<Id> {
    fn visit(p: &Project, id: Id, out: &mut Vec<Id>, open: &mut Vec<Id>) {
        if out.contains(&id) || open.contains(&id) {
            return;
        }
        open.push(id);
        for t in &p.tracks {
            if t.output == id && t.id != id || t.sends.iter().any(|s| s.bus == id) {
                visit(p, t.id, out, open);
            }
        }
        // A track that drives an effect here must also be ready first.
        for e in p.track(id).map(|t| &t.effects[..]).unwrap_or_default() {
            if let Some(s) = e.side.filter(|s| *s != MASTER && p.track(*s).is_some()) {
                visit(p, s, out, open);
            }
        }
        open.pop();
        out.push(id);
    }
    let mut out = vec![];
    for t in &p.tracks {
        visit(p, t.id, &mut out, &mut vec![MASTER]);
    }
    out.push(MASTER);
    out
}

/// Decides which tracks can be heard, given mute and solo.
fn heard(p: &Project) -> impl Fn(&Track) -> bool + use<> {
    let solo: Vec<Id> = p.tracks.iter().filter(|t| t.solo).map(|t| t.id).collect();
    let mut open: HashSet<Id> = HashSet::new();
    for t in &p.tracks {
        if solo.is_empty() || t.solo || t.solo_safe {
            open.insert(t.id);
        }
    }
    if !solo.is_empty() {
        for t in &p.tracks {
            // Feeding a soloed bus, or being fed by a soloed track, keeps it open.
            if solo.iter().any(|s| *s != t.id && (p.would_loop(*s, t.id) || p.would_loop(t.id, *s))) {
                open.insert(t.id);
            }
        }
    }
    let muted: HashSet<Id> = p.tracks.iter().filter(|t| t.mute).map(|t| t.id).collect();
    move |t| (t.id == MASTER && !t.mute) || (open.contains(&t.id) && !muted.contains(&t.id))
}
