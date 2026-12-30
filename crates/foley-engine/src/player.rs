//! The part that runs in the sound card's callback.

use crate::Graph;
use foley_dsp::{BLOCK, Slot, Smooth, smooth_k};
use rtrb::{Consumer, Producer, RingBuffer};
use std::time::{Duration, Instant};

enum Cmd {
    Graph(Box<Graph>),
    Play(i64),
    Stop,
    Seek(i64),
    Scrub(i64),
    Loop(Option<(i64, i64)>),
    Volume(f32),
    Speed(f32),
    Monitor(Option<Box<Slot>>),
    Click(Option<Click>),
}

/// Beats to be heard while playing. Never part of an export.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Click {
    /// Samples per beat, and the sample of the first one.
    pub beat: f64,
    pub offset: f64,
    pub per_bar: u32,
}

/// Which sample is heard when.
#[derive(Copy, Clone, Debug)]
pub struct Report {
    pub pos: i64,
    pub at: Instant,
    pub playing: bool,
    pub speed: f32,
    /// Share of the available time that was used, from 0 to 1.
    pub load: f32,
}

#[derive(Copy, Clone, PartialEq, Debug)]
enum State {
    Stopped,
    Playing,
    /// A short piece while the playhead is dragged. Samples left.
    Scrub(u32),
}

/// Lives on the audio thread. Made together with its [`Controls`].
pub struct Player {
    rate: f32,
    graph: Option<Box<Graph>>,
    cmds: Consumer<Cmd>,
    trash: Producer<Option<Box<Graph>>>,
    /// Shapes what the speaker gets, to hear the mix as others will.
    monitor: Option<Box<Slot>>,
    old_monitors: Producer<Box<Slot>>,
    click: Option<Click>,
    reports: Producer<Report>,
    tap: Producer<[f32; 2]>,
    state: State,
    pos: i64,
    /// Fades around every start, stop and jump.
    gate: Smooth,
    gate_k: f32,
    next: Option<Next>,
    looped: Option<(i64, i64)>,
    volume: Smooth,
    speed: f32,
    speed_to: f32,
    buf: [[f32; BLOCK]; 2],
    /// Samples in `buf`, and how many were used.
    have: usize,
    used: usize,
    /// For speeds other than 1: the last four samples and the place between them.
    hist: [[f32; 4]; 2],
    frac: f32,
    load: f32,
}

#[derive(Copy, Clone)]
enum Next {
    Stop,
    Play(i64),
    Scrub(i64),
}

/// The interface's side of a [`Player`].
pub struct Controls {
    cmds: Producer<Cmd>,
    trash: Consumer<Option<Box<Graph>>>,
    old_monitors: Consumer<Box<Slot>>,
    reports: Consumer<Report>,
    pub tap: Consumer<[f32; 2]>,
    in_flight: usize,
    pub last: Option<Report>,
    rate: u32,
}

pub fn player(rate: u32) -> (Player, Controls) {
    let (cmd_tx, cmd_rx) = RingBuffer::new(256);
    let (trash_tx, trash_rx) = RingBuffer::new(16);
    let (rep_tx, rep_rx) = RingBuffer::new(256);
    let (mon_tx, mon_rx) = RingBuffer::new(8);
    let (tap_tx, tap_rx) = RingBuffer::new(1 << 16);
    let r = rate as f32;
    let p = Player {
        rate: r,
        graph: None,
        cmds: cmd_rx,
        trash: trash_tx,
        monitor: None,
        old_monitors: mon_tx,
        click: None,
        reports: rep_tx,
        tap: tap_tx,
        state: State::Stopped,
        pos: 0,
        gate: Smooth::new(0.0),
        gate_k: smooth_k(1.2, r),
        next: None,
        looped: None,
        volume: Smooth::new(1.0),
        speed: 1.0,
        speed_to: 1.0,
        buf: [[0.0; BLOCK]; 2],
        have: 0,
        used: 0,
        hist: [[0.0; 4]; 2],
        frac: 0.0,
        load: 0.0,
    };
    (p, Controls { cmds: cmd_tx, trash: trash_rx, old_monitors: mon_rx, reports: rep_rx, tap: tap_rx, in_flight: 0, last: None, rate })
}

