//! Starting the background part, now or at every login.

use crate::talk::{Ask, Client};
use std::{
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

const UNIT: &str = "speaker-eq.service";

fn unit() -> PathBuf {
    let dir = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    dir.unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")).join("systemd/user").join(UNIT)
}

fn systemctl(args: &[&str]) -> Result<(), String> {
    let out = Command::new("systemctl").arg("--user").args(args).output().map_err(|e| format!("systemctl: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

/// Whether the system is too old to put a filter in front of a speaker.
pub fn too_old() -> bool {
    let out = Command::new("wireplumber").arg("--version").output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    text.contains("libwireplumber 0.4") || text.contains("libwireplumber 0.3")
}

pub fn enabled() -> bool {
    unit().exists() && systemctl(&["is-enabled", "--quiet", UNIT]).is_ok()
}

/// Starts the background part, unless it is running.
pub fn service() -> Result<(), String> {
    if Client::connect().is_ok() {
        return Ok(());
    }
    if enabled() {
        return systemctl(&["restart", UNIT]);
    }
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut c = Command::new(me);
    c.arg("--service").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // In a group of its own, so closing a terminal does not end it.
    c.process_group(0).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Whether it starts at login from now on.
pub fn enable(on: bool) -> Result<(), String> {
    let file = unit();
    // systemd has to look after the running one too.
    if let Ok(mut c) = Client::connect() {
        let _ = c.ask(&Ask::Quit);
        for _ in 0..50 {
            if Client::connect().is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }
    if !on {
        systemctl(&["disable", "--now", UNIT])?;
        std::fs::remove_file(&file).map_err(|e| e.to_string())?;
        systemctl(&["daemon-reload"])?;
        return service();
    }
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let text = format!(
        "[Unit]\nDescription=Speaker EQ, an equaliser for everything the speakers play\nAfter=pipewire.service wireplumber.service\nPartOf=pipewire.service\n\n[Service]\nExecStart=\"{}\" --service\nRestart=on-failure\nRestartSec=2\n\n[Install]\nWantedBy=default.target\n",
        me.display().to_string().replace('%', "%%")
    );
    std::fs::create_dir_all(file.parent().unwrap_or(&file)).map_err(|e| e.to_string())?;
    std::fs::write(&file, text).map_err(|e| e.to_string())?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "--now", UNIT])
}
