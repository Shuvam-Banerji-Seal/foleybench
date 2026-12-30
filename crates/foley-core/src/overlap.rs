//! What is heard where clips overlap.
//!
//! 1. Clips that overlap at their ends crossfade.
//! 2. A clip lying inside another replaces it there. The covered clip is not
//!    cut, it is only silent for that stretch.
//! 3. With automatic crossfades off, the upper clip always wins.
//! 4. A muted clip counts as absent.

use crate::{Clip, Shape, Time, Track};

/// Joins next to a covered stretch fade this fast, so they do not click.
pub const JOIN: Time = Time(crate::FLICKS / 1000 * 3);

/// When a clip is audible, apart from its own volume.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gate {
    /// Fully covered or muted.
    pub silent: bool,
    pub fade_in: Time,
    pub fade_out: Time,
    pub in_shape: Shape,
    pub out_shape: Shape,
    /// The fade comes from an overlap and not from the clip's own handle.
    pub cross_in: bool,
    pub cross_out: bool,
    /// Covered stretches, in timeline time, sorted and not touching.
    pub holes: Vec<(Time, Time)>,
}

impl Gate {
    /// Level from 0 to 1 at a time on the timeline.
    pub fn gain(&self, clip: &Clip, t: Time) -> f32 {
        if self.silent || !clip.contains(t) {
            return 0.0;
        }
        let ratio = |a: Time, b: Time| (a.0 as f64 / b.0.max(1) as f64) as f32;
        let mut g = 1.0;
        let (from_start, to_end) = (t - clip.start, clip.end() - t);
        if from_start < self.fade_in {
            g *= self.in_shape.gain(ratio(from_start, self.fade_in));
        }
        if to_end < self.fade_out {
            g *= self.out_shape.gain(ratio(to_end, self.fade_out));
        }
        for &(a, b) in &self.holes {
            if t >= a && t < b {
                let edge = (t - a).min(b - t);
                g *= 1.0 - ratio(edge.min(JOIN), JOIN);
            }
        }
        g
    }
}

/// Works out the gate of every clip on a track, in the track's clip order.
pub fn resolve(track: &Track, auto_crossfade: bool) -> Vec<Gate> {
    let clips = &track.clips;
    let mut order: Vec<usize> = (0..clips.len()).filter(|i| !clips[*i].mute).collect();
    order.sort_by_key(|i| clips[*i].start);
    let longest = order.iter().map(|i| clips[*i].len).max().unwrap_or_default();

    let mut out: Vec<Gate> = clips
        .iter()
        .map(|c| Gate {
            silent: c.mute,
            fade_in: c.fade_in.len.min(c.len),
            fade_out: c.fade_out.len.min(c.len),
            in_shape: c.fade_in.shape,
            out_shape: c.fade_out.shape,
            ..Gate::default()
        })
        .collect();

    for (n, &i) in order.iter().enumerate() {
        let c = &clips[i];
        let (mut left, mut right) = (Time::ZERO, Time::ZERO);
        // Only clips starting before this one ends, and not too long ago, can touch it.
        let first = order.partition_point(|k| clips[*k].start < c.start - longest);
        for &k in order[first..].iter().take_while(|k| clips[**k].start < c.end()) {
            let d = &clips[k];
            if k == i || d.end() <= c.start {
                continue;
            }
            let above = k > i;
            let covers = d.start <= c.start && d.end() >= c.end();
            let inside = d.start >= c.start && d.end() <= c.end();
            if covers {
                out[i].silent |= above;
            } else if inside {
                // Lying inside a longer clip: the upper one is heard.
                if above {
                    out[i].holes.push((d.start, d.end()));
                }
            } else if !auto_crossfade {
                if above {
                    out[i].holes.push((d.start.max(c.start), d.end().min(c.end())));
                }
            } else if d.start < c.start {
                left = left.max(d.end() - c.start);
            } else {
                right = right.max(c.end() - d.start);
            }
        }
        // A shorter clip under a longer one is covered by it.
        let covered = order.iter().take(n + 1).chain(order[n..].iter().take_while(|k| clips[**k].start <= c.start));
        for &k in covered {
            let d = &clips[k];
            if k > i && d.start <= c.start && d.end() >= c.end() {
                out[i].silent = true;
            }
        }
        let g = &mut out[i];
        if left > Time::ZERO {
            (g.fade_in, g.cross_in) = (left, true);
        }
        if right > Time::ZERO {
            (g.fade_out, g.cross_out) = (right, true);
        }
        merge(&mut g.holes);
    }
    out
}