impl Controls {
    /// Whether a new graph may be sent. One at a time keeps effects running
    /// from each graph to the next.
    pub fn ready(&mut self) -> bool {
        while let Ok(old) = self.trash.pop() {
            drop(old);
            self.in_flight = self.in_flight.saturating_sub(1);
        }
        self.in_flight == 0
    }
    pub fn send(&mut self, g: Graph) {
        if self.cmds.push(Cmd::Graph(Box::new(g))).is_ok() {
            self.in_flight += 1;
        }
    }
    pub fn play(&mut self, from: i64) {
        let _ = self.cmds.push(Cmd::Play(from));
    }
    pub fn stop(&mut self) {
        let _ = self.cmds.push(Cmd::Stop);
    }
    pub fn seek(&mut self, to: i64) {
        let _ = self.cmds.push(Cmd::Seek(to));
    }
    /// Plays a short piece from here.
    pub fn scrub(&mut self, at: i64) {
        let _ = self.cmds.push(Cmd::Scrub(at));
    }
    pub fn set_loop(&mut self, range: Option<(i64, i64)>) {
        let _ = self.cmds.push(Cmd::Loop(range.filter(|r| r.1 - r.0 >= BLOCK as i64)));
    }
    /// The app's own volume. It never goes above 1.
    pub fn volume(&mut self, v: f32) {
        let _ = self.cmds.push(Cmd::Volume(v.clamp(0.0, 1.0)));
    }
    /// Sends the sound for the speaker through an effect. The export, the
    /// meters and the loudness do not notice.
    pub fn monitor(&mut self, s: Option<Slot>) {
        while self.old_monitors.pop().is_ok() {}
        let _ = self.cmds.push(Cmd::Monitor(s.map(Box::new)));
    }
    pub fn click(&mut self, c: Option<Click>) {
        let _ = self.cmds.push(Cmd::Click(c.filter(|c| c.beat > 100.0)));
    }
    /// 1 is normal, 2 is double, negative plays backwards.
    pub fn speed(&mut self, v: f32) {
        let _ = self.cmds.push(Cmd::Speed(v.clamp(-8.0, 8.0)));
    }

    /// The sample being heard right now, and whether it is moving.
    pub fn heard(&mut self) -> Option<(i64, bool)> {
        let now = Instant::now();
        // Reports describe the near future, so keep the newest that has begun.
        while let Ok(r) = self.reports.peek() {
            if r.at > now && self.last.is_some() {
                break;
            }
            self.last = self.reports.pop().ok();
        }
        let r = self.last?;
        let since = now.saturating_duration_since(r.at).min(Duration::from_millis(250));
        let moved = if r.playing { (since.as_secs_f64() * self.rate as f64 * r.speed as f64) as i64 } else { 0 };
        Some((r.pos + moved, r.playing))
    }
}

impl Player {
    fn commands(&mut self) {
        while let Ok(c) = self.cmds.pop() {
            match c {
                Cmd::Graph(mut g) => {
                    match self.graph.take() {
                        Some(mut old) => {
                            g.adopt(&mut old);
                            // Never freed here: freeing memory can take a lock.
                            if let Err(rtrb::PushError::Full(old)) = self.trash.push(Some(old)) {
                                std::mem::forget(old);
                            }
                        }
                        None => {
                            // There is nothing to hand back, but the sender waits for an answer.
                            let _ = self.trash.push(None);
                        }
                    }
                    self.graph = Some(g);
                }
                Cmd::Play(at) => self.next = Some(Next::Play(at)),
                Cmd::Stop => self.next = Some(Next::Stop),
                Cmd::Seek(at) => match self.state {
                    State::Playing => self.next = Some(Next::Play(at)),
                    _ => self.pos = at,
                },
                Cmd::Scrub(at) => self.next = Some(Next::Scrub(at)),
                Cmd::Loop(r) => self.looped = r,
                Cmd::Volume(v) => self.volume.set(v),
                Cmd::Speed(v) => self.speed_to = v,
                Cmd::Monitor(m) => {
                    if let Some(old) = std::mem::replace(&mut self.monitor, m)
                        && let Err(rtrb::PushError::Full(old)) = self.old_monitors.push(old)
                    {
                        std::mem::forget(old);
                    }
                }
                Cmd::Click(c) => self.click = c,
            }
        }
    }

