//! FCPXML for Final Cut and Resolve, and MLT for Shotcut and Kdenlive.

use crate::{envelope, heard, otio::url, rows, tracks};
use foley_core::*;

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").chars().filter(|c| !c.is_control()).collect()
}

/// Time as a fraction, on whole samples.
fn frac(t: Time) -> String {
    let n = t.samples(48_000);
    if n == 0 { "0s".into() } else { format!("{n}/48000s") }
}

/// Time as a fraction, on whole frames.
fn on_frame(t: Time, f: FrameRate) -> String {
    let n = f.frame_at(f.round(t)) * f.den as i64;
    if n == 0 { "0s".into() } else { format!("{n}/{}s", f.num) }
}

pub fn fcpxml(p: &Project) -> String {
    let f = p.fps;
    let (w, h) = p.video.as_ref().map_or((1920, 1080), |v| (v.width.max(4), v.height.max(4)));
    let end = f.at(f.frame_at(p.end()) + 1).max(f.at(1));
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE fcpxml>\n<fcpxml version=\"1.9\">\n  <resources>\n");
    s += &format!("    <format id=\"r1\" frameDuration=\"{}/{}s\" width=\"{w}\" height=\"{h}\"/>\n", f.den, f.num);
    if let Some(v) = &p.video {
        s += &format!(
            "    <asset id=\"v1\" name=\"{}\" start=\"0s\" duration=\"{}\" hasVideo=\"1\" format=\"r1\">\n      <media-rep kind=\"original-media\" src=\"{}\"/>\n    </asset>\n",
            esc(&v.path.file_stem().unwrap_or_default().to_string_lossy()),
            on_frame(v.len, f),
            esc(&url(&v.path))
        );
    }
    for (id, m) in &p.media {
        s += &format!(
            "    <asset id=\"a{id}\" name=\"{}\" start=\"0s\" duration=\"{}\" hasAudio=\"1\" audioSources=\"1\" audioChannels=\"{}\" audioRate=\"{}\">\n      <media-rep kind=\"original-media\" src=\"{}\"/>\n    </asset>\n",
            esc(&m.name),
            frac(m.len),
            m.channels.max(1),
            m.rate,
            esc(&url(&m.path))
        );
    }
    s += &format!("  </resources>\n  <library>\n    <event name=\"Foleybench\">\n      <project name=\"{}\">\n", esc(&p.name));
    s += &format!(
        "        <sequence format=\"r1\" duration=\"{}\" tcStart=\"0s\" tcFormat=\"{}\" audioLayout=\"stereo\" audioRate=\"48k\">\n          <spine>\n",
        on_frame(end, f),
        if f.drop { "DF" } else { "NDF" }
    );
    // Everything hangs from one empty clip, so that times count from zero.
    s += &format!("            <gap name=\"Gap\" offset=\"0s\" start=\"0s\" duration=\"{}\">\n", on_frame(end, f));
    if let Some(v) = &p.video {
        s += &format!(
            "              <asset-clip ref=\"v1\" lane=\"1\" offset=\"{}\" name=\"Video\" start=\"0s\" duration=\"{}\" format=\"r1\"/>\n",
            on_frame(v.start, f),
            on_frame(v.len, f)
        );
    }
    let mut lane = -1;
    for t in tracks(p) {
        for list in rows(heard(p, t)) {
            for (c, g) in list {
                let role: String = t.name.chars().map(|c| if c.is_alphanumeric() || c == ' ' { c } else { ' ' }).collect();
                s += &format!(
                    "              <asset-clip ref=\"a{}\" lane=\"{lane}\" offset=\"{}\" name=\"{}\" start=\"{}\" duration=\"{}\" audioRole=\"effects.{}\">\n",
                    c.media,
                    frac(c.start),
                    esc(&c.name),
                    frac(c.offset),
                    frac(c.len),
                    esc(role.trim())
                );
                let e = envelope(&c, &g, t.gain_db);
                let first = e.keys.first().map_or(0.0, |k| k.v);
                s += &format!("                <adjust-volume amount=\"{first:.2}dB\">\n");
                if e.keys.len() > 1 {
                    s += "                  <param name=\"amount\">\n                    <keyframeAnimation>\n";
                    for k in &e.keys {
                        s += &format!("                      <keyframe time=\"{}\" value=\"{:.2}dB\"/>\n", frac(c.offset + k.t), k.v);
                    }
                    s += "                    </keyframeAnimation>\n                  </param>\n";
                }
                s += "                </adjust-volume>\n";
                let pan = (c.pan + t.pan).clamp(-1.0, 1.0);
                if pan != 0.0 {
                    s += &format!("                <adjust-panner mode=\"Stereo Left/Right\" amount=\"{:.0}\"/>\n", pan * 100.0);
                }
                s += "              </asset-clip>\n";
            }
            lane -= 1;
        }
    }
    for m in &p.markers {
        s += &format!(
            "              <marker start=\"{}\" duration=\"{}\" value=\"{}\"/>\n",
            on_frame(m.t, f),
            on_frame(f.at(1), f),
            esc(&m.name)
        );
    }
    s + "            </gap>\n          </spine>\n        </sequence>\n      </project>\n    </event>\n  </library>\n</fcpxml>\n"
}

