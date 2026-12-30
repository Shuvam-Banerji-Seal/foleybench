//! Snapping: which nearby point a dragged edge should stick to.

use crate::{Id, Project, Time};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Playhead,
    Marker,
    ClipEdge,
    Transient,
    Beat,
    Frame,
    Start,
}

impl Target {
    pub fn name(self) -> &'static str {
        match self {
            Target::Playhead => "playhead",
            Target::Marker => "marker",
            Target::ClipEdge => "clip edge",
            Target::Transient => "hit",
            Target::Beat => "beat",
            Target::Frame => "frame",
            Target::Start => "start",
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// How far to move so that the point lands on the target.
    pub shift: Time,
    pub at: Time,
    pub target: Target,
}

/// Everything in the project worth sticking to, except the clips being moved.
pub fn targets(p: &Project, playhead: Time, moving: &[Id]) -> Vec<(Time, Target)> {
    let mut out = vec![(Time::ZERO, Target::Start), (playhead, Target::Playhead)];
    out.extend(p.markers.iter().map(|m| (m.t, Target::Marker)));
    out.extend(p.regions.iter().flat_map(|r| [(r.start, Target::Marker), (r.end, Target::Marker)]));
    for c in p.tracks.iter().flat_map(|t| &t.clips).filter(|c| !moving.contains(&c.id)) {
        out.push((c.start, Target::ClipEdge));
        out.push((c.end(), Target::ClipEdge));
    }
    out
}

/// The nearest target within `reach` of any of the points.
pub fn snap(points: &[Time], targets: &[(Time, Target)], reach: Time) -> Option<Hit> {
    let mut best: Option<Hit> = None;
    for &(at, target) in targets {
        for &p in points {
            let shift = at - p;
            if shift.abs() <= reach && best.is_none_or(|b| shift.abs() < b.shift.abs()) {
                best = Some(Hit { shift, at, target });
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_target_in_reach_wins() {
        let t = |s| Time::from_secs(s);
        let list = [(t(1.0), Target::Marker), (t(1.2), Target::Playhead)];
        let hit = snap(&[t(1.13)], &list, t(0.1)).unwrap();
        assert_eq!((hit.at, hit.target), (t(1.2), Target::Playhead));
        assert!(snap(&[t(2.0)], &list, t(0.1)).is_none());
        // Either end of a clip may snap.
        assert_eq!(snap(&[t(0.0), t(0.97)], &list, t(0.05)).unwrap().shift, t(1.0) - t(0.97));
    }
}
