//! Racks to start from: ready-made ones, and those the user saved.

use crate::settings::data_dir;
use foley_core::Effect;
use std::path::PathBuf;

type Step = (&'static str, f32, &'static [(&'static str, f32)]);

/// Name, what it is for, and its effects with mix and settings.
pub const READY: &[(&str, &str, &[Step])] = &[
    (
        "Voice-over",
        "Clear and even speech, from rumble to S sounds",
        &[
            ("eq", 1.0, &[("t1", 4.0), ("f1", 85.0), ("f3", 300.0), ("g3", -3.0), ("f6", 4200.0), ("g6", 2.5), ("g7", 1.5)]),
            ("compressor", 1.0, &[("threshold", -24.0), ("ratio", 3.0), ("attack", 8.0), ("release", 110.0), ("makeup", 5.0)]),
            ("deess", 1.0, &[("range", 7.0)]),
        ],
    ),
    (
        "Voice in a noisy room",
        "Noise reduction first, then speech",
        &[
            ("denoise", 1.0, &[("amount", 14.0), ("sense", 2.0)]),
            ("eq", 1.0, &[("t1", 4.0), ("f1", 100.0), ("f3", 350.0), ("g3", -4.0), ("f6", 4000.0), ("g6", 3.0)]),
            ("compressor", 1.0, &[("threshold", -26.0), ("ratio", 3.0), ("makeup", 6.0)]),
        ],
    ),
    (
        "Bigger impact",
        "Sharper, heavier and wider hits",
        &[
            ("transient", 1.0, &[("attack", 5.0), ("sustain", 3.0)]),
            ("eq", 1.0, &[("f2", 65.0), ("g2", 5.0), ("f3", 380.0), ("g3", -3.5), ("f7", 8000.0), ("g7", 2.0)]),
            ("saturate", 0.45, &[("drive", 10.0)]),
            ("width", 1.0, &[("width", 1.35), ("mono", 130.0)]),
        ],
    ),
    (
        "Crisp interface clicks",
        "Short, bright and out of the way of everything else",
        &[
            ("transient", 1.0, &[("attack", 6.0), ("sustain", -12.0)]),
            ("eq", 1.0, &[("t1", 4.0), ("f1", 350.0), ("f6", 5500.0), ("g6", 3.0)]),
        ],
    ),
    (
        "Flying whoosh",
        "Movement and space for passes",
        &[
            ("flanger", 0.35, &[("rate", 0.15), ("depth", 0.9), ("back", 0.6)]),
            ("width", 1.0, &[("width", 1.5), ("mono", 150.0)]),
            ("reverb", 0.18, &[("size", 0.9), ("decay", 1.6)]),
        ],
    ),
    (
        "Phone call",
        "A voice at the other end of the line",
        &[
            ("speaker", 1.0, &[("type", 0.0), ("drive", 6.0), ("noise", 0.2)]),
            ("compressor", 1.0, &[("threshold", -28.0), ("ratio", 6.0), ("makeup", 6.0)]),
        ],
    ),
    (
        "Memory",
        "Far away and soft, for flashbacks",
        &[
            ("filter", 1.0, &[("type", 0.0), ("cutoff", 2200.0)]),
            ("chorus", 0.4, &[("rate", 0.3), ("depth", 0.5)]),
            ("reverb", 0.55, &[("size", 1.6), ("decay", 5.0), ("damp", 3000.0)]),
        ],
    ),
    (
        "Master for the web",
        "Gentle glue and a safe ceiling. Put it on the master",
        &[
            ("eq", 1.0, &[("t1", 4.0), ("f1", 28.0), ("g7", 1.0)]),
            (
                "compressor",
                1.0,
                &[
                    ("threshold", -14.0),
                    ("ratio", 1.8),
                    ("knee", 12.0),
                    ("attack", 30.0),
                    ("release", 220.0),
                    ("listen", 90.0),
                    ("makeup", 1.0),
                ],
            ),
            ("limiter", 1.0, &[("ceiling", -1.0), ("release", 90.0)]),
        ],
    ),
];

pub fn build(steps: &[Step]) -> Vec<Effect> {
    let one = |(kind, mix, set): &Step| Effect {
        id: 0,
        kind: kind.to_string(),
        on: true,
        mix: *mix,
        params: set.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        side: None,
        file: None,
    };
    steps.iter().map(one).collect()
}

fn dir() -> PathBuf {
    data_dir().join("chains")
}

/// Names of saved chains.
pub fn saved() -> Vec<String> {
    let list = std::fs::read_dir(dir()).into_iter().flatten().flatten();
    let mut v: Vec<String> = list
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| Some(p.file_stem()?.to_string_lossy().to_string()))
        .collect();
    v.sort();
    v
}
pub fn load(name: &str) -> Option<Vec<Effect>> {
    serde_json::from_str(&std::fs::read_to_string(dir().join(format!("{name}.json"))).ok()?).ok()
}
pub fn save(name: &str, list: &[Effect]) -> Result<(), String> {
    let name: String = name.trim().chars().filter(|c| !c.is_control() && *c != '/').take(60).collect();
    if name.is_empty() || name.starts_with('.') {
        return Err("The chain needs a name.".into());
    }
    std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    // A side-chain points at a track of this project, which means nothing elsewhere.
    let list: Vec<Effect> = list.iter().map(|e| Effect { side: None, ..e.clone() }).collect();
    let text = serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?;
    std::fs::write(dir().join(format!("{name}.json")), text).map_err(|e| e.to_string())
}
pub fn forget(name: &str) {
    let _ = std::fs::remove_file(dir().join(format!("{name}.json")));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_chains_use_real_effects_and_settings() {
        for (name, _, steps) in READY {
            for e in build(steps) {
                let s = foley_dsp::spec(&e.kind).unwrap_or_else(|| panic!("{name}: no effect {}", e.kind));
                for (k, v) in &e.params {
                    let p = &s.params[s.index(k).unwrap_or_else(|| panic!("{name}: {} has no {k}", e.kind))];
                    assert!((p.min..=p.max).contains(v), "{name}: {k} out of range");
                }
            }
        }
    }
}
