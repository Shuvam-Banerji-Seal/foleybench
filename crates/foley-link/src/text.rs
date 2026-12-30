//! Plain text formats: REAPER, EDL and tables.

use crate::{envelope, heard, tracks};
use foley_core::*;

fn cell(s: &str) -> String {
    // A leading sign would make a spreadsheet run the text as a formula.
    let s = if s.starts_with(['=', '+', '-', '@']) { format!("'{s}") } else { s.into() };
    if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
}

pub fn markers_csv(p: &Project) -> String {
    let mut s = "timecode,frame,seconds,length,name\n".to_string();
    let all = p.markers.iter().map(|m| (m.t, Time::ZERO, &m.name)).chain(p.regions.iter().map(|r| (r.start, r.end - r.start, &r.name)));
    let mut all: Vec<_> = all.collect();
    all.sort();
    for (t, len, name) in all {
        s += &format!("{},{},{:.4},{:.4},{}\n", p.fps.timecode(t), p.fps.frame_at(t), t.secs(), len.secs(), cell(name));
    }
    s
}

pub fn cue_sheet(p: &Project) -> String {
    let mut s = "start,end,length,track,name,file,licence\n".to_string();
    let mut all: Vec<(Time, String)> = vec![];
    for t in tracks(p) {
        for (c, _) in heard(p, t) {
            let Some(m) = p.media.get(&c.media) else { continue };
            let file = m.path.file_name().unwrap_or_default().to_string_lossy();
            let tc = |t| p.fps.timecode(t);
            all.push((
                c.start,
                format!(
                    "{},{},{},{},{},{},{}\n",
                    tc(c.start),
                    tc(c.end()),
                    tc(c.len),
                    cell(&t.name),
                    cell(&c.name),
                    cell(&file),
                    cell(&m.credit.replace('\n', " "))
                ),
            ));
        }
    }
    all.sort();
    all.into_iter().for_each(|x| s += &x.1);
    s
}

/// CMX 3600. Everything goes on four audio channels, in order of time.
pub fn edl(p: &Project) -> String {
    let mut s = format!("TITLE: {}\nFCM: {}DROP FRAME\n\n", p.name.replace('\n', " "), if p.fps.drop { "" } else { "NON-" });
    let mut all: Vec<(Clip, String)> = tracks(p)
        .flat_map(|t| heard(p, t))
        .filter_map(|(c, _)| Some((c.clone(), p.media.get(&c.media)?.path.to_string_lossy().to_string())))
        .collect();
    all.sort_by_key(|c| c.0.start);
    let tc = |t: Time| p.fps.timecode(p.fps.round(t));
    for (i, (c, path)) in all.iter().enumerate() {
        s += &format!(
            "{:03}  AX       AA    C        {} {} {} {}\n",
            (i % 999) + 1,
            tc(c.offset),
            tc(c.offset + c.len),
            tc(c.start),
            tc(c.end())
        );
        s += &format!("* FROM CLIP NAME: {}\n* SOURCE FILE: {path}\n", c.name);
    }
    for m in &p.markers {
        s += &format!("* LOC: {} CYAN    {}\n", tc(m.t), m.name);
    }
    s
}

/// REAPER picks the quote that does not occur in the text.
fn rq(s: &str) -> String {
    let s = s.replace(['\n', '\r'], " ");
    let q = ['"', '\'', '`'].into_iter().find(|q| !s.contains(*q));
    match q {
        Some(q) => format!("{q}{s}{q}"),
        None => format!("`{}`", s.replace('`', "'")),
    }
}

