//! CLAP effects from other makers.
//!
//! Every plugin runs in a process of its own. Sound goes there and back
//! through pipes, with a fixed delay that the mixer makes up for. So the audio
//! thread never waits for a plugin, and a plugin that crashes takes nothing
//! else with it: its sound passes unchanged from then on.

mod remote;
mod worker;

pub use remote::crashed;
pub use worker::worker;

use foley_dsp::{Make, Param, Spec, Unit};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
    time::{Duration, Instant, UNIX_EPOCH},
};

/// First argument of a process that should be a worker.
pub const RUN: &str = "--plugin-run";
pub const SCAN: &str = "--plugin-scan";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Knob {
    pub id: u32,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    /// Names of the steps, for settings that have some.
    #[serde(default)]
    pub steps: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plugin {
    pub path: PathBuf,
    pub id: String,
    pub name: String,
    pub maker: String,
    pub latency: u32,
    pub knobs: Vec<Knob>,
}

/// What is known about a plugin file.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct File {
    changed: u64,
    plugins: Vec<Plugin>,
    /// Why it cannot be used.
    problem: Option<String>,
}

static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// Sets the program that is started as a worker. It has to call [`worker`]
/// when its first argument is [`RUN`] or [`SCAN`].
pub fn set_program(p: PathBuf) {
    let _ = PROGRAM.set(p);
}
fn program() -> Command {
    Command::new(PROGRAM.get().cloned().or_else(|| std::env::current_exe().ok()).unwrap_or_default())
}

/// The usual places for CLAP plugins on Linux.
pub fn folders() -> Vec<PathBuf> {
    let own = std::env::var_os("CLAP_PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default();
    let home = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".clap"));
    own.into_iter()
        .chain(home)
        .chain(["/usr/lib/clap", "/usr/local/lib/clap", "/usr/lib64/clap", "/usr/lib/x86_64-linux-gnu/clap"].map(PathBuf::from))
        .collect()
}

fn files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(list) = std::fs::read_dir(dir) else { return };
    for p in list.flatten().map(|e| e.path()) {
        if p.extension().is_some_and(|e| e == "clap") && p.is_file() {
            // Links to the same file are common.
            let real = p.canonicalize().unwrap_or(p);
            if !out.contains(&real) {
                out.push(real);
            }
        } else if p.is_dir() && depth > 0 {
            files(&p, depth - 1, out);
        }
    }
}

/// Finds plugins and makes them available as effects. Files seen before are
/// not loaded again. Returns what could not be used, and why.
pub fn scan(folders: &[PathBuf], memory: &Path) -> Vec<(PathBuf, String)> {
    let mut known: BTreeMap<PathBuf, File> =
        std::fs::read_to_string(memory).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let mut list = vec![];
    folders.iter().for_each(|f| files(f, 4, &mut list));
    known.retain(|p, _| list.contains(p));
    let mut new = false;
    for path in &list {
        let changed = std::fs::metadata(path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        if known.get(path).is_none_or(|f| f.changed != changed) {
            let (plugins, problem) = match look(path) {
                Ok(p) => (p, None),
                Err(e) => (vec![], Some(e)),
            };
            known.insert(path.clone(), File { changed, plugins, problem });
            new = true;
        }
        if let Some(f) = known.get(path) {
            f.plugins.iter().for_each(add);
        }
    }
    if new && let Ok(text) = serde_json::to_string(&known) {
        let _ = memory.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(memory, text);
    }
    known.into_iter().filter_map(|(p, f)| Some((p, f.problem?))).collect()
}

/// Loads a file in a worker and asks what is inside.
fn look(path: &Path) -> Result<Vec<Plugin>, String> {
    let mut child = program()
        .arg(SCAN)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let out = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(mut o) = out {
            let _ = std::io::Read::read_to_string(&mut o, &mut text);
        }
        text
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < Duration::from_secs(20) => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("It did not answer within 20 seconds.".into());
            }
        }
    };
    let text = reader.join().unwrap_or_default();
    if !status.success() {
        return Err(if text.trim().is_empty() { "It crashed while it was loaded.".into() } else { text.trim().into() });
    }
    serde_json::from_str(&text).map_err(|_| "Its answer could not be read.".into())
}

fn leak(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

/// Offers a plugin as an effect. Its kind is `clap:` and its CLAP id, which
/// stays the same when the file moves.
#[doc(hidden)]
pub fn add_for_test(p: &Plugin) {
    add(p);
}

fn add(p: &Plugin) {
    let kind = format!("clap:{}", p.id);
    if foley_dsp::spec(&kind).is_some() {
        return;
    }
    let params = p
        .knobs
        .iter()
        .map(|k| Param {
            id: leak(&format!("p{}", k.id)),
            name: leak(&k.name),
            min: k.min as f32,
            max: k.max as f32,
            default: k.default as f32,
            unit: Unit::None,
            log: false,
            choices: if k.steps.is_empty() {
                &[]
            } else {
                Box::leak(k.steps.iter().map(|s| leak(s)).collect::<Vec<_>>().into_boxed_slice())
            },
        })
        .collect();
    let plugin = p.clone();
    foley_dsp::register(Spec {
        kind: leak(&kind),
        name: leak(&p.name),
        group: "Plugins",
        help: leak(&format!("By {}. Runs in its own process.", if p.maker.is_empty() { "an unknown maker" } else { &p.maker })),
        params,
        presets: &[],
        side: false,
        make: Make::Other(Box::new(move |rate| Box::new(remote::Remote::new(&plugin, rate)))),
    });
}
