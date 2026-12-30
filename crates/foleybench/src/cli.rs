//! The command line. Without a command, the app opens.

use crate::{app::App, session::RATE, settings::Settings};
use eframe::egui;
use foley_core::*;
use foley_dsp::synth::{Sound, make};
use foley_engine::{Render, device, loudness, player, render};
use foley_media::{Format, Pool, Quality, Source, write};
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const HELP: &str = "\
Foleybench puts sound to motion graphics.

  foleybench [PROJECT or FILES]          open the app
  foleybench render PROJECT -o FILE      write the mix (wav, flac, mp3, m4a, opus, ogg, aiff)
      --lufs N                           reach this loudness, for example -14
      --video                            put the mix into a copy of the project's video
      --bits 16|24|32   --kbps N         quality
  foleybench stems PROJECT -o FOLDER     write every track by itself
  foleybench measure FILE...             loudness and peak of sound files
  foleybench inspect PROJECT             what is in a project
  foleybench make SOUND -o FILE          make a sound; without a name, list them
      --seconds N --pitch 0..1 --bright 0..1 --peak 0..1 --room 0..1 --seed N
  foleybench demo FOLDER                 write a sample project
  foleybench outputs                     list sound outputs
  foleybench play FILE [--output ID] [--volume PERCENT]
  foleybench --version | --help
";

struct Args(Vec<String>);

impl Args {
    fn flag(&mut self, name: &str) -> bool {
        let at = self.0.iter().position(|a| a == name);
        at.map(|i| self.0.remove(i)).is_some()
    }
    fn value(&mut self, name: &str) -> Result<Option<String>, String> {
        let Some(i) = self.0.iter().position(|a| a == name) else { return Ok(None) };
        self.0.remove(i);
        if i < self.0.len() { Ok(Some(self.0.remove(i))) } else { Err(format!("{name} needs a value")) }
    }
    fn number(&mut self, name: &str) -> Result<Option<f64>, String> {
        self.value(name)?.map(|v| v.parse().map_err(|_| format!("{name} needs a number, not {v}"))).transpose()
    }
    fn end(&self, max: usize) -> Result<(), String> {
        match self.0.iter().find(|a| a.starts_with("--")) {
            Some(a) => Err(format!("{a} is not known. See foleybench --help")),
            None if self.0.len() > max => Err(format!("{} is too much", self.0[max])),
            None => Ok(()),
        }
    }
    fn file(&self) -> Result<PathBuf, String> {
        self.0.first().map(PathBuf::from).ok_or("A file is needed. See foleybench --help".into())
    }
}

pub fn run() -> ExitCode {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    let done = match a.first().map(|s| s.as_str()) {
        Some("--help" | "-h" | "help") => {
            print!("{HELP}");
            Ok(())
        }
        Some("--version" | "-V") => {
            println!("foleybench {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some(c @ ("render" | "stems" | "measure" | "inspect" | "make" | "demo" | "outputs" | "play")) => {
            let c = c.to_string();
            a.remove(0);
            command(&c, Args(a))
        }
        Some(x) if x.starts_with('-') => Err(format!("{x} is not known. See foleybench --help")),
        _ => window(a),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("foleybench: {e}");
            ExitCode::FAILURE
        }
    }
}

