//! Every change a user can make to a project.
//!
//! These functions work on a plain [`Project`]. Undo is handled around them by
//! [`crate::History`].

use crate::{Clip, Effect, Fade, Id, MASTER, Marker, Media, Pin, Project, Region, Time, Track, TrackKind, curve::Curve};
use std::sync::Arc;

/// No clip gets shorter than this.
pub const SHORTEST: Time = Time(crate::FLICKS / 1000);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EditError {
    #[error("That would feed the bus back into itself")]
    Loop,
    #[error("There is no such track")]
    NoTrack,
}

impl Project {
    // ---- Tracks -----------------------------------------------------------

    /// Adds a track above any that are pinned to the bottom.
    pub fn add_track(&mut self, name: &str, kind: TrackKind) -> Id {
        let id = self.new_id();
        let at = self.tracks.iter().position(|t| t.pin == Pin::Bottom).unwrap_or(self.tracks.len());
        self.tracks.insert(at, Arc::new(Track::new(id, name, kind)));
        id
    }

    /// A name like "Track 3" that is not used yet.
    pub fn free_name(&self, stem: &str) -> String {
        (1..).map(|n| format!("{stem} {n}")).find(|n| !self.tracks.iter().any(|t| t.name == *n)).unwrap_or_default()
    }

    pub fn remove_track(&mut self, id: Id) {
        self.tracks.retain(|t| t.id != id);
        for t in &mut self.tracks {
            if t.output == id || t.sends.iter().any(|s| s.bus == id) {
                let t = Arc::make_mut(t);
                t.sends.retain(|s| s.bus != id);
                if t.output == id {
                    t.output = MASTER;
                }
            }
        }
    }

    pub fn duplicate_track(&mut self, id: Id) -> Option<Id> {
        let at = self.track_index(id)?;
        let mut t = (*self.tracks[at]).clone();
        t.id = self.new_id();
        t.name = format!("{} copy", t.name);
        for c in &mut t.clips {
            let new = self.copy_clip(c);
            *c = Arc::new(new);
        }
        let old: Vec<Id> = t.effects.iter().map(|e| e.id).collect();
        t.effects = self.copy_effects(&t.effects);
        for lane in &mut t.lanes {
            if let crate::Target::Effect { effect, .. } = &mut lane.target
                && let Some(i) = old.iter().position(|o| o == effect)
            {
                *effect = t.effects[i].id;
            }
        }
        let new = t.id;
        self.tracks.insert(at + 1, Arc::new(t));
        Some(new)
    }

    pub fn move_track(&mut self, id: Id, to: usize) {
        if let Some(at) = self.track_index(id) {
            let t = self.tracks.remove(at);
            self.tracks.insert(to.min(self.tracks.len()), t);
            self.sort_pins();
        }
    }

    pub fn set_pin(&mut self, id: Id, pin: Pin) {
        if let Some(t) = self.track_mut(id) {
            t.pin = pin;
        }
        self.sort_pins();
    }

    fn sort_pins(&mut self) {
        self.tracks.sort_by_key(|t| match t.pin {
            Pin::Top => 0,
            Pin::None => 1,
            Pin::Bottom => 2,
        });
    }

    pub fn set_output(&mut self, track: Id, bus: Id) -> Result<(), EditError> {
        if self.would_loop(track, bus) {
            return Err(EditError::Loop);
        }
        self.track_mut(track).ok_or(EditError::NoTrack)?.output = bus;
        Ok(())
    }

    pub fn add_send(&mut self, track: Id, bus: Id) -> Result<(), EditError> {
        if self.would_loop(track, bus) {
            return Err(EditError::Loop);
        }
        let t = self.track_mut(track).ok_or(EditError::NoTrack)?;
        if !t.sends.iter().any(|s| s.bus == bus) {
            t.sends.push(crate::Send { bus, gain_db: -12.0, pre: false });
        }
        Ok(())
    }

    // ---- Adding clips -----------------------------------------------------

    pub fn add_media(&mut self, media: Media) -> Id {
        if let Some((id, _)) = self.media.iter().find(|(_, m)| m.path == media.path) {
            return *id;
        }
        let id = self.new_id();
        self.media.insert(id, Arc::new(media));
        id
    }

    pub fn blank_clip(&mut self, media: Id, start: Time, len: Time) -> Clip {
        Clip {
            id: self.new_id(),
            media,
            name: self.media.get(&media).map(|m| m.name.clone()).unwrap_or_default(),
            start: start.max(Time::ZERO),
            len: len.max(SHORTEST),
            offset: Time::ZERO,
            speed: 1.0,
            pitch: 0.0,
            keep_pitch: false,
            gain_db: 0.0,
            pan: 0.0,
            volume: Curve::default(),
            fade_in: Fade::default(),
            fade_out: Fade::default(),
            mute: false,
            reverse: false,
            looped: false,
            effects: vec![],
            group: None,
            color: None,
        }
    }