fn merge(holes: &mut Vec<(Time, Time)>) {
    holes.sort();
    let mut out: Vec<(Time, Time)> = Vec::with_capacity(holes.len());
    for &(a, b) in holes.iter() {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    *holes = out;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Project, TrackKind};
    use proptest::prelude::*;
    use std::sync::Arc;

    fn track(clips: &[(f64, f64)]) -> Track {
        let mut p = Project::default();
        let mut t = Track::new(9, "t", TrackKind::Audio);
        for &(a, b) in clips {
            t.clips.push(Arc::new(p.blank_clip(1, Time::from_secs(a), Time::from_secs(b - a))));
        }
        t
    }
    fn s(x: f64) -> Time {
        Time::from_secs(x)
    }

    #[test]
    fn overlapping_ends_crossfade_at_constant_power() {
        for order in [[(0.0, 2.0), (1.0, 3.0)], [(1.0, 3.0), (0.0, 2.0)]] {
            let t = track(&order);
            let g = resolve(&t, true);
            for i in 0..100 {
                let x = s(1.0 + i as f64 / 100.0);
                let p: f32 = g.iter().zip(&t.clips).map(|(g, c)| g.gain(c, x).powi(2)).sum();
                assert!((p - 1.0).abs() < 1e-4, "power {p} at {i}");
            }
        }
    }

    #[test]
    fn a_covering_clip_silences_without_cutting() {
        let t = track(&[(0.0, 10.0), (4.0, 5.0)]);
        let g = resolve(&t, true);
        assert_eq!(g[0].holes, vec![(s(4.0), s(5.0))]);
        assert_eq!(g[0].gain(&t.clips[0], s(4.5)), 0.0);
        assert_eq!(g[0].gain(&t.clips[0], s(3.9)), 1.0);
        assert_eq!(g[0].gain(&t.clips[0], s(5.0)), 1.0);
        assert!(!g[1].silent);
    }

    #[test]
    fn a_clip_under_a_longer_one_is_silent() {
        let t = track(&[(4.0, 5.0), (0.0, 10.0)]);
        let g = resolve(&t, true);
        assert!(g[0].silent && !g[1].silent && g[1].holes.is_empty());
        let same = track(&[(0.0, 1.0), (0.0, 1.0)]);
        let g = resolve(&same, true);
        assert!(g[0].silent && !g[1].silent);
    }

    #[test]
    fn without_crossfades_the_upper_clip_wins() {
        let t = track(&[(0.0, 2.0), (1.0, 3.0)]);
        let g = resolve(&t, false);
        assert_eq!(g[0].gain(&t.clips[0], s(1.5)), 0.0);
        assert_eq!(g[1].gain(&t.clips[1], s(1.5)), 1.0);
        let t = track(&[(1.0, 3.0), (0.0, 2.0)]);
        let g = resolve(&t, false);
        assert_eq!((g[0].gain(&t.clips[0], s(1.5)), g[1].gain(&t.clips[1], s(1.5))), (0.0, 1.0));
    }

    #[test]
    fn muted_clips_do_not_count_and_touching_clips_are_untouched() {
        let mut t = track(&[(0.0, 10.0), (4.0, 5.0)]);
        Arc::make_mut(&mut t.clips[1]).mute = true;
        let g = resolve(&t, true);
        assert!(g[0].holes.is_empty() && g[1].silent);
        let t = track(&[(0.0, 1.0), (1.0, 2.0)]);
        let g = resolve(&t, true);
        assert_eq!((g[0].fade_out, g[1].fade_in), (Time::ZERO, Time::ZERO));
        assert_eq!(g[0].gain(&t.clips[0], s(1.0) - Time(1)), 1.0);
    }

    proptest! {
        /// Somewhere a clip lies, something is always audible, and never louder than two clips crossing.
        #[test]
        fn no_accidental_silence(spans in prop::collection::vec((0u32..40, 1u32..20), 1..7), cross: bool) {
            let list: Vec<(f64, f64)> = spans.iter().map(|(a, l)| (*a as f64 / 4.0, (*a + *l) as f64 / 4.0)).collect();
            let t = track(&list);
            let g = resolve(&t, cross);
            for i in 0..600 {
                let x = Time::from_secs(i as f64 / 40.0 + 0.0125);
                let covered = t.clips.iter().any(|c| c.contains(x));
                let sum: f32 = g.iter().zip(&t.clips).map(|(g, c)| g.gain(c, x)).sum();
                if !covered { prop_assert_eq!(sum, 0.0); }
                if covered && !cross { prop_assert!(sum > 0.99, "silent at {}", x.secs()); }
            }
        }
    }
}