fn window(files: Vec<String>) -> Result<(), String> {
    let files: Vec<PathBuf> = files.iter().map(|f| std::path::absolute(f).unwrap_or(f.into())).collect();
    if let Some(f) = files.iter().find(|f| !f.exists()) {
        return Err(format!("{} does not exist", f.display()));
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icon-256.png")).map_err(|e| e.to_string())?;
    let viewport = egui::ViewportBuilder::default()
        .with_title("Foleybench")
        .with_app_id("foleybench")
        .with_inner_size([1440.0, 860.0])
        .with_min_inner_size([860.0, 520.0])
        .with_icon(icon)
        .with_drag_and_drop(true);
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    let settings = Settings::load();
    eframe::run_native(
        "foleybench",
        options,
        Box::new(|cc| {
            let mut app = App::new(&cc.egui_ctx, settings, false, files);
            app.listen(cc);
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| format!("The window could not be opened: {e}"))
}

fn show(l: &loudness::Loudness) -> String {
    format!("{:>7.1} LUFS   range {:>4.1} LU   true peak {:>6.1} dBTP", l.integrated, l.range, l.true_peak)
}

fn open(path: &Path) -> Result<(Project, Pool), String> {
    let p = load(path).map_err(|e| e.to_string())?;
    let mut pool = Pool::new(RATE, || {});
    p.media.values().for_each(|m| pool.request(&m.path));
    for (_, e) in pool.wait() {
        eprintln!("warning: {e}");
    }
    Ok((p, pool))
}

fn command(name: &str, mut a: Args) -> Result<(), String> {
    match name {
        "outputs" => {
            for d in device::outputs() {
                println!("{}\n    {}", d.name, d.id);
            }
            Ok(())
        }
        "measure" => {
            a.end(usize::MAX)?;
            a.file()?;
            for f in &a.0 {
                let s = Source::load(Path::new(f), RATE).map_err(|e| e.to_string())?;
                let l = loudness::measure(&s.pcm.l, s.pcm.right(), RATE).ok_or("This could not be measured")?;
                println!("{}   {f}", show(&l));
            }
            Ok(())
        }
        "inspect" => {
            a.end(1)?;
            let p = load(&a.file()?).map_err(|e| e.to_string())?;
            println!("{}: {} at {} fps, {} markers", p.name, p.fps.timecode(p.end()), p.fps.label(), p.markers.len());
            for t in p.tracks.iter().chain([&p.master]) {
                let fx: Vec<&str> = t.effects.iter().map(|e| e.kind.as_str()).collect();
                println!("  {:<20} {:>6.1} dB   {:>3} clips   {}", t.name, t.gain_db, t.clips.len(), fx.join(", "));
            }
            for m in p.media.values() {
                println!("  {} {}", if m.path.exists() { "       " } else { "missing" }, m.path.display());
            }
            Ok(())
        }
        "make" => {
            let out = a.value("-o")?;
            let mut set = |n: &str, v: &mut f32| a.number(n).map(|x| x.map(|x| *v = x as f32));
            let (mut secs, mut pitch, mut bright, mut peak, mut space, mut seed) =
                (f32::NAN, f32::NAN, f32::NAN, f32::NAN, f32::NAN, f32::NAN);
            for (n, v) in [
                ("--seconds", &mut secs),
                ("--pitch", &mut pitch),
                ("--bright", &mut bright),
                ("--peak", &mut peak),
                ("--room", &mut space),
                ("--seed", &mut seed),
            ] {
                set(n, v)?;
            }
            a.end(1)?;
            let Some(kind) = a.0.first() else {
                Sound::ALL.iter().for_each(|s| println!("{:<16} {}", s.name(), s.group()));
                return Ok(());
            };
            let mut r = Sound::ALL
                .iter()
                .find(|s| s.name().eq_ignore_ascii_case(kind))
                .map(|s| s.recipe())
                .ok_or(format!("No sound is called {kind}"))?;
            for (v, to) in [(secs, &mut r.secs), (pitch, &mut r.pitch), (bright, &mut r.bright), (peak, &mut r.peak), (space, &mut r.space)]
            {
                if v.is_finite() {
                    *to = v;
                }
            }
            if seed.is_finite() {
                r.seed = seed as u64;
            }
            let path = PathBuf::from(out.ok_or("Say where to put it, with -o FILE")?);
            let f = Format::from_path(&path).ok_or("The file name needs a known ending, such as .wav")?;
            let (l, rr) = make(&r, RATE);
            write(&path, &l, &rr, RATE, f, Quality::default()).map_err(|e| e.to_string())
        }
        "render" | "stems" => {
            let out = PathBuf::from(a.value("-o")?.ok_or("Say where to put it, with -o")?);
            let lufs = a.number("--lufs")?;
            let mut q = Quality::default();
            if let Some(b) = a.number("--bits")? {
                if ![16.0, 24.0, 32.0].contains(&b) {
                    return Err("--bits can be 16, 24 or 32".into());
                }
                q.bits = b as u16;
            }
            if let Some(k) = a.number("--kbps")? {
                q.kbps = k as u32;
            }
            let video = a.flag("--video");
            a.end(1)?;
            let (p, mut pool) = open(&a.file()?)?;
            let began = Instant::now();
            if name == "stems" {
                std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
                for (i, t) in p.tracks.iter().enumerate().filter(|(_, t)| !t.clips.is_empty()) {
                    let o =
                        Render { range: Some((Time::ZERO, p.end())), tail: false, only: Some(vec![t.id]), target: None, skip_master: true };
                    let r = render(&p, &mut pool, &o, |_| true).ok_or("Stopped")?;
                    let f = out.join(format!("{:02} {}.wav", i + 1, t.name.replace('/', "_")));
                    write(&f, &r.l, &r.r, r.rate, Format::Wav, q).map_err(|e| e.to_string())?;
                    println!("{}", f.display());
                }
                return Ok(());
            }
            let vid = if video { Some(p.video.clone().ok_or("This project has no video")?) } else { None };
            let o = Render {
                range: vid.as_ref().map(|v| (v.start, v.start + v.len)),
                tail: vid.is_none(),
                target: lufs.map(|l| (l, -1.0)),
                ..Render::default()
            };
            let r = render(&p, &mut pool, &o, |_| true).ok_or("Stopped")?;
            match vid {
                Some(v) => foley_media::mux(&v.path, &r.l, &r.r, r.rate, &out, q),
                None => {
                    write(&out, &r.l, &r.r, r.rate, Format::from_path(&out).ok_or("The file name needs a known ending, such as .wav")?, q)
                }
            }
            .map_err(|e| e.to_string())?;
            let secs = r.l.len() as f64 / r.rate as f64;
            if let Some(l) = r.loudness {
                println!("{}", show(&l));
            }
            println!("{}: {secs:.1} s of sound in {:.1} s", out.display(), began.elapsed().as_secs_f64());
            Ok(())
        }
        "demo" => {
            a.end(1)?;
            let dir = std::path::absolute(a.file()?).map_err(|e| e.to_string())?;
            let mut s = crate::session::Session::new(Settings::default(), true, Arc::new(|| ()));
            crate::demo::fill(&mut s, &dir.join("sounds"));
            let file = dir.join("Logo reveal.foley");
            save(s.project(), &file).map_err(|e| e.to_string())?;
            println!("{}", file.display());
            Ok(())
        }
        "play" => {
            let id = a.value("--output")?;
            let v = a.number("--volume")?.unwrap_or(100.0);
            a.end(1)?;
            let path = a.file()?;
            play(&path, id.as_deref(), v as f32 / 100.0)
        }
        _ => Err(format!("{name} is not known")),
    }
}

fn play(path: &Path, id: Option<&str>, volume: f32) -> Result<(), String> {
    let (p, mut pool) = if path.extension().is_some_and(|e| e == "foley") {
        open(path)?
    } else {
        let s = Source::load(path, RATE).map_err(|e| e.to_string())?;
        let mut p = Project::default();
        let len = Time::from_samples(s.pcm.len() as i64, RATE);
        let m = p.add_media(Media {
            path: path.into(),
            name: String::new(),
            len,
            channels: 2,
            rate: RATE,
            hash: String::new(),
            credit: String::new(),
        });
        let t = p.tracks[0].id;
        p.place(t, m, Time::ZERO);
        let mut pool = Pool::new(RATE, || {});
        pool.put(path, Arc::new(s));
        (p, pool)
    };
    let (player, mut ctl) = player(RATE);
    // Volume moves like other volume controls: half way is much quieter than half.
    ctl.volume(volume.clamp(0.0, 1.0).powi(3));
    ctl.send(foley_engine::Builder::default().build(&p, &mut pool, true).0);
    let out = device::Output::open(id, Arc::new(Mutex::new(player)), RATE, None).map_err(|e| e.to_string())?;
    ctl.play(0);
    let end = p.end();
    let started = Instant::now();
    let mut top = 0f32;
    while started.elapsed() < Duration::from_secs_f64(end.secs() + 2.0) {
        std::thread::sleep(Duration::from_millis(20));
        top = top.max(ctl.last.map_or(0.0, |r| r.load));
        if ctl.heard().is_some_and(|(pos, _)| Time::from_samples(pos, RATE) > end) {
            break;
        }
    }
    println!(
        "{}: {:.1} s played, {} dropouts, at most {:.0} % of the time used",
        out.info.name,
        started.elapsed().as_secs_f64(),
        out.dropouts(),
        top * 100.0
    );
    Ok(())
}
