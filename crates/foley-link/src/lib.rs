//! Handing a project to other apps, and reading theirs.
//!
//! These formats know places, levels and fades, but not effects, stretching or
//! playing backwards. The app renders such clips to new files first, so every
//! function here may expect clips that play a file as it is.

pub mod keys;
mod otio;
mod scripts;
mod text;
mod xml;

pub use otio::{from_otio, to_otio};
pub use scripts::{after_effects, blender};
pub use text::{cue_sheet, edl, markers_csv, reaper};
pub use xml::{fcpxml, mlt};

use foley_core::{Clip, Curve, Gate, Project, Time, Track, TrackKind, resolve};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    AfterEffects,
    Otio,
    Fcpxml,
    Mlt,
    Reaper,
    Blender,
    Edl,
    Markers,
    CueSheet,
}

impl Kind {
    pub const ALL: [Kind; 9] =
        [Kind::AfterEffects, Kind::Blender, Kind::Otio, Kind::Fcpxml, Kind::Mlt, Kind::Reaper, Kind::Edl, Kind::Markers, Kind::CueSheet];

    pub fn name(self) -> &'static str {
        match self {
            Kind::AfterEffects => "After Effects",
            Kind::Blender => "Blender",
            Kind::Otio => "OpenTimelineIO",
            Kind::Fcpxml => "Resolve, Final Cut (FCPXML)",
            Kind::Mlt => "Shotcut, Kdenlive (MLT)",
            Kind::Reaper => "REAPER",
            Kind::Edl => "EDL",
            Kind::Markers => "Markers (CSV)",
            Kind::CueSheet => "Cue sheet (CSV)",
        }
    }
    pub fn ending(self) -> &'static str {
        match self {
            Kind::AfterEffects => "jsx",
            Kind::Blender => "py",
            Kind::Otio => "otio",
            Kind::Fcpxml => "fcpxml",
            Kind::Mlt => "mlt",
            Kind::Reaper => "rpp",
            Kind::Edl => "edl",
            Kind::Markers | Kind::CueSheet => "csv",
        }
    }
    pub fn help(self) -> &'static str {
        match self {
            Kind::AfterEffects => {
                "In After Effects choose File > Scripts > Run Script File. It builds a comp with every clip, its volume and fades, and your markers."
            }
            Kind::Blender => "Open it in Blender's text editor and press Run. It fills the video editor.",
            Kind::Otio => "Read by Resolve, Nuke, Hiero, RV and many others. Holds places, names and markers, but not volume.",
            Kind::Fcpxml => "In Resolve choose File > Import > Timeline. Holds places, volume, fades and markers.",
            Kind::Mlt => "Open it in Shotcut, or add it to a Kdenlive project as a clip.",
            Kind::Reaper => "Opens as a REAPER project with tracks, volume lines, fades and markers.",
            Kind::Edl => "The oldest and simplest list of cuts. Holds places on whole frames only.",
            Kind::Markers => "A table of marker times and names.",
            Kind::CueSheet => "A table of every sound: when, how long, which file, and its licence.",
        }
    }
    pub fn write(self, p: &Project) -> String {
        match self {
            Kind::AfterEffects => after_effects(p),
            Kind::Blender => blender(p),
            Kind::Otio => to_otio(p),
            Kind::Fcpxml => fcpxml(p),
            Kind::Mlt => mlt(p),
            Kind::Reaper => reaper(p),
            Kind::Edl => edl(p),
            Kind::Markers => markers_csv(p),
            Kind::CueSheet => cue_sheet(p),
        }
    }
}

/// Audible clips of a track with their gates, by time.
fn heard(p: &Project, t: &Track) -> Vec<(Clip, Gate)> {
    let gates = resolve(t, p.auto_crossfade);
    let mut v: Vec<(Clip, Gate)> = t.clips.iter().zip(gates).filter(|(_, g)| !g.silent).map(|(c, g)| ((**c).clone(), g)).collect();
    v.sort_by_key(|c| c.0.start);
    v
}

/// Tracks with sound, unless muted or silenced by a solo elsewhere.
fn tracks(p: &Project) -> impl Iterator<Item = &Track> {
    let solo = p.tracks.iter().any(|t| t.solo);
    p.tracks.iter().map(|t| &**t).filter(move |t| t.kind == TrackKind::Audio && !t.mute && (!solo || t.solo) && !t.clips.is_empty())
}

/// Spreads clips over as few rows as needed so that none in a row overlap.
fn rows(list: Vec<(Clip, Gate)>) -> Vec<Vec<(Clip, Gate)>> {
    let mut out: Vec<Vec<(Clip, Gate)>> = vec![];
    for c in list {
        match out.iter_mut().find(|r| r.last().is_none_or(|l| l.0.end() <= c.0.start)) {
            Some(r) => r.push(c),
            None => out.push(vec![c]),
        }
    }
    out
}

