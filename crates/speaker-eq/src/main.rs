//! Speaker EQ: an equaliser for everything your speakers play.

use speaker_eq::{
    app,
    model::{READY, sliders},
    service, start,
    talk::{Ask, Client, Info, News},
};
use std::process::ExitCode;

const HELP: &str = "\
Speaker EQ: an equaliser for everything your speakers play

  speaker-eq                       open the window
  speaker-eq on | off | toggle     switch it for the speaker in use
  speaker-eq preset NAME           load a preset, for example \"Clear voices\"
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
        [c @ ("on" | "off" | "toggle" | "status")] => command(c, ""),
        ["autostart", x @ ("on" | "off")] => start::enable(*x == "on"),
        ["preset", name] => command("preset", name),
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

fn command(what: &str, name: &str) -> Result<(), String> {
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
    let (mut settings, mut list): (_, Vec<Info>) = (None, vec![]);
    for n in c.news().map_err(text)? {
        match n {
            News::Settings(s) => settings = Some(s),
            News::Speakers(l) => list = l,
            News::Levels { .. } => {}
        }
        // The system tells which speaker is in use a moment after the start.
        if settings.is_some() && list.iter().any(|s| s.current) {
            break;
        }
    }
    let settings = settings.ok_or("The background part ended.")?;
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
    c.ask(&Ask::Speaker(0, now.node.clone(), s)).map_err(text)
}
