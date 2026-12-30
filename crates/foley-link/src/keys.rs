//! Turning sound into numbers per frame, so that it can drive an animation.

use foley_core::{FrameRate, Time};
use foley_dsp::filter::{Pole, pole_k};
use serde_json::json;

/// Levels from 0 to 1 at one frame.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Level {
    pub all: f32,
    pub low: f32,
    pub mid: f32,
    pub high: f32,
}

pub struct Keys {
    pub fps: FrameRate,
    pub start: Time,
    pub levels: Vec<Level>,
    /// Frames on which something hits.
    pub hits: Vec<usize>,
}

/// Follows loudness frame by frame. `fall` from 0 to 1 is how slowly values
/// drop after a peak. Each band is scaled so that its loudest frame is 1.
pub fn analyse(l: &[f32], r: &[f32], rate: u32, fps: FrameRate, start: Time, fall: f32) -> Keys {
    let mono: Vec<f32> = l.iter().zip(r).map(|(a, b)| (a + b) * 0.5).collect();
    let (lo, hi) = (pole_k(200.0, rate as f32), pole_k(2500.0, rate as f32));
    let (mut p, mut q) = ([Pole::default(); 2], [Pole::default(); 2]);
    let bands: Vec<[f32; 4]> = mono
        .iter()
        .map(|x| {
            let a = p[0].low(*x, lo);
            let low = p[1].low(a, lo);
            let b = q[0].low(*x, hi);
            let under = q[1].low(b, hi);
            [*x, low, under - low, x - under]
        })
        .collect();
    let frames = fps.frame_at(Time::from_samples(mono.len() as i64, rate)) as usize + 1;
    let at = |f: usize| (fps.at(f as i64).samples(rate) as usize).min(bands.len());
    let mut v: Vec<[f32; 4]> = (0..frames)
        .map(|f| {
            let part = &bands[at(f)..at(f + 1)];
            let mut e = [0f32; 4];
            part.iter().for_each(|b| (0..4).for_each(|i| e[i] += b[i] * b[i]));
            // The square root of the level, which looks more even to the eye.
            e.map(|x| (x / part.len().max(1) as f32).sqrt().sqrt())
        })
        .collect();
    let keep = fall.clamp(0.0, 0.98);
    for i in 0..4 {
        for f in 1..v.len() {
            v[f][i] = v[f][i].max(v[f - 1][i] * keep);
        }
        let top = v.iter().map(|x| x[i]).fold(1e-6, f32::max);
        v.iter_mut().for_each(|x| x[i] /= top);
    }
    let hits = foley_dsp::analysis::hits(&mono, rate as f32, 0.45)
        .into_iter()
        .map(|h| fps.frame_at(Time::from_samples(h as i64, rate) + Time(100)) as usize)
        .collect();
    Keys { fps, start, levels: v.into_iter().map(|[all, low, mid, high]| Level { all, low, mid, high }).collect(), hits }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Form {
    AfterEffects,
    Blender,
    Json,
    Css,
    Csv,
}

impl Form {
    pub const ALL: [Form; 5] = [Form::AfterEffects, Form::Blender, Form::Json, Form::Css, Form::Csv];
    pub fn name(self) -> &'static str {
        match self {
            Form::AfterEffects => "After Effects",
            Form::Blender => "Blender",
            Form::Json => "JSON",
            Form::Css => "CSS animation",
            Form::Csv => "CSV",
        }
    }
    pub fn ending(self) -> &'static str {
        match self {
            Form::AfterEffects => "jsx",
            Form::Blender => "py",
            Form::Json => "json",
            Form::Css => "css",
            Form::Csv => "csv",
        }
    }
    pub fn help(self) -> &'static str {
        match self {
            Form::AfterEffects => {
                "Adds a null with sliders for volume, lows, mids and highs to the open comp. Link anything to them with the pick whip."
            }
            Form::Blender => "Adds an empty with four animated properties. Use them in drivers.",
            Form::Json => "One entry per frame, for your own code, Lottie or shaders.",
            Form::Css => "Moves the variables --volume, --low, --mid and --high in time with the sound.",
            Form::Csv => "One row per frame.",
        }
    }
}

const NAMES: [&str; 4] = ["Volume", "Low", "Mid", "High"];

impl Keys {
    fn columns(&self) -> [Vec<f32>; 4] {
        let f = |g: fn(&Level) -> f32| self.levels.iter().map(g).collect();
        [f(|l| l.all), f(|l| l.low), f(|l| l.mid), f(|l| l.high)]
    }
    fn secs(&self, frame: usize) -> f64 {
        self.start.secs() + self.fps.at(frame as i64).secs()
    }

