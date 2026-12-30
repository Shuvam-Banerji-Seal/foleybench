//! OpenTimelineIO, the common format for timelines.

use crate::{heard, rows, tracks};
use foley_core::*;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn time(t: Time, fps: FrameRate) -> Value {
    // Fractions of a frame are allowed, so nothing is rounded.
    json!({ "OTIO_SCHEMA": "RationalTime.1", "rate": fps.fps(), "value": t.secs() * fps.fps() })
}
fn range(a: Time, len: Time, fps: FrameRate) -> Value {
    json!({ "OTIO_SCHEMA": "TimeRange.1", "start_time": time(a, fps), "duration": time(len, fps) })
}

/// `/a b.wav` as `file:///a%20b.wav`.
pub(crate) fn url(p: &Path) -> String {
    let mut s = String::from("file://");
    for b in p.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { s.push(b as char) } else { s += &format!("%{b:02X}") }
    }
    s
}

fn from_url(u: &str) -> PathBuf {
    let s = u.strip_prefix("file://localhost").or(u.strip_prefix("file://")).unwrap_or(u);
    let (b, mut out, mut i) = (s.as_bytes(), vec![], 0);
    while i < b.len() {
        let hex = s.get(i + 1..i + 3).filter(|_| b[i] == b'%').and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).to_string().into()
}

pub fn to_otio(p: &Project) -> String {
    let fps = p.fps;
    let mut out = vec![];
    if let Some(v) = &p.video {
        let clip = json!({
            "OTIO_SCHEMA": "Clip.2", "name": v.path.file_stem().unwrap_or_default().to_string_lossy(), "metadata": {}, "effects": [], "markers": [], "enabled": true,
            "source_range": range(Time::ZERO, v.len, fps), "active_media_reference_key": "DEFAULT_MEDIA",
            "media_references": { "DEFAULT_MEDIA": { "OTIO_SCHEMA": "ExternalReference.1", "name": "", "metadata": {}, "available_range": range(Time::ZERO, v.len, fps), "available_image_bounds": null, "target_url": url(&v.path) } }
        });
        out.push(json!({ "OTIO_SCHEMA": "Track.1", "name": "Video", "kind": "Video", "metadata": {}, "effects": [], "markers": [], "enabled": true, "source_range": null, "children": [clip] }));
    }
    for t in tracks(p) {
        // A track here cannot hold clips that overlap, so those go to a second one.
        for (i, row) in rows(heard(p, t)).into_iter().enumerate() {
            let (mut at, mut items) = (Time::ZERO, vec![]);
            for (c, _) in row {
                if c.start > at {
                    items.push(json!({ "OTIO_SCHEMA": "Gap.1", "name": "", "metadata": {}, "effects": [], "markers": [], "enabled": true, "source_range": range(Time::ZERO, c.start - at, fps) }));
                }
                at = c.end();
                let Some(m) = p.media.get(&c.media) else { continue };
                items.push(json!({
                    "OTIO_SCHEMA": "Clip.2", "name": c.name, "effects": [], "markers": [], "enabled": !c.mute,
                    "metadata": { "foleybench": { "gain_db": c.gain_db, "fade_in": c.fade_in.len.secs(), "fade_out": c.fade_out.len.secs() } },
                    "source_range": range(c.offset, c.len, fps), "active_media_reference_key": "DEFAULT_MEDIA",
                    "media_references": { "DEFAULT_MEDIA": { "OTIO_SCHEMA": "ExternalReference.1", "name": "", "metadata": {}, "available_range": range(Time::ZERO, m.len, fps), "available_image_bounds": null, "target_url": url(&m.path) } }
                }));
            }
            let name = if i == 0 { t.name.clone() } else { format!("{} {}", t.name, i + 1) };
            out.push(json!({ "OTIO_SCHEMA": "Track.1", "name": name, "kind": "Audio", "metadata": {}, "effects": [], "markers": [], "enabled": true, "source_range": null, "children": items }));
        }
    }
    let mark = |name: &str, a: Time, len: Time| json!({ "OTIO_SCHEMA": "Marker.2", "name": name, "comment": "", "metadata": {}, "color": "CYAN", "marked_range": range(a, len, fps) });
    let marks: Vec<Value> = p
        .markers
        .iter()
        .map(|m| mark(&m.name, m.t, Time::ZERO))
        .chain(p.regions.iter().map(|r| mark(&r.name, r.start, r.end - r.start)))
        .collect();
    let v = json!({
        "OTIO_SCHEMA": "Timeline.1", "name": p.name, "metadata": {}, "global_start_time": null,
        "tracks": { "OTIO_SCHEMA": "Stack.1", "name": "tracks", "metadata": {}, "effects": [], "enabled": true, "source_range": null, "markers": marks, "children": out }
    });
    serde_json::to_string_pretty(&v).unwrap_or_default()
}

