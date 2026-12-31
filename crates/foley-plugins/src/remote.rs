//! The side of a plugin that lives in the mixer.

use crate::{Plugin, RUN, program};
use foley_dsp::{BLOCK, Fx, Line, Side};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::{
    io::{ErrorKind, Read, Write},
    os::fd::AsFd,
    process::{Child, ChildStdin, ChildStdout, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

/// How long the plugin has for its answer. Longer than any usual sound card
/// buffer, because a whole buffer is made at once.
const WAIT: usize = 4096;
/// Samples sent in one go.
pub const PACKET: usize = BLOCK;

/// How a worker's greeting begins.
pub const HELLO: [u8; 4] = *b"FOLY";

struct Status {
    name: String,
    dead: AtomicBool,
}

static ALL: Mutex<Vec<Arc<Status>>> = Mutex::new(vec![]);

/// Names of plugins that crashed since the last call.
pub fn crashed() -> Vec<String> {
    let Ok(mut all) = ALL.lock() else { return vec![] };
    let gone: Vec<String> = all.iter().filter(|s| s.dead.load(Relaxed)).map(|s| s.name.clone()).collect();
    // Whoever is held here only has been dropped by its effect.
    all.retain(|s| !s.dead.load(Relaxed) && Arc::strong_count(s) > 1);
    gone
}

pub struct Remote {
    child: Option<Child>,
    to: Option<ChildStdin>,
    from: Option<ChildStdout>,
    status: Arc<Status>,
    ids: Vec<u32>,
    vals: Vec<f32>,
    /// The sound without the plugin, for whenever there is no answer.
    dry: [Line; 2],
    /// Answers that arrived but are not due yet.
    ring: Vec<[f32; 2]>,
    read: usize,
    have: usize,
    /// The plugin is loaded and says how late it is.
    ready: Option<usize>,
    /// Samples to go before the first answer is due.
    lead: usize,
    /// Samples that were sent and have not come back.
    away: usize,
    /// How many of those are of no use any more.
    late: usize,
    /// The beginning of a sample that arrived in part.
    part: [u8; 8],
    part_len: usize,
    latency: usize,
    offline: bool,
}

impl Remote {
    pub fn new(p: &Plugin, rate: f32) -> Self {
        let args = [RUN.as_ref(), p.path.as_os_str(), p.id.as_ref(), rate.to_string().as_ref()].map(|a: &std::ffi::OsStr| a.to_owned());
        let mut child = program().args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok();
        let (to, from) = child.as_mut().map_or((None, None), |c| (c.stdin.take(), c.stdout.take()));
        for fd in to.iter().map(|t| t.as_fd()).chain(from.iter().map(|f| f.as_fd())) {
            let _ = rustix::fs::fcntl_setfl(fd, rustix::fs::OFlags::NONBLOCK);
            // Room for more than two seconds, so a short hiccup is survived.
            let _ = rustix::pipe::fcntl_setpipe_size(fd, 1 << 20);
        }
        let status = Arc::new(Status { name: p.name.clone(), dead: AtomicBool::new(child.is_none()) });
        if let Ok(mut a) = ALL.lock() {
            a.push(status.clone());
        }
        let latency = WAIT + p.latency as usize;
        Remote {
            child,
            to,
            from,
            status,
            ids: p.knobs.iter().map(|k| k.id).collect(),
            vals: vec![f32::NAN; p.knobs.len()],
            dry: [Line::new(latency + PACKET), Line::new(latency + PACKET)],
            ring: vec![[0.0; 2]; WAIT * 4],
            read: 0,
            have: 0,
            ready: None,
            lead: 0,
            away: 0,
            late: 0,
            part: [0; 8],
            part_len: 0,
            latency,
            offline: false,
        }
    }

    fn dead(&self) -> bool {
        self.status.dead.load(Relaxed)
    }
    fn die(&self) {
        self.status.dead.store(true, Relaxed);
    }

    fn send(&mut self, data: &[u8]) {
        let Some(to) = &mut self.to else { return self.die() };
        let mut rest = data;
        while !rest.is_empty() {
            match to.write(rest) {
                Ok(n) if n > 0 => rest = &rest[n..],
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock && self.offline => {
                    let mut fds = [PollFd::new(&*to, PollFlags::OUT)];
                    if poll(&mut fds, Some(&Timespec { tv_sec: 10, tv_nsec: 0 })).unwrap_or(0) == 0 {
                        return self.die();
                    }
                }
                // It has not taken anything for seconds, so it hangs.
                _ => return self.die(),
            }
        }
    }

    fn tell(&mut self, i: usize) {
        let mut m = [0u8; 13];
        m[0] = b'P';
        m[1..5].copy_from_slice(&self.ids[i].to_le_bytes());
        m[5..].copy_from_slice(&(self.vals[i] as f64).to_le_bytes());
        self.send(&m);
    }

    /// Takes in what has arrived. With `wait`, sleeps until there is something.
    fn receive(&mut self, wait: bool) {
        let mut buf = [0u8; 4096];
        if wait && let Some(from) = &self.from {
            let mut fds = [PollFd::new(from, PollFlags::IN)];
            // Loading a large plugin takes a while the first time.
            if poll(&mut fds, Some(&Timespec { tv_sec: 30, tv_nsec: 0 })).unwrap_or(0) == 0 {
                return self.die();
            }
        }
        loop {
            let Some(from) = &mut self.from else { return self.die() };
            let room = (self.ring.len() - self.have) * 8;
            let n = buf.len().min(room.saturating_sub(8));
            if n == 0 {
                return;
            }
            match from.read(&mut buf[..n]) {
                Ok(0) => return self.die(),
                Ok(k) => {
                    for b in &buf[..k] {
                        self.part[self.part_len] = *b;
                        self.part_len += 1;
                        if self.part_len == 8 {
                            self.part_len = 0;
                            self.take(self.part);
                        }
                    }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => return,
                Err(_) => return self.die(),
            }
        }
    }

    /// One sample from the plugin, or its greeting.
    fn take(&mut self, p: [u8; 8]) {
        let (a, b) = ([p[0], p[1], p[2], p[3]], [p[4], p[5], p[6], p[7]]);
        if self.ready.is_none() {
            if a != HELLO {
                return self.die();
            }
            self.ready = Some(u32::from_le_bytes(b) as usize);
            self.lead = self.first();
            return;
        }
        self.away = self.away.saturating_sub(1);
        if self.late > 0 {
            self.late -= 1;
            return;
        }
        let at = (self.read + self.have) % self.ring.len();
        self.ring[at] = [a, b].map(f32::from_le_bytes).map(|v| if v.is_finite() { v.clamp(-32.0, 32.0) } else { 0.0 });
        self.have += 1;
    }

    /// When the first answer is due, so that the whole delay is as promised.
    fn first(&self) -> usize {
        self.latency.saturating_sub(self.ready.unwrap_or(0))
    }
}

impl Fx for Remote {
    fn set(&mut self, i: usize, v: f32) {
        // Every edit sets every value again, so only changes are sent.
        if self.vals.get(i).is_none_or(|old| *old == v) {
            return;
        }
        self.vals[i] = v;
        if self.ready.is_some() && !self.dead() {
            self.tell(i);
        }
    }

    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        let n = l.len();
        for i in 0..n {
            self.dry[0].push(l[i]);
            self.dry[1].push(r[i]);
        }
        if self.ready.is_none() && !self.dead() {
            self.receive(false);
            while self.offline && self.ready.is_none() && !self.dead() {
                self.receive(true);
            }
            if self.ready.is_some() {
                for i in 0..self.vals.len() {
                    if !self.vals[i].is_nan() {
                        self.tell(i);
                    }
                }
            }
        }
        if self.ready.is_some() && !self.dead() {
            let mut m = [0u8; 5 + PACKET * 8];
            m[0] = b'A';
            m[1..5].copy_from_slice(&(n as u32).to_le_bytes());
            for i in 0..n {
                m[5 + i * 8..][..4].copy_from_slice(&l[i].to_le_bytes());
                m[9 + i * 8..][..4].copy_from_slice(&r[i].to_le_bytes());
            }
            self.send(&m[..5 + n * 8]);
            self.away += n;
            self.receive(false);
        }
        for i in 0..n {
            let back = self.latency + n - 1 - i;
            let mut s = [self.dry[0].get(back), self.dry[1].get(back)];
            if self.lead > 0 {
                self.lead -= 1;
            } else if self.ready.is_some() {
                while self.have == 0 && self.offline && !self.dead() {
                    self.receive(true);
                }
                if self.have > 0 {
                    s = self.ring[self.read];
                    self.read = (self.read + 1) % self.ring.len();
                    self.have -= 1;
                } else if !self.dead() {
                    self.late += 1;
                }
            }
            (l[i], r[i]) = (s[0], s[1]);
        }
    }

    fn reset(&mut self) {
        self.dry.iter_mut().for_each(|d| d.clear());
        if self.ready.is_none() || self.dead() {
            return;
        }
        self.send(b"R");
        // Everything still on its way belongs to the time before.
        self.late = self.away;
        self.have = 0;
        self.lead = self.first();
    }
    fn latency(&self) -> usize {
        self.latency
    }
    fn tail(&self) -> f32 {
        3.0
    }
    fn offline(&mut self) {
        self.offline = true;
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        // The worker ends by itself when nobody talks to it any more.
        self.to = None;
        self.from = None;
        if let Some(mut c) = self.child.take() {
            std::thread::spawn(move || {
                for _ in 0..200 {
                    if !matches!(c.try_wait(), Ok(None)) {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                let _ = c.kill();
                let _ = c.wait();
            });
        }
    }
}