    /// Puts a whole source on a track.
    pub fn place(&mut self, track: Id, media: Id, start: Time) -> Option<Id> {
        let len = self.media.get(&media)?.len;
        let clip = self.blank_clip(media, start, len);
        let id = clip.id;
        self.track_mut(track)?.clips.push(Arc::new(clip));
        Some(id)
    }

    /// Puts sources one after another.
    pub fn place_all(&mut self, track: Id, media: &[Id], mut start: Time) -> Vec<Id> {
        let mut out = vec![];
        for m in media {
            if let Some(id) = self.place(track, *m, start) {
                start = self.clip(id).map_or(start, |c| c.end());
                out.push(id);
            }
        }
        out
    }

    fn copy_effects(&mut self, list: &[Effect]) -> Vec<Effect> {
        list.iter().map(|e| Effect { id: self.new_id(), ..e.clone() }).collect()
    }

    fn copy_clip(&mut self, c: &Clip) -> Clip {
        let effects = self.copy_effects(&c.effects);
        Clip { id: self.new_id(), effects, ..c.clone() }
    }

    // ---- Selection helpers ------------------------------------------------

    /// The clips, plus everything grouped with them.
    pub fn with_groups(&self, ids: &[Id]) -> Vec<Id> {
        let groups: Vec<Id> = ids.iter().filter_map(|i| self.clip(*i)?.group).collect();
        self.clips().filter(|(_, c)| ids.contains(&c.id) || c.group.is_some_and(|g| groups.contains(&g))).map(|(_, c)| c.id).collect()
    }

    /// Runs a change on each clip.
    pub fn each_clip(&mut self, ids: &[Id], mut f: impl FnMut(&mut Clip)) {
        for id in ids {
            if let Some(c) = self.clip_mut(*id) {
                f(c);
            }
        }
    }