/// Reads a timeline. Media lengths are taken from the file where it has them;
/// the app corrects them when it loads the sounds.
pub fn from_otio(text: &str) -> Result<Project, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("This is not an OpenTimelineIO file: {e}"))?;
    if !v["OTIO_SCHEMA"].as_str().is_some_and(|s| s.starts_with("Timeline.")) {
        return Err("This file does not hold a timeline".into());
    }
    let secs = |t: &Value| {
        let rate = t["rate"].as_f64().filter(|r| *r > 0.0)?;
        Some(Time::from_secs(t["value"].as_f64()? / rate))
    };
    let span = |r: &Value| Some((secs(&r["start_time"])?, secs(&r["duration"])?));
    let mut p = Project { tracks: vec![], ..Project::default() };
    if let Some(n) = v["name"].as_str().filter(|n| !n.is_empty()) {
        p.name = n.into();
    }
    let mut fps = None;
    for t in v["tracks"]["children"].as_array().into_iter().flatten() {
        let video = t["kind"].as_str() == Some("Video");
        let mut id = None;
        let mut at = Time::ZERO;
        for c in t["children"].as_array().into_iter().flatten() {
            let kind = c["OTIO_SCHEMA"].as_str().unwrap_or_default();
            if kind.starts_with("Transition.") {
                continue;
            }
            let refer = if c["media_reference"].is_object() {
                &c["media_reference"]
            } else {
                &c["media_references"][c["active_media_reference_key"].as_str().unwrap_or("DEFAULT_MEDIA")]
            };
            let whole = span(&refer["available_range"]);
            let Some((from, len)) = span(&c["source_range"]).or(whole) else { continue };
            fps = fps.or(c["source_range"]["duration"]["rate"].as_f64().filter(|r| *r < 1000.0));
            if kind.starts_with("Clip.")
                && let Some(u) = refer["target_url"].as_str()
            {
                let path = from_url(u);
                // Some apps count from the timecode in the file, not from zero.
                let base = whole.map_or(Time::ZERO, |w| w.0);
                let total = whole.map_or(from + len, |w| w.1);
                if video {
                    if p.video.is_none() {
                        p.video = Some(Video { path, start: at, len, fps: FrameRate::from_f64(fps.unwrap_or(30.0)), width: 0, height: 0 });
                    }
                } else {
                    let name = c["name"].as_str().unwrap_or("Clip").to_string();
                    let track = *id.get_or_insert_with(|| {
                        p.add_track(t["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("Track"), TrackKind::Audio)
                    });
                    let m = p.add_media(Media {
                        path,
                        name: name.clone(),
                        len: total,
                        channels: 2,
                        rate: 48000,
                        hash: String::new(),
                        credit: String::new(),
                    });
                    let mut clip = p.blank_clip(m, at, len);
                    clip.name = name;
                    clip.offset = (from - base).max(Time::ZERO);
                    clip.mute = c["enabled"].as_bool() == Some(false);
                    let own = &c["metadata"]["foleybench"];
                    clip.gain_db = own["gain_db"].as_f64().unwrap_or(0.0) as f32;
                    clip.fade_in.len = Time::from_secs(own["fade_in"].as_f64().unwrap_or(0.0));
                    clip.fade_out.len = Time::from_secs(own["fade_out"].as_f64().unwrap_or(0.0));
                    p.with_track(track, |t| t.clips.push(clip.into()));
                }
            }
            at += len;
        }
    }
    for m in v["tracks"]["markers"].as_array().into_iter().flatten() {
        if let Some((a, len)) = span(&m["marked_range"]) {
            let name = m["name"].as_str().unwrap_or_default();
            if len > Time::from_ms(50.0) {
                p.add_region(a, a + len, name)
            } else {
                p.add_marker(a, name)
            };
        }
    }
    if let Some(f) = fps {
        p.fps = FrameRate::from_f64(f);
    }
    if p.tracks.is_empty() {
        p.add_track("Track 1", TrackKind::Audio);
    }
    p.repair();
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::*;

    #[test]
    fn a_timeline_survives_the_trip() {
        let p = project();
        let q = from_otio(&to_otio(&p)).unwrap();
        assert_eq!((q.name.as_str(), q.fps), (p.name.as_str(), p.fps));
        let list = |p: &Project| {
            let mut v: Vec<_> =
                p.clips().map(|(_, c)| (c.start, c.len, c.offset, c.name.clone(), p.media[&c.media].path.clone())).collect();
            v.sort();
            v
        };
        let (a, b) = (list(&p), list(&q));
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().zip(&b) {
            assert!((a.0 - b.0).abs() < Time(1000) && (a.1 - b.1).abs() < Time(1000) && (a.2 - b.2).abs() < Time(1000));
            assert_eq!((&a.3, &a.4), (&b.3, &b.4));
        }
        assert_eq!((q.markers[0].name.as_str(), q.regions[0].name.as_str()), ("Logo, hits", "Part"));
        assert!(from_otio("{}").is_err() && from_otio("no").is_err());
    }
}