    /// Fills one buffer. `delay` is how long until it is heard.
    pub fn fill(&mut self, out: &mut [f32], channels: usize, delay: Duration) {
        let started = Instant::now();
        self.commands();
        let latency = self.graph.as_ref().map_or(0, |g| g.latency());
        let first = self.pos - (self.have - self.used) as i64 * if self.speed < 0.0 { -1 } else { 1 } - latency;
        let playing = self.state != State::Stopped;
        let _ = self.reports.push(Report {
            pos: first.max(0),
            at: started + delay,
            playing,
            speed: if playing { self.speed } else { 0.0 },
            load: self.load,
        });
        for frame in out.chunks_mut(channels.max(1)) {
            let [l, r] = self.frame();
            let v = self.volume.next(self.gate_k);
            // The mix may be louder than full scale. What reaches the speaker may not.
            let (l, r) = ((l * v).clamp(-1.0, 1.0), (r * v).clamp(-1.0, 1.0));
            match frame {
                [m] => *m = (l + r) * 0.5,
                [a, b, rest @ ..] => {
                    (*a, *b) = (l, r);
                    rest.fill(0.0);
                }
                [] => {}
            }
        }
        if let Some(m) = self.monitor.as_mut().filter(|_| channels == 2) {
            for part in out.chunks_mut(BLOCK * 2) {
                let n = part.len() / 2;
                let mut b = [[0f32; BLOCK]; 2];
                for (i, f) in part.as_chunks::<2>().0.iter().enumerate() {
                    (b[0][i], b[1][i]) = (f[0], f[1]);
                }
                let [l, r] = &mut b;
                m.run(&mut l[..n], &mut r[..n], None);
                for (i, f) in part.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    *f = [b[0][i].clamp(-1.0, 1.0), b[1][i].clamp(-1.0, 1.0)];
                }
            }
        }
        let time = out.len() as f32 / channels.max(1) as f32 / self.rate;
        let used = started.elapsed().as_secs_f32() / time.max(1e-6);
        self.load = used.max(self.load * 0.95);
    }

    #[inline]
    fn frame(&mut self) -> [f32; 2] {
        if self.next.is_some() {
            self.gate.set(0.0);
            if self.state == State::Stopped || self.gate.value() < 1e-3 {
                self.go();
            }
        }
        if self.state == State::Stopped {
            let _ = self.tap.push([0.0; 2]);
            return [0.0; 2];
        }
        let [l, r] = if self.speed == 1.0 { self.sample() } else { self.between() };
        if let State::Scrub(left) = &mut self.state {
            *left = left.saturating_sub(1);
            if *left < 400 {
                self.gate.set(0.0);
            }
            if *left == 0 {
                self.state = State::Stopped;
            }
        }
        let g = self.gate.next(self.gate_k);
        // Meters and loudness see the mix before the app's own volume.
        let _ = self.tap.push([l * g, r * g]);
        [l * g, r * g]
    }

    /// Carries out a start, stop or jump, once the sound has faded away.
    fn go(&mut self) {
        let Some(next) = self.next.take() else { return };
        let was = self.state;
        (self.have, self.used) = (0, 0);
        self.gate = Smooth::new(0.0);
        self.speed = self.speed_to;
        match next {
            Next::Stop => {
                self.state = State::Stopped;
                return;
            }
            Next::Play(at) => (self.pos, self.state) = (at.max(0), State::Playing),
            Next::Scrub(at) => {
                (self.pos, self.state) = (at.max(0), State::Scrub((self.rate * 0.075) as u32));
                self.speed = 1.0;
            }
        }
        if was == State::Stopped
            && let Some(g) = &mut self.graph
        {
            g.reset();
            // Fill the effects on clips first. This is short: a tenth of a second at most.
            let mut p = self.pos - g.lead();
            while p < self.pos {
                let n = ((self.pos - p) as usize).min(BLOCK);
                g.run(p, n, &mut self.buf);
                p += n as i64;
            }
        }
        self.gate.set(1.0);
    }

    /// The next sample of the mix at normal speed.
    #[inline]
    fn sample(&mut self) -> [f32; 2] {
        if self.used >= self.have {
            self.block();
        }
        let i = self.used;
        self.used += 1;
        [self.buf[0][i], self.buf[1][i]]
    }

    fn block(&mut self) {
        self.used = 0;
        self.have = BLOCK;
        self.speed = if self.speed_to == 1.0 || self.speed_to.signum() == self.speed.signum() { self.speed_to } else { self.speed };
        let Some(g) = &mut self.graph else {
            self.buf = [[0.0; BLOCK]; 2];
            self.pos += BLOCK as i64;
            return;
        };
        if self.speed < 0.0 {
            // Backwards: make the stretch before, and turn it around.
            let from = (self.pos - BLOCK as i64).max(0);
            g.run(from, BLOCK, &mut self.buf);
            self.buf.iter_mut().for_each(|b| b.reverse());
            self.pos = from;
            if from == 0 {
                self.next.get_or_insert(Next::Stop);
            }
            return;
        }
        if let Some((a, b)) = self.looped
            && self.state == State::Playing
        {
            if self.pos == b {
                self.pos = a;
            }
            // Stop the block exactly at the end of the loop.
            if self.pos < b {
                self.have = ((b - self.pos) as usize).min(BLOCK);
            }
        }
        g.run(self.pos, self.have, &mut self.buf);
        if let Some(c) = self.click.filter(|_| self.state == State::Playing) {
            // What comes out now belongs to a slightly earlier moment.
            let first = self.pos - g.latency();
            for i in 0..self.have {
                let p = (first + i as i64) as f64 - c.offset;
                let n = (p / c.beat).floor();
                let t = (p - n * c.beat) as f32 / self.rate;
                if t < 0.03 {
                    let strong = (n as i64).rem_euclid(c.per_bar.max(1) as i64) == 0;
                    let v = (t * if strong { 1760.0 } else { 1175.0 } * std::f32::consts::TAU).sin()
                        * (-t * 160.0).exp()
                        * if strong { 0.35 } else { 0.22 };
                    self.buf[0][i] += v;
                    self.buf[1][i] += v;
                }
            }
        }
        self.pos += self.have as i64;
    }

    /// The next sample at another speed.
    fn between(&mut self) -> [f32; 2] {
        self.frac += self.speed.abs();
        while self.frac >= 1.0 {
            self.frac -= 1.0;
            let s = self.sample();
            for ch in 0..2 {
                self.hist[ch].copy_within(1.., 0);
                self.hist[ch][3] = s[ch];
            }
        }
        [0, 1].map(|ch| {
            let h = &self.hist[ch];
            foley_dsp::cubic(h[0], h[1], h[2], h[3], self.frac)
        })
    }
}