    pub fn write(&self, form: Form) -> String {
        let list = |v: &[f32], k: f32| v.iter().map(|x| format!("{:.3}", x * k)).collect::<Vec<_>>().join(",");
        match form {
            Form::Json => {
                let [all, low, mid, high] =
                    self.columns().map(|c| c.iter().map(|v| (v * 1000.0).round() as f64 / 1000.0).collect::<Vec<_>>());
                let text = json!({ "fps": self.fps.fps(), "start": self.start.secs(), "frames": self.levels.len(), "volume": all, "low": low, "mid": mid, "high": high, "hits": self.hits });
                text.to_string()
            }
            Form::Csv => {
                let mut s = "frame,seconds,volume,low,mid,high,hit\n".to_string();
                for (i, l) in self.levels.iter().enumerate() {
                    s += &format!(
                        "{i},{:.4},{:.3},{:.3},{:.3},{:.3},{}\n",
                        self.secs(i),
                        l.all,
                        l.low,
                        l.mid,
                        l.high,
                        self.hits.contains(&i) as u8
                    );
                }
                s
            }
            Form::Css => {
                let secs = self.fps.at(self.levels.len() as i64).secs();
                let mut s = String::from("/* Use: .thing { animation: sound ");
                s += &format!("{secs:.3}s linear; transform: scale(calc(1 + var(--low) * 0.3)); }} */\n");
                for n in ["volume", "low", "mid", "high"] {
                    s += &format!("@property --{n} {{ syntax: \"<number>\"; inherits: true; initial-value: 0; }}\n");
                }
                s += "@keyframes sound {\n";
                let n = self.levels.len().max(2) - 1;
                for (i, l) in self.levels.iter().enumerate() {
                    s += &format!(
                        "  {:.3}% {{ --volume: {:.3}; --low: {:.3}; --mid: {:.3}; --high: {:.3}; }}\n",
                        i as f64 * 100.0 / n as f64,
                        l.all,
                        l.low,
                        l.mid,
                        l.high
                    );
                }
                s + "}\n"
            }
            Form::AfterEffects => {
                let mut s = String::from(
                    "// Made by Foleybench. Open a comp, then run this with File > Scripts > Run Script File.\n(function () {\n",
                );
                s +=
                    "  var comp = app.project.activeItem;\n  if (!(comp instanceof CompItem)) { alert(\"Open a comp first.\"); return; }\n";
                s += "  app.beginUndoGroup(\"Sound keyframes\");\n  var n = comp.layers.addNull();\n  n.name = \"Sound\";\n";
                s += &format!(
                    "  var start = {:.6}, frame = {:.10};\n  function times(k) {{ var t = []; for (var i = 0; i < k; i++) t.push(start + i * frame); return t; }}\n",
                    self.start.secs(),
                    1.0 / self.fps.fps()
                );
                s += "  function slider(name, v) {\n    var e = n.property(\"ADBE Effect Parade\").addProperty(\"ADBE Slider Control\");\n    e.name = name;\n    e.property(1).setValuesAtTimes(times(v.length), v);\n  }\n";
                for (name, c) in NAMES.iter().zip(self.columns()) {
                    s += &format!("  slider(\"{name}\", [{}]);\n", list(&c, 100.0));
                }
                s += &format!(
                    "  var hits = [{}];\n",
                    self.hits.iter().map(|h| format!("{:.4}", self.secs(*h))).collect::<Vec<_>>().join(",")
                );
                s + "  for (var i = 0; i < hits.length; i++) n.property(\"ADBE Marker\").setValueAtTime(hits[i], new MarkerValue(\"\"));\n  app.endUndoGroup();\n})();\n"
            }
            Form::Blender => {
                let mut s = String::from("# Made by Foleybench. Open in Blender's text editor and press Run.\nimport bpy\n\n");
                s += "empty = bpy.data.objects.new(\"Sound\", None)\nbpy.context.collection.objects.link(empty)\n";
                s += &format!("first = bpy.context.scene.frame_start + {}\ndata = {{\n", self.fps.frame_at(self.start));
                for (name, c) in NAMES.iter().zip(self.columns()) {
                    s += &format!("    \"{name}\": [{}],\n", list(&c, 1.0));
                }
                s + "}\nfor name, values in data.items():\n    empty[name] = 0.0\n    for i, v in enumerate(values):\n        empty[name] = v\n        empty.keyframe_insert(f'[\"{name}\"]', frame=first + i)\n"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_band_follows_its_own_sound() {
        let rate = 48000;
        // A low tone in the first second, a high one in the second.
        let x: Vec<f32> =
            (0..96000).map(|i| (i as f32 * if i < 48000 { 60.0 } else { 7000.0 } * std::f32::consts::TAU / 48000.0).sin() * 0.5).collect();
        let k = analyse(&x, &x, rate, FrameRate::whole(25), Time::ZERO, 0.0);
        assert!((50..=51).contains(&k.levels.len()));
        assert!(k.levels[12].low > 0.9 && k.levels[12].high < 0.4, "{:?}", k.levels[12]);
        assert!(k.levels[40].high > 0.9 && k.levels[40].low < 0.3, "{:?}", k.levels[40]);
        for f in Form::ALL {
            assert!(k.write(f).len() > 500, "{f:?}");
        }
        let v: serde_json::Value = serde_json::from_str(&k.write(Form::Json)).unwrap();
        assert_eq!(v["volume"].as_array().unwrap().len(), k.levels.len());
    }
}
