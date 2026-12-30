//! Scripts that rebuild a project inside After Effects and Blender.

use crate::{envelope, heard, rows, tracks};
use foley_core::*;

/// A string as JavaScript and Python both read it.
pub(crate) fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out += "\\\"",
            '\\' => out += "\\\\",
            '\n' => out += "\\n",
            c if (c as u32) < 32 => {}
            // After Effects reads scripts in its own encoding unless told otherwise.
            c if (c as u32) > 126 => {
                let mut b = [0; 2];
                c.encode_utf16(&mut b).iter().for_each(|u| out += &format!("\\u{u:04x}"));
            }
            c => out.push(c),
        }
    }
    out + "\""
}

pub fn after_effects(p: &Project) -> String {
    let v = p.video.as_ref();
    let (w, h) = v.map_or((1920, 1080), |v| (v.width.max(4), v.height.max(4)));
    let secs = p.end().secs().max(1.0);
    let mut s = String::from(
        "// Made by Foleybench. In After Effects: File > Scripts > Run Script File.\n(function () {\n  app.beginUndoGroup(\"Foleybench\");\n",
    );
    s += "  var missing = [], items = {};\n";
    s += "  function item(path) {\n    if (items[path]) return items[path];\n    var f = new File(path);\n    if (!f.exists) f = File.openDialog(\"Where is \" + f.displayName + \"?\");\n    if (!f) { missing.push(path); return null; }\n    items[path] = app.project.importFile(new ImportOptions(f));\n    return items[path];\n  }\n";
    s += &format!("  var comp = app.project.items.addComp({}, {w}, {h}, 1, {secs:.6}, {:.6});\n", quote(&p.name), p.fps.fps());
    s += "  function clip(path, name, label, start, end, begin, times, levels) {\n    var it = item(path);\n    if (!it) return;\n    var l = comp.layers.add(it);\n    l.name = name;\n    l.label = label;\n    // Where the file itself would begin, then the part that is heard.\n    l.startTime = begin;\n    l.inPoint = start;\n    l.outPoint = end;\n    var a = l.property(\"ADBE Audio Group\").property(\"ADBE Audio Levels\");\n    if (times.length > 1) a.setValuesAtTimes(times, levels); else a.setValue(levels[0]);\n  }\n";
    if let Some(v) = v {
        s += &format!(
            "  var v = item({});\n  if (v) {{ var vl = comp.layers.add(v); vl.startTime = {:.6}; vl.audioEnabled = false; }}\n",
            quote(&v.path.to_string_lossy()),
            v.start.secs()
        );
    }
    for (i, t) in tracks(p).enumerate() {
        for (c, g) in heard(p, t) {
            let Some(m) = p.media.get(&c.media) else { continue };
            let e = envelope(&c, &g, t.gain_db);
            let times: Vec<String> = e.keys.iter().map(|k| format!("{:.6}", (c.start + k.t).secs())).collect();
            // Left and right, with the balance of clip and track.
            let pan = (c.pan + t.pan).clamp(-1.0, 1.0);
            let side = |x: f32| gain_to_db((x.max(0.0) * std::f32::consts::FRAC_PI_2).cos());
            let levels: Vec<String> =
                e.keys.iter().map(|k| format!("[{:.2},{:.2}]", (k.v + side(pan)).max(-192.0), (k.v + side(-pan)).max(-192.0))).collect();
            s += &format!(
                "  clip({}, {}, {}, {:.6}, {:.6}, {:.6}, [{}], [{}]);\n",
                quote(&m.path.to_string_lossy()),
                quote(&format!("{} - {}", t.name, c.name)),
                i % 16 + 1,
                c.start.secs(),
                c.end().secs(),
                (c.start - c.offset).secs(),
                times.join(","),
                levels.join(",")
            );
        }
    }
    for m in &p.markers {
        s += &format!("  comp.markerProperty.setValueAtTime({:.6}, new MarkerValue({}));\n", m.t.secs(), quote(&m.name));
    }
    for r in &p.regions {
        s += &format!(
            "  var r = new MarkerValue({}); r.duration = {:.6}; comp.markerProperty.setValueAtTime({:.6}, r);\n",
            quote(&r.name),
            (r.end - r.start).secs(),
            r.start.secs()
        );
    }
    s + "  comp.openInViewer();\n  app.endUndoGroup();\n  if (missing.length) alert(\"These files were not found:\\n\" + missing.join(\"\\n\"));\n})();\n"
}

pub fn blender(p: &Project) -> String {
    let fps = p.fps;
    let mut s =
        String::from("# Made by Foleybench. Open in Blender's text editor and press Run.\nimport bpy\n\nscene = bpy.context.scene\n");
    s += &format!("scene.render.fps = {}\nscene.render.fps_base = {:.6}\n", fps.fps().round(), fps.fps().round() / fps.fps());
    s += "editor = scene.sequence_editor or scene.sequence_editor_create()\n# Named differently before Blender 4.4.\nstrips = editor.strips if hasattr(editor, \"strips\") else editor.sequences\nfirst = scene.frame_start\n\n\n";
    s += "def sound(path, name, channel, start, length, offset, pan, keys):\n    s = strips.new_sound(name=name, filepath=path, channel=channel, frame_start=first + round(start - offset))\n    s.frame_offset_start = round(offset)\n    s.frame_final_duration = max(1, round(length))\n    s.pan = pan\n    for frame, volume in keys:\n        s.volume = volume\n        s.keyframe_insert(\"volume\", frame=first + start + frame)\n\n\n";
    let f = |t: Time| t.secs() * fps.fps();
    let mut row = 1;
    if let Some(v) = &p.video {
        s += &format!(
            "strips.new_movie(name=\"Video\", filepath={}, channel=1, frame_start=first + {})\n",
            quote(&v.path.to_string_lossy()),
            fps.frame_at(v.start)
        );
        row = 2;
    }
    for t in tracks(p) {
        for list in rows(heard(p, t)) {
            for (c, g) in list {
                let Some(m) = p.media.get(&c.media) else { continue };
                let keys: Vec<String> =
                    envelope(&c, &g, t.gain_db).keys.iter().map(|k| format!("({:.2}, {:.4})", f(k.t), db_to_gain(k.v))).collect();
                s += &format!(
                    "sound({}, {}, {row}, {:.3}, {:.3}, {:.3}, {:.2}, [{}])\n",
                    quote(&m.path.to_string_lossy()),
                    quote(&c.name),
                    f(c.start),
                    f(c.len),
                    f(c.offset),
                    (c.pan + t.pan).clamp(-1.0, 1.0),
                    keys.join(", ")
                );
            }
            row += 1;
        }
    }
    for m in &p.markers {
        s += &format!("scene.timeline_markers.new({}, frame=first + {})\n", quote(&m.name), fps.frame_at(m.t));
    }
    s + &format!("scene.frame_end = max(scene.frame_end, first + {})\n", fps.frame_at(p.end()))
}