pub fn mlt(p: &Project) -> String {
    let f = p.fps;
    let (w, h) = p.video.as_ref().map_or((1920, 1080), |v| (v.width.max(4), v.height.max(4)));
    let fr = |t: Time| f.frame_at(f.round(t));
    let end = fr(p.end()).max(1);
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<mlt LC_NUMERIC=\"C\" version=\"7.0.0\" producer=\"main\">\n");
    s += &format!(
        "  <profile description=\"Foleybench\" width=\"{w}\" height=\"{h}\" progressive=\"1\" sample_aspect_num=\"1\" sample_aspect_den=\"1\" display_aspect_num=\"{w}\" display_aspect_den=\"{h}\" frame_rate_num=\"{}\" frame_rate_den=\"{}\" colorspace=\"709\"/>\n",
        f.num, f.den
    );
    s += &format!(
        "  <producer id=\"black\" in=\"0\" out=\"{}\">\n    <property name=\"mlt_service\">color</property>\n    <property name=\"resource\">black</property>\n    <property name=\"length\">{}</property>\n  </producer>\n  <playlist id=\"background\">\n    <entry producer=\"black\" in=\"0\" out=\"{}\"/>\n  </playlist>\n",
        end - 1,
        end,
        end - 1
    );
    let mut list: Vec<(String, String, bool)> = vec![];
    if let Some(v) = &p.video {
        let n = fr(v.len).max(1);
        s += &format!(
            "  <producer id=\"video\" in=\"0\" out=\"{}\">\n    <property name=\"resource\">{}</property>\n    <property name=\"audio_index\">-1</property>\n  </producer>\n  <playlist id=\"pv\">\n",
            n - 1,
            esc(&v.path.to_string_lossy())
        );
        if fr(v.start) > 0 {
            s += &format!("    <blank length=\"{}\"/>\n", fr(v.start));
        }
        s += &format!("    <entry producer=\"video\" in=\"0\" out=\"{}\"/>\n  </playlist>\n", n - 1);
        list.push(("pv".into(), "Video".into(), true));
    }
    for t in tracks(p) {
        for (r, row) in rows(heard(p, t)).into_iter().enumerate() {
            let id = format!("p{}_{r}", t.id);
            let (mut makers, mut play, mut at) = (String::new(), String::new(), 0);
            for (c, g) in row {
                let Some(m) = p.media.get(&c.media) else { continue };
                let (a, b) = (fr(c.start), fr(c.end()).max(fr(c.start) + 1));
                let from = fr(c.offset);
                makers += &format!(
                    "  <producer id=\"c{}\">\n    <property name=\"resource\">{}</property>\n    <property name=\"video_index\">-1</property>\n    <property name=\"shotcut:caption\">{}</property>\n  </producer>\n",
                    c.id,
                    esc(&m.path.to_string_lossy()),
                    esc(&c.name)
                );
                if a > at {
                    play += &format!("    <blank length=\"{}\"/>\n", a - at);
                }
                let e = envelope(&c, &g, t.gain_db);
                let keys: Vec<String> = e.keys.iter().map(|k| format!("{}={:.2}", fr(k.t), k.v)).collect();
                play += &format!(
                    "    <entry producer=\"c{}\" in=\"{from}\" out=\"{}\">\n      <filter>\n        <property name=\"mlt_service\">volume</property>\n        <property name=\"level\">{}</property>\n      </filter>\n    </entry>\n",
                    c.id,
                    from + b - a - 1,
                    keys.join(";")
                );
                at = b;
            }
            s += &makers;
            s += &format!(
                "  <playlist id=\"{id}\">\n    <property name=\"shotcut:audio\">1</property>\n    <property name=\"shotcut:name\">{}</property>\n{play}  </playlist>\n",
                esc(&t.name)
            );
            list.push((id, t.name.clone(), false));
        }
    }
    s += &format!(
        "  <tractor id=\"main\" title=\"{}\" in=\"0\" out=\"{}\">\n    <property name=\"shotcut\">1</property>\n    <track producer=\"background\"/>\n",
        esc(&p.name),
        end - 1
    );
    for (id, _, video) in &list {
        s += &format!("    <track producer=\"{id}\"{}/>\n", if *video { "" } else { " hide=\"video\"" });
    }
    for (i, (_, _, video)) in list.iter().enumerate() {
        s += &format!(
            "    <transition>\n      <property name=\"a_track\">0</property>\n      <property name=\"b_track\">{}</property>\n      <property name=\"mlt_service\">mix</property>\n      <property name=\"always_active\">1</property>\n      <property name=\"sum\">1</property>\n    </transition>\n",
            i + 1
        );
        if *video {
            s += &format!(
                "    <transition>\n      <property name=\"a_track\">0</property>\n      <property name=\"b_track\">{}</property>\n      <property name=\"mlt_service\">qtblend</property>\n      <property name=\"always_active\">1</property>\n    </transition>\n",
                i + 1
            );
        }
    }
    s + "  </tractor>\n</mlt>\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::*;

    #[test]
    fn every_tag_is_closed() {
        for x in [fcpxml(&project()), mlt(&project())] {
            let mut open: Vec<String> = vec![];
            for part in x.split('<').skip(1) {
                let tag = part.split('>').next().unwrap();
                if tag.starts_with(['?', '!']) || tag.ends_with('/') {
                    continue;
                }
                let name = tag.split_whitespace().next().unwrap();
                match name.strip_prefix('/') {
                    Some(n) => assert_eq!(open.pop().as_deref(), Some(n)),
                    None => open.push(name.into()),
                }
            }
            assert!(open.is_empty());
            assert!(x.contains("Boom &amp; &quot;bang&quot;"));
        }
    }
}