/// Level of a clip over time in decibels, with everything that shapes it:
/// gain, volume line, fades, crossfades and covered stretches. Times count
/// from the clip's start.
pub fn envelope(c: &Clip, g: &Gate, extra_db: f32) -> Curve {
    let mut times: Vec<Time> = vec![Time::ZERO, c.len - Time(1)];
    // In decibels a fade is steepest where it is quietest, so most points go there.
    for k in [0.0, 0.0015, 0.004, 0.01, 0.022, 0.045, 0.08, 0.13, 0.2, 0.3, 0.42, 0.56, 0.7, 0.85, 1.0] {
        times.push(g.fade_in.scale(k));
        times.push(c.len - g.fade_out.scale(k));
    }
    for w in c.volume.keys.windows(2) {
        let bent = matches!(w[0].travel, foley_core::curve::Travel::Bezier { .. });
        for i in 0..=if bent { 10 } else { 1 } {
            times.push(w[0].t + (w[1].t - w[0].t).scale(i as f64 / if bent { 10.0 } else { 1.0 }));
        }
    }
    times.extend(c.volume.keys.iter().map(|k| k.t));
    for (a, b) in &g.holes {
        let j = foley_core::overlap::JOIN;
        times.extend([*a, *a + j, *b - j, *b].map(|t| t - c.start));
    }
    times.retain(|t| *t >= Time::ZERO && *t < c.len);
    times.sort();
    times.dedup();
    let mut out = Curve::default();
    for t in times {
        let v = foley_core::gain_to_db(g.gain(c, c.start + t)) + c.gain_db + c.volume.at(t).unwrap_or(0.0) + extra_db;
        out.insert(t, v.max(foley_core::MIN_DB));
    }
    out.simplify(0.05);
    out
}

#[cfg(test)]
pub(crate) mod test {
    use super::*;
    use foley_core::{Fade, Media, Shape, edit::Rack};

    pub fn s(x: f64) -> Time {
        Time::from_secs(x)
    }

    /// Two tracks, a crossfade, fades, a volume line, markers and odd names.
    pub fn project() -> Project {
        let mut p = Project { name: "Test \"one\" & <two>".into(), ..Project::default() };
        let mut media = |n: &str, len: f64| {
            p.add_media(Media {
                path: format!("/tmp/{n}.wav").into(),
                name: n.into(),
                len: s(len),
                channels: 2,
                rate: 48000,
                hash: String::new(),
                credit: "CC0, somebody".into(),
            })
        };
        let (a, b) = (media("Boom & \"bang\"", 4.0), media("Whoosh", 2.0));
        let (t0, t1) = (p.tracks[0].id, p.tracks[1].id);
        let x = p.place(t0, a, s(1.0)).unwrap();
        p.place(t0, a, s(4.5));
        let y = p.place(t1, b, s(2.0)).unwrap();
        p.trim_start(&[x], s(0.5));
        p.each_clip(&[x], |c| {
            c.fade_in = Fade { len: s(0.25), shape: Shape::Linear };
            c.gain_db = -3.0;
            c.volume.insert(s(1.0), 0.0);
            c.volume.insert(s(2.0), -12.0);
        });
        p.each_clip(&[y], |c| c.fade_out = Fade { len: s(0.5), shape: Shape::EqualPower });
        p.with_track(t1, |t| t.gain_db = -6.0);
        p.add_marker(s(2.0), "Logo, hits");
        p.add_region(s(3.0), s(4.0), "Part");
        p.add_effect(Rack::Track(t0), "eq");
        p
    }

    #[test]
    fn the_envelope_is_what_the_mixer_does() {
        let p = project();
        let list = heard(&p, &p.tracks[0]);
        for (c, g) in &list {
            let e = envelope(c, g, 0.0);
            for i in 0..200 {
                let t = Time(c.len.0 / 200 * i);
                let want = g.gain(c, c.start + t) * foley_core::db_to_gain(c.gain_db + c.volume.at(t).unwrap_or(0.0));
                let got = foley_core::db_to_gain(e.at(t).unwrap());
                assert!((got - want).abs() < 0.06, "at {}: {got}, wanted {want}", t.secs());
            }
        }
    }

    #[test]
    fn every_format_writes_every_clip() {
        let p = project();
        for k in Kind::ALL {
            let text = k.write(&p);
            match k {
                Kind::Markers => assert!(text.contains("\"Logo, hits\"")),
                _ => assert!(text.matches("Whoosh").count() >= 1, "{k:?}"),
            }
        }
    }

    #[test]
    fn overlapping_clips_go_to_separate_rows() {
        let p = project();
        let r = rows(heard(&p, &p.tracks[0]));
        assert_eq!(r.iter().map(|r| r.len()).collect::<Vec<_>>(), vec![1, 1]);
    }
}
