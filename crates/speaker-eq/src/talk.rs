//! How the window and the background part talk: one line of JSON at a time,
//! through a socket only this user can open.

use crate::model::{Band, Settings, Speaker};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

/// The number at the start is who asked. The server fills it in.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Ask {
    /// Sends the settings, and news from then on.
    Hello(#[serde(skip)] u64),
    Speaker(#[serde(skip)] u64, String, Speaker),
    Presets(#[serde(skip)] u64, BTreeMap<String, Vec<Band>>),
    /// Whoever asked before has left. The server says this by itself.
    Gone,
    Quit,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Info {
    /// What its settings are kept under.
    pub node: String,
    /// The output of the system it belongs to. Headphones in the socket of a
    /// laptop share one with its speakers.
    pub output: String,
    pub name: String,
    /// The one the system plays on.
    pub current: bool,
    /// The equaliser is in front of it.
    pub running: bool,
    /// Part of a combined output, so it only gets an equaliser while it is the
    /// one in use.
    pub shared: bool,
    /// In decibels, as set by the volume keys.
    pub volume: f32,
    pub channels: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum News {
    Settings(Settings),
    Speakers(Vec<Info>),
    Levels { node: String, input: [f32; 2], output: [f32; 2], cut: f32, bars: Vec<i16> },
}

fn place() -> std::io::Result<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_absolute());
    Ok(dir.ok_or_else(|| std::io::Error::other("XDG_RUNTIME_DIR is not set"))?.join("speaker-eq.sock"))
}

pub struct Server {
    list: Arc<Mutex<Vec<(u64, UnixStream)>>>,
}

impl Server {
    pub fn start(hear: impl Fn(Ask) + Send + Sync + 'static) -> std::io::Result<Self> {
        let path = place()?;
        if UnixStream::connect(&path).is_ok() {
            return Err(std::io::Error::other("It is running already."));
        }
        // Left over from one that did not end properly.
        let _ = std::fs::remove_file(&path);
        let door = UnixListener::bind(&path)?;
        let list: Arc<Mutex<Vec<(u64, UnixStream)>>> = Arc::default();
        let (all, hear, next) = (list.clone(), Arc::new(hear), AtomicU64::new(1));
        std::thread::spawn(move || {
            for s in door.incoming().flatten() {
                let id = next.fetch_add(1, Relaxed);
                let (all, hear) = (all.clone(), hear.clone());
                std::thread::spawn(move || {
                    let Ok(reader) = s.try_clone() else { return };
                    let _ = s.set_write_timeout(Some(Duration::from_millis(100)));
                    let mut writer = Some(s);
                    for line in BufReader::new(reader).lines() {
                        let Ok(line) = line else { break };
                        let Ok(mut ask) = serde_json::from_str::<Ask>(&line) else { continue };
                        match &mut ask {
                            Ask::Hello(i) => {
                                *i = id;
                                if let (Some(w), Ok(mut l)) = (writer.take(), all.lock()) {
                                    l.push((id, w));
                                }
                            }
                            Ask::Speaker(i, ..) | Ask::Presets(i, _) => *i = id,
                            Ask::Gone | Ask::Quit => {}
                        }
                        hear(ask);
                    }
                    if let Ok(mut l) = all.lock() {
                        l.retain(|x| x.0 != id);
                    }
                    hear(Ask::Gone);
                });
            }
        });
        Ok(Server { list })
    }

    pub fn watchers(&self) -> usize {
        self.list.lock().map_or(0, |l| l.len())
    }
    fn tell(&self, n: &News, who: impl Fn(u64) -> bool) {
        let Ok(mut text) = serde_json::to_vec(n) else { return };
        text.push(b'\n');
        if let Ok(mut l) = self.list.lock() {
            // Whoever does not listen any more is dropped.
            l.retain_mut(|(id, s)| !who(*id) || s.write_all(&text).is_ok());
        }
    }
    pub fn send(&self, n: &News) {
        self.tell(n, |_| true);
    }
    pub fn send_to(&self, id: u64, n: &News) {
        self.tell(n, |x| x == id);
    }
    pub fn send_except(&self, id: u64, n: &News) {
        self.tell(n, |x| x != id);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Ok(p) = place() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// The other end, for windows and commands.
pub struct Client {
    to: UnixStream,
}

impl Client {
    pub fn connect() -> std::io::Result<Self> {
        Ok(Client { to: UnixStream::connect(place()?)? })
    }
    pub fn ask(&mut self, a: &Ask) -> std::io::Result<()> {
        let mut text = serde_json::to_vec(a)?;
        text.push(b'\n');
        self.to.write_all(&text)
    }
    /// Gives up waiting for news after this long.
    pub fn patience(&self, d: Duration) -> std::io::Result<()> {
        self.to.set_read_timeout(Some(d))
    }
    /// Everything the service says, until it ends.
    pub fn news(&self) -> std::io::Result<impl Iterator<Item = News> + use<>> {
        let lines = BufReader::new(self.to.try_clone()?).lines();
        Ok(lines.map_while(|l| l.ok()).filter_map(|l| serde_json::from_str(&l).ok()))
    }
}