    /// First start and last end of some clips.
    pub fn span(&self, ids: &[Id]) -> Option<(Time, Time)> {
        let clips = ids.iter().filter_map(|i| self.clip(*i));
        clips.map(|c| (c.start, c.end())).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    // ---- Moving -----------------------------------------------------------

    /// Moves clips in time and by a number of tracks. The whole set stops
    /// together at the start of the timeline and at the first and last track.
    pub fn move_clips(&mut self, ids: &[Id], dt: Time, rows: i32) {
        let Some((first, _)) = self.span(ids) else { return };
        let dt = dt.max(-first);
        let audio: Vec<Id> = self.tracks.iter().filter(|t| t.kind == TrackKind::Audio).map(|t| t.id).collect();
        let row = |p: &Project, id: Id| p.find(id).and_then(|(t, _)| audio.iter().position(|a| *a == p.tracks[t].id));
        let at: Vec<usize> = ids.iter().filter_map(|i| row(self, *i)).collect();
        let (Some(lo), Some(hi)) = (at.iter().min(), at.iter().max()) else { return };
        let rows = rows.clamp(-(*lo as i32), (audio.len() - 1 - hi) as i32);
        for id in ids {
            let Some((t, c)) = self.find(*id) else { continue };
            let Some(from) = row(self, *id) else { continue };
            // Moving lifts a clip above its neighbours, as in any stack.
            let mut clip = Arc::make_mut(&mut self.tracks[t]).clips.remove(c);
            Arc::make_mut(&mut clip).start += dt;
            let to = audio[(from as i32 + rows) as usize];
            if let Some(track) = self.track_mut(to) {
                track.clips.push(clip);
            }
        }
    }

    pub fn delete(&mut self, ids: &[Id]) {
        for t in &mut self.tracks {
            if t.clips.iter().any(|c| ids.contains(&c.id)) {
                Arc::make_mut(t).clips.retain(|c| !ids.contains(&c.id));
            }
        }
    }

    /// Copies clips to a new time. Returns the copies.
    pub fn duplicate(&mut self, ids: &[Id], dt: Time) -> Vec<Id> {
        let mut out = vec![];
        let mut groups: Vec<(Id, Id)> = vec![];
        for id in ids {
            let Some((t, c)) = self.find(*id) else { continue };
            let source = self.tracks[t].clips[c].clone();
            let mut new = self.copy_clip(&source);
            new.start = (new.start + dt).max(Time::ZERO);
            if let Some(g) = new.group {
                let known = groups.iter().find(|x| x.0 == g).map(|x| x.1);
                new.group = Some(known.unwrap_or_else(|| {
                    let n = self.new_id();
                    groups.push((g, n));
                    n
                }));
            }
            out.push(new.id);
            Arc::make_mut(&mut self.tracks[t]).clips.push(Arc::new(new));
        }
        out
    }

    /// Adds clips from a clipboard. The first starts at `at`; tracks are kept
    /// relative to `track`.
    pub fn paste(&mut self, clips: &[(usize, Clip)], track: Id, at: Time) -> Vec<Id> {
        let audio: Vec<Id> = self.tracks.iter().filter(|t| t.kind == TrackKind::Audio).map(|t| t.id).collect();
        let base = audio.iter().position(|t| *t == track).unwrap_or(0);
        let (Some(first), Some(top)) = (clips.iter().map(|c| c.1.start).min(), clips.iter().map(|c| c.0).min()) else {
            return vec![];
        };
        let mut out = vec![];
        for (row, c) in clips {
            let Some(to) = audio.get((base + row - top).min(audio.len().saturating_sub(1))) else { continue };
            let mut new = self.copy_clip(c);
            new.start = at + (c.start - first);
            new.group = None;
            out.push(new.id);
            if let Some(t) = self.track_mut(*to) {
                t.clips.push(Arc::new(new));
            }
        }
        out
    }

    // ---- Trimming ---------------------------------------------------------

    /// How far the start may move: back to the source's beginning, and forward
    /// to the shortest clip.
    fn start_room(&self, c: &Clip) -> (Time, Time) {
        let back = if c.looped { c.start } else { c.offset.scale(1.0 / c.speed).min(c.start) };
        (-back.max(Time::ZERO), (c.len - SHORTEST).max(Time::ZERO))
    }
    fn end_room(&self, c: &Clip) -> (Time, Time) {
        let more = match self.source_len(c) {
            Some(src) => ((src - c.offset).scale(1.0 / c.speed) - c.len).max(Time::ZERO),
            None => Time::MAX,
        };
        (-(c.len - SHORTEST).max(Time::ZERO), more)
    }

    fn shift_start(c: &mut Clip, dt: Time) {
        c.start += dt;
        c.len -= dt;
        c.offset += dt.scale(c.speed);
        // Rounding can end a hair before the source begins, and a loop may ask for more.
        c.offset = c.offset.max(Time::ZERO);
        // The line belongs to the sound, so it stays where it was.
        c.volume.shift(-dt);
        fit_fades(c);
    }

    pub fn trim_start(&mut self, ids: &[Id], dt: Time) {
        for id in ids {
            let Some(c) = self.clip(*id) else { continue };
            let (lo, hi) = self.start_room(c);
            let d = dt.clamp(lo, hi);
            if let Some(c) = self.clip_mut(*id) {
                Self::shift_start(c, d);
            }
        }
    }

    pub fn trim_end(&mut self, ids: &[Id], dt: Time) {
        for id in ids {
            let Some(c) = self.clip(*id) else { continue };
            let (lo, hi) = self.end_room(c);
            let d = dt.clamp(lo, hi);
            if let Some(c) = self.clip_mut(*id) {
                c.len += d;
                fit_fades(c);
            }
        }
    }

    /// Trims an edge and moves everything after it, so no gap appears.
    pub fn ripple_trim(&mut self, id: Id, at_start: bool, dt: Time) {
        let Some((t, _)) = self.find(id) else { return };
        let Some(c) = self.clip(id).cloned() else { return };
        let (lo, hi) = if at_start { self.start_room(&c) } else { self.end_room(&c) };
        // Nothing to the left moves, so the start edge is not held by time zero.
        let lo = if at_start && !c.looped { -c.offset.scale(1.0 / c.speed) } else { lo };
        let d = dt.clamp(lo, hi);
        let track = self.tracks[t].id;
        let old_end = c.end();
        if let Some(c) = self.clip_mut(id) {
            if at_start {
                Self::shift_start(c, d);
                c.start -= d;
            } else {
                c.len += d;
                fit_fades(c);
            }
        }
        self.push_after(track, old_end, if at_start { -d } else { d }, &[id]);
    }

    /// Moves the join between two clips. Their total length stays the same.
    pub fn roll(&mut self, left: Id, right: Id, dt: Time) {
        let (Some(l), Some(r)) = (self.clip(left), self.clip(right)) else { return };
        let (a, b) = (self.end_room(l), self.start_room(r));
        let d = dt.clamp(a.0.max(b.0), a.1.min(b.1).max(a.0.max(b.0)));
        self.trim_end(&[left], d);
        self.trim_start(&[right], d);
    }

    /// Changes which part of the source is heard, without moving the clip.
    pub fn slip(&mut self, ids: &[Id], dt: Time) {
        for id in ids {
            let Some(c) = self.clip(*id) else { continue };
            let d = dt.scale(c.speed);
            let new = match self.source_len(c) {
                Some(src) => (c.offset - d).clamp(Time::ZERO, (src - c.len.scale(c.speed)).max(Time::ZERO)),
                None => {
                    let src = self.media.get(&c.media).map_or(Time(1), |m| m.len.max(Time(1)));
                    Time((c.offset - d).0.rem_euclid(src.0))
                }
            };
            if let Some(c) = self.clip_mut(*id) {
                c.offset = new;
            }
        }
    }

    /// Moves a clip between its neighbours, which give and take the space.
    pub fn slide(&mut self, id: Id, dt: Time) {
        let Some((t, _)) = self.find(id) else { return };
        let Some(c) = self.clip(id) else { return };
        let touching = |a: Time, b: Time| (a - b).abs() <= Time(2);
        let clips = &self.tracks[t].clips;
        let left = clips.iter().find(|o| o.id != id && touching(o.end(), c.start)).map(|o| o.id);
        let right = clips.iter().find(|o| o.id != id && touching(o.start, c.end())).map(|o| o.id);
        let (mut lo, mut hi) = (-c.start, Time::MAX);
        if let Some(l) = left.and_then(|l| self.clip(l)) {
            let r = self.end_room(l);
            (lo, hi) = (lo.max(r.0), hi.min(r.1));
        }
        if let Some(r) = right.and_then(|r| self.clip(r)) {
            let r = self.start_room(r);
            (lo, hi) = (lo.max(r.0), hi.min(r.1));
        }
        let d = dt.clamp(lo, hi.max(lo));
        if let Some(c) = self.clip_mut(id) {
            c.start += d;
        }
        if let Some(l) = left {
            self.trim_end(&[l], d);
        }
        if let Some(r) = right {
            self.trim_start(&[r], d);
        }
    }

    /// Changes speed so the clip gets a new length but keeps the same content.
    pub fn stretch(&mut self, id: Id, len: Time, from_start: bool) {
        if let Some(c) = self.clip_mut(id) {
            let end = c.end();
            let new = (c.speed * c.len.0 as f64 / len.max(SHORTEST).0 as f64).clamp(0.05, 20.0);
            let factor = c.speed / new;
            c.speed = new;
            c.len = c.len.scale(factor).max(SHORTEST);
            c.volume.scale_time(factor);
            c.fade_in.len = c.fade_in.len.scale(factor);
            c.fade_out.len = c.fade_out.len.scale(factor);
            if from_start {
                c.start = (end - c.len).max(Time::ZERO);
            }
        }
    }

    pub fn set_speed(&mut self, id: Id, speed: f64) {
        if let Some(c) = self.clip(id) {
            let len = c.len.scale(c.speed / speed.clamp(0.05, 20.0));
            self.stretch(id, len, false);
        }
    }

    // ---- Cutting ----------------------------------------------------------

    /// Cuts clips in two at a time. Returns the right halves.
    pub fn split(&mut self, ids: &[Id], t: Time) -> Vec<Id> {
        let mut out = vec![];
        for id in ids {
            let Some((ti, ci)) = self.find(*id) else { continue };
            let c = self.tracks[ti].clips[ci].clone();
            if t < c.start + SHORTEST || t > c.end() - SHORTEST {
                continue;
            }
            let mut right = self.copy_clip(&c);
            let mut left = (*c).clone();
            let at = t - c.start;
            left.len = at;
            left.fade_out = Fade::default();
            right.start = t;
            right.len = c.len - at;
            right.offset = c.source_at(t);
            right.fade_in = Fade::default();
            if !left.volume.is_empty() {
                right.volume = left.volume.split_off(at);
            }
            fit_fades(&mut left);
            fit_fades(&mut right);
            out.push(right.id);
            let clips = &mut Arc::make_mut(&mut self.tracks[ti]).clips;
            clips[ci] = Arc::new(left);
            clips.insert(ci + 1, Arc::new(right));
        }
        out
    }

    /// Clips under a time, on some tracks or on all of them.
    pub fn clips_at(&self, t: Time, tracks: Option<&[Id]>) -> Vec<Id> {
        self.clips().filter(|(tr, c)| c.contains(t) && tracks.is_none_or(|l| l.contains(&tr.id))).map(|(_, c)| c.id).collect()
    }

    /// Moves every clip on a track that starts at or after `from`, and the same
    /// on sync-locked tracks.
    fn push_after(&mut self, track: Id, from: Time, dt: Time, except: &[Id]) {
        for t in &mut self.tracks {
            if t.id != track && !t.sync_lock {
                continue;
            }
            if t.clips.iter().any(|c| c.start >= from && !except.contains(&c.id)) {
                for c in &mut Arc::make_mut(t).clips {
                    if c.start >= from && !except.contains(&c.id) {
                        let c = Arc::make_mut(c);
                        c.start = (c.start + dt).max(Time::ZERO);
                    }
                }
            }
        }
    }

    /// Deletes clips and closes the space each one took.
    pub fn ripple_delete(&mut self, ids: &[Id]) {
        let mut spans: Vec<(Id, Time, Time)> = vec![];
        for t in &self.tracks {
            let gone: Vec<_> = t.clips.iter().filter(|c| ids.contains(&c.id)).collect();
            for c in gone {
                // Only the part no remaining clip still uses is closed.
                let rest = t.clips.iter().filter(|o| !ids.contains(&o.id));
                let (mut a, mut b) = (c.start, c.end());
                for o in rest {
                    if o.start < b && o.end() > a {
                        if o.start <= a { a = a.max(o.end().min(b)) } else { b = b.min(o.start.max(a)) }
                    }
                }
                if b > a {
                    spans.push((t.id, a, b));
                }
            }
        }
        self.delete(ids);
        spans.sort_by_key(|s| std::cmp::Reverse(s.1));
        let mut last: Option<(Id, Time)> = None;
        for (track, a, b) in spans {
            let b = last.filter(|l| l.0 == track).map_or(b, |l| b.min(l.1));
            if b > a {
                self.push_after(track, b, a - b, &[]);
            }
            last = Some((track, a));
        }
    }

    /// The empty stretch at a time: from the previous clip's end to the next start.
    pub fn gap_at(&self, track: Id, t: Time) -> Option<(Time, Time)> {
        let tr = self.track(track)?;
        if tr.clips.iter().any(|c| c.contains(t)) {
            return None;
        }
        let end = tr.clips.iter().map(|c| c.start).filter(|s| *s > t).min()?;
        let start = tr.clips.iter().map(|c| c.end()).filter(|e| *e <= t).max().unwrap_or_default();
        Some((start, end))
    }

    pub fn close_gap(&mut self, track: Id, t: Time) {
        if let Some((a, b)) = self.gap_at(track, t) {
            self.push_after(track, b, a - b, &[]);
        }
    }

    pub fn close_all_gaps(&mut self, track: Id) {
        let Some(t) = self.track_mut(track) else { return };
        let mut order: Vec<usize> = (0..t.clips.len()).collect();
        order.sort_by_key(|i| t.clips[*i].start);
        let mut end = Time::ZERO;
        let mut shift = Time::ZERO;
        for i in order {
            let start = t.clips[i].start - shift;
            if start > end {
                shift += start - end;
            }
            let c = Arc::make_mut(&mut t.clips[i]);
            c.start -= shift;
            end = end.max(c.end());
        }
    }

    /// Opens an empty stretch on every track.
    pub fn insert_space(&mut self, at: Time, len: Time) {
        let ids = self.clips_at(at, None);
        self.split(&ids, at);
        for t in &mut self.tracks {
            for c in &mut Arc::make_mut(t).clips {
                if c.start >= at {
                    Arc::make_mut(c).start += len;
                }
            }
        }
        for m in &mut self.markers {
            if m.t >= at {
                m.t += len;
            }
        }
    }

    // ---- Clip settings ----------------------------------------------------

    pub fn group(&mut self, ids: &[Id]) {
        let g = self.new_id();
        self.each_clip(ids, |c| c.group = Some(g));
    }
    pub fn ungroup(&mut self, ids: &[Id]) {
        let all = self.with_groups(ids);
        self.each_clip(&all, |c| c.group = None);
    }

    pub fn set_fade(&mut self, id: Id, at_start: bool, len: Time) {
        if let Some(c) = self.clip_mut(id) {
            let other = if at_start { c.fade_out.len } else { c.fade_in.len };
            let len = len.clamp(Time::ZERO, (c.len - other).max(Time::ZERO));
            if at_start { c.fade_in.len = len } else { c.fade_out.len = len }
        }
    }

    /// Reverses clips so the same part of the source is heard, backwards.
    pub fn reverse(&mut self, ids: &[Id]) {
        for id in ids {
            let src = self.clip(*id).and_then(|c| self.media.get(&c.media)).map(|m| m.len);
            if let (Some(src), Some(c)) = (src, self.clip_mut(*id)) {
                c.reverse = !c.reverse;
                if !c.looped {
                    c.offset = (src - c.offset - c.len.scale(c.speed)).max(Time::ZERO);
                }
            }
        }
    }

    /// Makes two clips overlap by `len` around their join, using hidden source
    /// on both sides where there is some.
    pub fn crossfade(&mut self, left: Id, right: Id, len: Time) {
        let half = Time(len.0 / 2);
        self.trim_end(&[left], half);
        let got = match (self.clip(left), self.clip(right)) {
            (Some(l), Some(r)) => l.end() - r.start,
            _ => return,
        };
        self.trim_start(&[right], -(len - got).max(Time::ZERO));
        if let (Some(l), Some(r)) = (self.clip(left), self.clip(right)) {
            let missing = len - (l.end() - r.start);
            if missing > Time(1000) {
                // Not enough hidden sound: move the right clip over instead.
                let id = r.id;
                self.move_clips(&[id], -missing, 0);
            }
        }
    }

    // ---- Markers ----------------------------------------------------------

    pub fn add_marker(&mut self, t: Time, name: &str) -> Id {
        if let Some(m) = self.markers.iter().find(|m| m.t == t) {
            return m.id;
        }
        let id = self.new_id();
        let name = if name.is_empty() { format!("{}", self.markers.len() + 1) } else { name.to_string() };
        self.markers.push(Marker { id, t: t.max(Time::ZERO), name, color: 0 });
        self.markers.sort_by_key(|m| m.t);
        id
    }

    pub fn add_region(&mut self, a: Time, b: Time, name: &str) -> Id {
        let id = self.new_id();
        let name = if name.is_empty() { format!("Region {}", self.regions.len() + 1) } else { name.to_string() };
        self.regions.push(Region { id, start: a.min(b), end: a.max(b), name, color: 0 });
        self.regions.sort_by_key(|r| r.start);
        id
    }

    // ---- Effects ----------------------------------------------------------

    /// The rack of a clip or a track.
    pub fn rack_mut(&mut self, place: Rack) -> Option<&mut Vec<Effect>> {
        match place {
            Rack::Clip(id) => self.clip_mut(id).map(|c| &mut c.effects),
            Rack::Track(id) => self.track_mut(id).map(|t| &mut t.effects),
        }
    }
    pub fn rack(&self, place: Rack) -> Option<&Vec<Effect>> {
        match place {
            Rack::Clip(id) => self.clip(id).map(|c| &c.effects),
            Rack::Track(id) => self.track(id).map(|t| &t.effects),
        }
    }

    pub fn add_effect(&mut self, place: Rack, kind: &str) -> Id {
        let id = self.new_id();
        let e = Effect { id, kind: kind.into(), on: true, mix: 1.0, params: Default::default(), side: None, file: None };
        if let Some(r) = self.rack_mut(place) {
            r.push(e);
        }
        id
    }

    pub fn remove_effect(&mut self, place: Rack, id: Id) {
        if let Some(r) = self.rack_mut(place) {
            r.retain(|e| e.id != id);
        }
        if let Rack::Track(t) = place
            && let Some(t) = self.track_mut(t)
        {
            t.lanes.retain(|l| !matches!(&l.target, crate::Target::Effect { effect, .. } if *effect == id));
        }
    }

    pub fn paste_effects(&mut self, place: Rack, list: &[Effect]) {
        let new = self.copy_effects(list);
        if let Some(r) = self.rack_mut(place) {
            r.extend(new);
        }
    }
}

/// Where a chain of effects lives. The master is `Track(MASTER)`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Rack {
    Clip(Id),
    Track(Id),
}