pub fn reaper(p: &Project) -> String {
    let mut s = String::from("<REAPER_PROJECT 0.1 \"7.0/linux-x86_64\" 1\n  RIPPLE 0\n  AUTOXFADE 1\n");
    s += &format!(
        "  SAMPLERATE {} 1 0\n  TEMPO {} {} 4\n  TIMEMODE 1 5 -1 {} {} 0 -1\n",
        p.rate,
        p.tempo.bpm,
        p.tempo.beats_per_bar,
        p.fps.fps().round(),
        p.fps.drop as u8
    );
    let mut n = 1;
    for m in &p.markers {
        s += &format!("  MARKER {n} {:.9} {} 0\n", m.t.secs(), rq(&m.name));
        n += 1;
    }
    for r in &p.regions {
        s += &format!("  MARKER {n} {:.9} {} 1\n  MARKER {n} {:.9} \"\" 1\n", r.start.secs(), rq(&r.name), r.end.secs());
        n += 1;
    }
    let shape = |s: Shape| match s {
        Shape::Linear => 0,
        Shape::EqualPower | Shape::Log => 1,
        Shape::Exp => 2,
        _ => 5,
    };
    for t in p.tracks.iter().filter(|t| t.kind == TrackKind::Audio) {
        s += &format!(
            "  <TRACK\n    NAME {}\n    VOLPAN {:.8} {:.4} -1 -1 1\n    MUTESOLO {} {} 0\n",
            rq(&t.name),
            db_to_gain(t.gain_db),
            t.pan,
            t.mute as u8,
            t.solo as u8
        );
        let gates = resolve(t, p.auto_crossfade);
        for (c, g) in t.clips.iter().zip(&gates) {
            let Some(m) = p.media.get(&c.media) else { continue };
            s += &format!("    <ITEM\n      POSITION {:.9}\n      LENGTH {:.9}\n      LOOP 0\n", c.start.secs(), c.len.secs());
            s += &format!(
                "      FADEIN 1 {:.6} 0 {} 0 0 0\n      FADEOUT 1 {:.6} 0 {} 0 0 0\n",
                g.fade_in.secs(),
                shape(g.in_shape),
                g.fade_out.secs(),
                shape(g.out_shape)
            );
            s += &format!(
                "      MUTE {} 0\n      NAME {}\n      VOLPAN {:.8} {:.4} 1 -1\n      SOFFS {:.9}\n      PLAYRATE 1 1 0 -1 0 0.0025\n",
                g.silent as u8,
                rq(&c.name),
                db_to_gain(c.gain_db),
                c.pan,
                c.offset.secs()
            );
            s += &format!("      <SOURCE {}\n        FILE {}\n      >\n", source(&m.path), rq(&m.path.to_string_lossy()));
            if !c.volume.is_empty() || !g.holes.is_empty() {
                // Only the line and covered parts, because gain and fades are already above.
                let plain = Clip { gain_db: 0.0, ..(**c).clone() };
                let gate = Gate { holes: g.holes.clone(), ..Gate::default() };
                s += "      <VOLENV\n        ACT 1 -1\n        VIS 1 1 1\n        ARM 0\n";
                for k in &envelope(&plain, &gate, 0.0).keys {
                    s += &format!("        PT {:.9} {:.8} 0\n", k.t.secs(), db_to_gain(k.v));
                }
                s += "      >\n";
            }
            s += "    >\n";
        }
        s += "  >\n";
    }
    s + ">\n"
}

fn source(p: &std::path::Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase().as_str() {
        "mp3" => "MP3",
        "flac" => "FLAC",
        "ogg" | "opus" | "oga" => "VORBIS",
        "wav" | "aif" | "aiff" | "w64" | "bwf" => "WAVE",
        _ => "VIDEO",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::*;

    #[test]
    fn reaper_blocks_are_closed() {
        let r = reaper(&project());
        let open = r.lines().filter(|l| l.trim_start().starts_with('<')).count();
        assert_eq!(open, r.lines().filter(|l| l.trim() == ">").count());
        assert!(r.contains("NAME 'Boom & \"bang\"'"));
    }

    #[test]
    fn tables_keep_their_columns() {
        let p = project();
        for (text, n) in [(markers_csv(&p), 5), (cue_sheet(&p), 7)] {
            for l in text.lines() {
                let mut quoted = false;
                let commas = l
                    .chars()
                    .filter(|c| {
                        if *c == '"' {
                            quoted = !quoted
                        }
                        *c == ',' && !quoted
                    })
                    .count();
                assert_eq!(commas + 1, n, "{l}");
            }
        }
        assert_eq!(cell("=1+1"), "'=1+1");
        assert!(edl(&p).contains("001  AX       AA    C        00:00:00:15 00:00:04:00 00:00:01:15 00:00:05:00"), "{}", edl(&p));
    }
}
