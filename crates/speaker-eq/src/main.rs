//! Speaker EQ: an equaliser for everything your speakers play.

use speaker_eq::{
    app, measure,
    model::{READY, Settings, Speaker, sliders, write_apo},
    service, start,
    talk::{Ask, Client, Info, News},
};
use std::process::ExitCode;

const HELP: &str = "\
Speaker EQ: an equaliser for everything your speakers play

  speaker-eq                       open the window
  speaker-eq on | off | toggle     switch it for the speaker in use
  speaker-eq preset NAME           load a preset, for example \"Clear voices\"
  speaker-eq next                  load the next preset
  speaker-eq save FILE             write the curve as a file for Equalizer APO
  speaker-eq measure               hear the speaker in use with the microphone,
                                   and suggest a curve as a preset
      --check                      only listen, with the equaliser as it is
      --level 0..1                 play more quietly
      --mic FILE                   calibration of a measuring microphone
      --save FILE                  write down what was heard, as CSV
  speaker-eq status                what is on, and which presets there are
  speaker-eq autostart on | off    start it at every login, or not
  speaker-eq stop                  stop the background part
  speaker-eq --service             run the background part here
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(|a| a.as_str()).collect();
    let done = match words.as_slice() {
        [] => app::window(),
        ["--service"] => service::run().map_err(|e| e.to_string()),
        ["--help" | "-h" | "help"] => {
            print!("{HELP}");
            Ok(())
        }
        ["--version" | "-V"] => {
            println!("speaker-eq {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ["stop"] => match Client::connect() {
            Ok(mut c) => c.ask(&Ask::Quit).map_err(|e| e.to_string()),
            Err(_) => Err("It is not running.".into()),
        },
        [c @ ("on" | "off" | "toggle" | "status" | "next")] => command(c, ""),
        ["save", file] => command("save", file),
        ["autostart", x @ ("on" | "off")] => start::enable(*x == "on"),
        ["preset", name] => command("preset", name),
        ["measure", rest @ ..] => measure(rest),
        _ => Err(format!("This is not known. See below.\n\n{HELP}")),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("speaker-eq: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Connects, and hears the settings and which speakers there are.
fn connect() -> Result<(Client, Settings, Vec<Info>), String> {
    start::service()?;
    let mut tries = 0;
    let mut c = loop {
        match Client::connect() {
            Ok(c) => break c,
            Err(e) if tries > 60 => return Err(format!("The background part does not answer: {e}")),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
        tries += 1;
    };
    let text = |e: std::io::Error| e.to_string();
    c.ask(&Ask::Hello(0)).map_err(text)?;
    // Without a session manager, nobody ever says which speaker is in use.
    let wait = std::time::Duration::from_secs(2);
    c.patience(wait).map_err(text)?;
    let begun = std::time::Instant::now();
    let (mut settings, mut list): (_, Vec<Info>) = (None, vec![]);
    for n in c.news().map_err(text)? {
        match n {
            News::Settings(s) => settings = Some(s),
            News::Speakers(l) => list = l,
            News::Levels { .. } => {}
        }
        // The system tells which speaker is in use a moment after the start.
        if settings.is_some() && (list.iter().any(|s| s.current) || begun.elapsed() > wait) {
            break;
        }
    }
    Ok((c, settings.ok_or("The background part ended.")?, list))
}

fn measure(args: &[&str]) -> Result<(), String> {
    let (mut level, mut check, mut mic, mut save) = (1.0f32, false, None, None);
    let mut a = args.iter();
    while let Some(x) = a.next() {
        match *x {
            "--check" => check = true,
            "--level" => {
                let v = a.next().and_then(|v| v.parse().ok()).filter(|v| (0.0..=1.0).contains(v));
                level = v.ok_or("--level needs a number from 0 to 1")?;
            }
            "--mic" => {
                let f = a.next().ok_or("--mic needs a file")?;
                let text = std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?;
                mic = Some(measure::calibration(&text).ok_or(format!("{f} has no lines with a pitch and a level"))?);
            }
            "--save" => save = Some(*a.next().ok_or("--save needs a file")?),
            x => return Err(format!("{x} is not known. See speaker-eq --help")),
        }
    }
    let (mut c, settings, list) = connect()?;
    let now = list.iter().find(|s| s.current).ok_or("No speaker is in use.")?;
    let s = settings.speakers.get(&now.node).cloned().unwrap_or_default();
    let text = |e: std::io::Error| e.to_string();
    // It has to be heard as it is.
    let hide = s.on && !check;
    if hide {
        c.ask(&Ask::Speaker(0, now.node.clone(), Speaker { skip: true, ..s.clone() })).map_err(text)?;
    }
    println!("{} plays a rising tone three times. Put the microphone where you listen, and stay quiet.", now.name);
    let mut last = None;
    let heard = measure::listen(&now.output, None, level, |step, _| {
        if last.replace(step) != Some(step) {
            match step {
                measure::Step::Tone(i) => println!("  Tone {} of {}", i + 1, measure::PLACES),
                measure::Step::Move(_) => println!("  Now move the microphone a hand's width."),
            }
        }
        true
    });
    if hide {
        c.ask(&Ask::Speaker(0, now.node.clone(), s)).map_err(text)?;
    }
    let mut heard = heard?;
    if let Some(m) = mic {
        heard.correct(&m);
    }
    if let Some(f) = save {
        let row = |i: usize| format!("{:.1},{:.2},{}\n", measure::pitch(i), heard.db[i], heard.clear[i] as u8);
        let rows: String = (0..measure::POINTS).map(row).collect();
        std::fs::write(f, format!("hz,db,clear\n{rows}")).map_err(|e| format!("{f}: {e}"))?;
    }
    let (low, high) = heard.range();
    println!("It plays from about {low:.0} to {high:.0} Hz.");
    if check {
        println!("Unevenness: {:.1} dB", heard.uneven(&[]));
        return Ok(());
    }
    let bands = heard.suggest();
    println!("Unevenness: {:.1} dB now, about {:.1} dB with these points:", heard.uneven(&[]), heard.uneven(&bands));
    for b in &bands {
        println!("  {:>6.0} Hz  {:>+5.1} dB  Q {:.2}", b.hz, b.db, b.q);
    }
    let mut presets = settings.presets;
    let name = format!("{} (measured)", now.name);
    presets.insert(name.clone(), bands);
    c.ask(&Ask::Presets(0, presets)).map_err(text)?;
    println!("Saved as a preset. To use it: speaker-eq preset \"{name}\"");
    Ok(())
}

fn command(what: &str, name: &str) -> Result<(), String> {
    let (mut c, settings, list) = connect()?;
    if what == "status" {
        for i in &list {
            let s = settings.speakers.get(&i.node).cloned().unwrap_or_default();
            let sign = if i.current { "*" } else { " " };
            println!("{sign} {:<44} {}   {}", i.name, if s.on { "on " } else { "off" }, s.preset.as_deref().unwrap_or("own settings"));
        }
        let names: Vec<&str> = settings.presets.keys().map(|k| k.as_str()).chain(READY.iter().map(|r| r.0)).collect();
        println!("\nPresets: {}", names.join(", "));
        return Ok(());
    }
    let now = list.iter().find(|s| s.current).ok_or("No speaker is in use.")?;
    let mut s = settings.speakers.get(&now.node).cloned().unwrap_or_default();
    if what == "save" {
        std::fs::write(name, write_apo(&s)).map_err(|e| format!("{name}: {e}"))?;
        println!("Saved the curve of {} as {name}", now.name);
        return Ok(());
    }
    let names: Vec<String> = settings.presets.keys().cloned().chain(READY.iter().map(|r| r.0.to_string())).collect();
    // After the last one comes the first again.
    let after = names.iter().position(|n| Some(n) == s.preset.as_ref()).map_or(0, |i| (i + 1) % names.len());
    let name = if what == "next" { names[after].as_str() } else { name };
    match what {
        "on" => s.on = true,
        "off" => s.on = false,
        "toggle" => s.on ^= true,
        _ => {
            let own = settings.presets.iter().find(|p| p.0.eq_ignore_ascii_case(name)).map(|p| (p.0.clone(), p.1.clone()));
            let ready = READY.iter().find(|r| r.0.eq_ignore_ascii_case(name)).map(|r| (r.0.to_string(), sliders(r.2)));
            let (name, bands) = own.or(ready).ok_or(format!("There is no preset called {name}. \"speaker-eq status\" lists them."))?;
            (s.bands, s.preset, s.on) = (bands, Some(name), true);
        }
    }
    println!("{}: {}", now.name, if s.on { s.preset.clone().unwrap_or("on".into()) } else { "off".into() });
    c.ask(&Ask::Speaker(0, now.node.clone(), s)).map_err(|e| e.to_string())
}