/// Keeps fades inside a clip that got shorter.
fn fit_fades(c: &mut Clip) {
    c.fade_in.len = c.fade_in.len.min(c.len);
    c.fade_out.len = c.fade_out.len.min(c.len - c.fade_in.len);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::History;
    use proptest::prelude::*;

    fn s(x: f64) -> Time {
        Time::from_secs(x)
    }

    /// Three clips of 2 s in a row on track 1, cut from the middle of 10 s of source.
    fn sample() -> (Project, Id, [Id; 3]) {
        let mut p = Project::default();
        let m = p.add_media(Media {
            path: "/a.wav".into(),
            name: "a".into(),
            len: s(10.0),
            channels: 2,
            rate: 48000,
            hash: String::new(),
            credit: String::new(),
        });
        let t = p.tracks[0].id;
        let ids = [0.0, 2.0, 4.0].map(|x| {
            let mut c = p.blank_clip(m, s(x), s(2.0));
            c.offset = s(4.0);
            let id = c.id;
            p.track_mut(t).unwrap().clips.push(Arc::new(c));
            id
        });
        (p, t, ids)
    }
    fn at(p: &Project, id: Id) -> (f64, f64, f64) {
        let c = p.clip(id).unwrap();
        (c.start.secs(), c.len.secs(), c.offset.secs())
    }

    #[test]
    fn trimming_stops_at_the_source() {
        let (mut p, _, [a, b, _]) = sample();
        p.trim_start(&[b], s(-1.0));
        assert_eq!(at(&p, b), (1.0, 3.0, 3.0));
        p.trim_end(&[a], s(100.0));
        assert_eq!(at(&p, a), (0.0, 6.0, 4.0));
        p.trim_start(&[a], s(-1.0));
        assert_eq!(at(&p, a).0, 0.0);
        p.trim_end(&[a], s(-100.0));
        assert_eq!(p.clip(a).unwrap().len, SHORTEST);
    }

    #[test]
    fn roll_keeps_the_total_and_slip_keeps_the_place() {
        let (mut p, _, [a, b, _]) = sample();
        p.roll(a, b, s(0.5));
        assert_eq!((at(&p, a), at(&p, b)), ((0.0, 2.5, 4.0), (2.5, 1.5, 4.5)));
        p.slip(&[b], s(1.0));
        assert_eq!(at(&p, b), (2.5, 1.5, 3.5));
        p.slip(&[b], s(100.0));
        assert_eq!(at(&p, b), (2.5, 1.5, 0.0));
    }

    #[test]
    fn slide_moves_the_middle_and_nothing_else() {
        let (mut p, _, [a, b, c]) = sample();
        p.slide(b, s(0.5));
        assert_eq!((at(&p, a), at(&p, b), at(&p, c)), ((0.0, 2.5, 4.0), (2.5, 2.0, 4.0), (4.5, 1.5, 4.5)));
    }

    #[test]
    fn ripple_moves_what_follows() {
        let (mut p, _, [a, b, c]) = sample();
        p.ripple_trim(a, false, s(-0.5));
        assert_eq!((at(&p, b).0, at(&p, c).0), (1.5, 3.5));
        p.ripple_trim(b, true, s(0.5));
        assert_eq!((at(&p, b), at(&p, c).0), ((1.5, 1.5, 4.5), 3.0));
        p.ripple_delete(&[a, b]);
        assert_eq!(at(&p, c).0, 0.0);
    }

    #[test]
    fn sync_locked_tracks_follow_a_ripple() {
        let (mut p, _, [a, _, _]) = sample();
        let other = p.tracks[1].id;
        let m = *p.media.keys().next().unwrap();
        let x = p.place(other, m, s(5.0)).unwrap();
        p.ripple_delete(&[a]);
        assert_eq!(at(&p, x).0, 5.0);
        let (mut p, _, [a, _, _]) = sample();
        let other = p.tracks[1].id;
        let x = p.place(other, m, s(5.0)).unwrap();
        p.track_mut(other).unwrap().sync_lock = true;
        p.ripple_delete(&[a]);
        assert_eq!(at(&p, x).0, 3.0);
    }

    #[test]
    fn split_halves_play_what_the_whole_played() {
        let (mut p, _, [a, _, _]) = sample();
        p.clip_mut(a).unwrap().speed = 1.5;
        let before = p.clip(a).unwrap().clone();
        let right = p.split(&[a], s(0.7))[0];
        for i in 0..20 {
            let x = s(i as f64 / 10.0);
            let c = p.clip(if x < s(0.7) { a } else { right }).unwrap();
            assert!((c.source_at(x) - before.source_at(x)).abs() <= Time(2));
        }
        assert!(p.split(&[a], s(0.0)).is_empty());
    }

    #[test]
    fn gaps_can_be_closed() {
        let (mut p, t, [_, b, c]) = sample();
        p.delete(&[b]);
        assert_eq!(p.gap_at(t, s(3.0)), Some((s(2.0), s(4.0))));
        p.close_gap(t, s(3.0));
        assert_eq!(at(&p, c).0, 2.0);
        p.move_clips(&[c], s(7.0), 0);
        p.close_all_gaps(t);
        assert_eq!(at(&p, c).0, 2.0);
    }

    #[test]
    fn stretch_and_reverse_keep_the_content() {
        let (mut p, _, [a, _, _]) = sample();
        p.stretch(a, s(4.0), false);
        let c = p.clip(a).unwrap();
        assert_eq!((c.speed, c.len, c.source_at(c.end())), (0.5, s(4.0), s(6.0)));
        p.set_speed(a, 1.0);
        assert_eq!(p.clip(a).unwrap().len, s(2.0));
        p.reverse(&[a]);
        assert_eq!(at(&p, a).2, 4.0); // 4..6 of 10 s, seen from the other end
        p.reverse(&[a]);
        assert_eq!(at(&p, a).2, 4.0);
    }

    #[test]
    fn crossfades_use_hidden_sound() {
        let (mut p, _, [a, b, _]) = sample();
        p.crossfade(a, b, s(0.5));
        let (l, r) = (p.clip(a).unwrap(), p.clip(b).unwrap());
        assert_eq!((l.end() - r.start, l.end()), (s(0.5), s(2.25)));
    }

    #[test]
    fn routing_loops_are_refused() {
        let mut p = Project::default();
        let (x, y) = (p.add_track("x", TrackKind::Bus), p.add_track("y", TrackKind::Bus));
        assert_eq!(p.set_output(x, y), Ok(()));
        assert_eq!(p.set_output(y, x), Err(EditError::Loop));
        assert_eq!(p.add_send(y, x), Err(EditError::Loop));
        assert_eq!(p.set_output(x, x), Err(EditError::Loop));
        p.remove_track(y);
        assert_eq!(p.track(x).unwrap().output, MASTER);
    }

    #[test]
    fn a_file_comes_back_the_same_and_damage_is_reported() {
        let (mut p, t, [a, ..]) = sample();
        p.add_marker(s(1.0), "hit");
        p.add_effect(Rack::Track(t), "eq");
        p.clip_mut(a).unwrap().volume.insert(s(0.5), -6.0);
        let dir = std::env::temp_dir().join(format!("foley-core-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let full = std::fs::canonicalize(&dir).unwrap();
        p.media.values_mut().for_each(|m| Arc::make_mut(m).path = full.join("a.wav"));
        let file = dir.join("x.foley");
        crate::save(&p, &file).unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().contains("\"path\": \"a.wav\""));
        assert_eq!(crate::load(&file).unwrap(), p);
        std::fs::write(&file, "{ broken").unwrap();
        assert!(matches!(crate::load(&file), Err(crate::FileError::Format(_))));
        std::fs::write(&file, "{\"version\": 99}").unwrap();
        assert!(matches!(crate::load(&file), Err(crate::FileError::Newer { found: 99 })));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_drag_is_one_step() {
        let (p, _, [a, ..]) = sample();
        let start = p.clone();
        let mut h = History::new(p);
        for i in 0..50 {
            h.drag(|p| p.move_clips(&[a], s(i as f64 / 10.0), 0));
        }
        h.finish_drag("Move");
        assert_eq!((h.steps().0, h.project().clip(a).unwrap().start), (vec!["Move"], s(4.9)));
        h.undo();
        assert_eq!(**h.project(), start);
        assert!(!h.is_changed());
        h.redo();
        assert!(h.is_changed());
    }

    #[derive(Debug, Clone)]
    enum Op {
        Move(u8, i32, i32),
        TrimS(u8, i32),
        TrimE(u8, i32),
        Split(u8, u32),
        Delete(u8),
        Ripple(u8),
        Dup(u8, i32),
        Slip(u8, i32),
        Slide(u8, i32),
        Stretch(u8, u32),
        Reverse(u8),
        Gaps,
        Space(u32),
    }

    fn op() -> impl Strategy<Value = Op> {
        let d = -3000i32..3000;
        prop_oneof![
            (any::<u8>(), d.clone(), -2i32..3).prop_map(|(a, b, c)| Op::Move(a, b, c)),
            (any::<u8>(), d.clone()).prop_map(|(a, b)| Op::TrimS(a, b)),
            (any::<u8>(), d.clone()).prop_map(|(a, b)| Op::TrimE(a, b)),
            (any::<u8>(), 0u32..8000).prop_map(|(a, b)| Op::Split(a, b)),
            any::<u8>().prop_map(Op::Delete),
            any::<u8>().prop_map(Op::Ripple),
            (any::<u8>(), d.clone()).prop_map(|(a, b)| Op::Dup(a, b)),
            (any::<u8>(), d.clone()).prop_map(|(a, b)| Op::Slip(a, b)),
            (any::<u8>(), d).prop_map(|(a, b)| Op::Slide(a, b)),
            (any::<u8>(), 1u32..9000).prop_map(|(a, b)| Op::Stretch(a, b)),
            any::<u8>().prop_map(Op::Reverse),
            Just(Op::Gaps),
            (0u32..5000).prop_map(Op::Space),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(200))]
        #[test]
        fn random_edits_stay_valid_and_undo_exactly(ops in prop::collection::vec(op(), 1..40)) {
            let (p, t, _) = sample();
            let start = p.clone();
            let mut h = History::new(p);
            let ms = |x: i32| Time::from_ms(x as f64);
            for o in ops {
                let all: Vec<Id> = h.project().clips().map(|(_, c)| c.id).collect();
                let pick = |n: u8| all.get(n as usize % all.len().max(1)).copied().unwrap_or(0);
                h.edit("step", |p| match o {
                    Op::Move(c, d, r) => p.move_clips(&[pick(c)], ms(d), r),
                    Op::TrimS(c, d) => p.trim_start(&[pick(c)], ms(d)),
                    Op::TrimE(c, d) => p.trim_end(&[pick(c)], ms(d)),
                    Op::Split(c, d) => { p.split(&[pick(c)], ms(d as i32)); }
                    Op::Delete(c) => p.delete(&[pick(c)]),
                    Op::Ripple(c) => p.ripple_delete(&[pick(c)]),
                    Op::Dup(c, d) => { p.duplicate(&[pick(c)], ms(d)); }
                    Op::Slip(c, d) => p.slip(&[pick(c)], ms(d)),
                    Op::Slide(c, d) => p.slide(pick(c), ms(d)),
                    Op::Stretch(c, l) => p.stretch(pick(c), ms(l as i32), false),
                    Op::Reverse(c) => p.reverse(&[pick(c)]),
                    Op::Gaps => p.close_all_gaps(t),
                    Op::Space(x) => p.insert_space(ms(x as i32), ms(500)),
                });
                let p = h.project();
                let mut seen = std::collections::HashSet::new();
                for (_, c) in p.clips() {
                    prop_assert!(seen.insert(c.id), "two clips share an id");
                    prop_assert!(c.start >= Time::ZERO && c.len >= SHORTEST && c.offset >= Time::ZERO);
                    let end = c.source_at(c.end()).secs();
                    prop_assert!(end <= 10.0 + 1e-3, "reads past the source: {end}");
                }
            }
            while h.undo().is_some() {}
            prop_assert_eq!(&**h.project(), &start);
        }
    }
}
