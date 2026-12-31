//! Microphones: recording, and measuring how late a speaker really is.

use crate::device::{DeviceError, Info, find, host, info};
use cpal::{
    BufferSize, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use rtrb::{Consumer, RingBuffer};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

/// Inputs a person would recognise.
pub fn inputs() -> Vec<Info> {
    let Ok(all) = host().input_devices() else { return vec![] };
    let mut list: Vec<Info> = all.filter_map(|d| info(&d)).collect();
    // Sound outputs also appear here, because what they play can be recorded.
    list.retain(|i| !["sink_default", "output_default", "input_default"].contains(&i.id.as_str()));
    list.retain(|i| !i.id.starts_with("output.") && !i.id.starts_with("input.") && !i.id.contains("output"));
    list.dedup_by(|a, b| a.id == b.id);
    list
}

/// An open microphone. Closes when dropped.
pub struct Recorder {
    _stream: cpal::Stream,
    pub info: Info,
    pub channels: usize,
    data: Consumer<f32>,
    /// For every buffer, when its first sample was in the air and its number.
    marks: Consumer<(Instant, u64)>,
    times: Times,
    rate: u32,
    peak: Arc<AtomicU32>,
    lost: Arc<AtomicU32>,
}

impl Recorder {
    pub fn open(id: Option<&str>, rate: u32) -> Result<Self, DeviceError> {
        let device = match id {
            Some(id) => find(host().input_devices(), id)?,
            None => host().default_input_device().ok_or(DeviceError::NoInput)?,
        };
        let info = info(&device).ok_or(DeviceError::NoInput)?;
        let channels = device.default_input_config().map_or(1, |c| c.channels()).clamp(1, 2);
        // Half a minute of room, so that a busy window loses nothing.
        let (mut tx, data) = RingBuffer::new(rate as usize * channels as usize * 30);
        let (mut mark, marks) = RingBuffer::new(1 << 14);
        let (peak, lost) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
        let (p, l) = (peak.clone(), lost.clone());
        let mut count = 0u64;
        let stream = device
            .build_input_stream(
                StreamConfig { channels, sample_rate: rate, buffer_size: BufferSize::Default },
                move |x: &[f32], about: &cpal::InputCallbackInfo| {
                    let t = about.timestamp();
                    let _ = mark.push((Instant::now() - t.callback.saturating_duration_since(t.capture), count));
                    count += (x.len() / channels as usize) as u64;
                    let mut top = f32::from_bits(p.load(Relaxed));
                    for v in x {
                        top = top.max(v.abs());
                        if tx.push(*v).is_err() {
                            l.fetch_add(1, Relaxed);
                        }
                    }
                    p.store(top.to_bits(), Relaxed);
                },
                |_| {},
                None,
            )
            .map_err(|e| DeviceError::Open(e.to_string()))?;
        stream.play().map_err(|e| DeviceError::Open(e.to_string()))?;
        Ok(Recorder { _stream: stream, info, channels: channels as usize, data, marks, times: Times::default(), rate, peak, lost })
    }

    /// Adds what has arrived since the last call.
    pub fn take(&mut self, to: &mut Vec<f32>) {
        while let Ok(v) = self.data.pop() {
            to.push(v);
        }
    }
    /// When the first sample was in the air.
    pub fn first(&mut self) -> Option<Instant> {
        while let Ok((at, n)) = self.marks.pop() {
            self.times.add(at, n as f64 / self.rate as f64);
        }
        self.times.zero()
    }
    /// The highest level since the last call.
    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.peak.swap(0, Relaxed))
    }
    pub fn lost(&self) -> u32 {
        self.lost.load(Relaxed)
    }
}

/// Lines up a clock with counted sound. One time stamp can be far off, most of
/// all just after a device wakes up, so this takes the middle of many.
#[derive(Default)]
pub struct Times {
    base: Option<Instant>,
    /// Seconds from `base` to where second zero of the sound would be.
    list: Vec<f64>,
}

impl Times {
    /// Notes that second `s` of the sound happened at `at`.
    pub fn add(&mut self, at: Instant, s: f64) {
        let base = *self.base.get_or_insert(at);
        let d = if at >= base { (at - base).as_secs_f64() } else { -(base - at).as_secs_f64() };
        self.list.push(d - s);
    }
    /// When second zero of the sound was.
    pub fn zero(&self) -> Option<Instant> {
        // The first third settles down and is left out when there is enough.
        let skip = if self.list.len() > 12 { self.list.len() / 3 } else { 0 };
        let mut v = self.list[skip..].to_vec();
        v.sort_by(f64::total_cmp);
        let mid = *v.get(v.len() / 2)?;
        let base = self.base?;
        Some(if mid >= 0.0 { base + Duration::from_secs_f64(mid) } else { base - Duration::from_secs_f64(-mid) })
    }
}

/// A short rising tone. Unlike a click it can be found under room noise.
pub fn chirp(rate: u32) -> Vec<f32> {
    let n = (rate as f32 * 0.08) as usize;
    let mut phase = 0.0f32;
    (0..n)
        .map(|i| {
            let x = i as f32 / n as f32;
            phase += 1200.0 * (6000.0f32 / 1200.0).powf(x) / rate as f32;
            (phase * std::f32::consts::TAU).sin() * (x * std::f32::consts::PI).sin()
        })
        .collect()
}

/// Finds chirps in a recording. Returns their places in samples, and how far
/// each one stands out from the noise around it.
pub fn find_chirps(x: &[f32], chirp: &[f32], count: usize, rate: u32) -> Vec<(f64, f32)> {
    let n = x.len().saturating_sub(chirp.len());
    let mut c: Vec<f32> = vec![0.0; n];
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let part = n.div_ceil(cores).max(1);
    std::thread::scope(|s| {
        for (k, out) in c.chunks_mut(part).enumerate() {
            s.spawn(move || {
                for (i, o) in out.iter_mut().enumerate() {
                    let at = k * part + i;
                    *o = x[at..at + chirp.len()].iter().zip(chirp).map(|(a, b)| a * b).sum::<f32>().abs();
                }
            });
        }
    });
    let mut sorted = c.clone();
    sorted.sort_by(f32::total_cmp);
    let noise = sorted.get(sorted.len() * 9 / 10).copied().unwrap_or(0.0).max(1e-9);
    let apart = (rate as f32 * 0.35) as usize;
    let mut found: Vec<(usize, f32)> = vec![];
    for _ in 0..count {
        let best = (0..n).filter(|i| found.iter().all(|f| f.0.abs_diff(*i) > apart)).max_by(|a, b| c[*a].total_cmp(&c[*b]));
        let Some(i) = best else { break };
        found.push((i, c[i]));
    }
    found.sort_by_key(|f| f.0);
    // The first strong arrival counts, because later ones are echoes from the walls.
    found
        .iter()
        .map(|(i, v)| {
            let from = i.saturating_sub(rate as usize / 200);
            let first =
                (from..=*i).find(|k| c[*k] > v * 0.6 && *k > 0 && *k + 1 < n && c[*k] >= c[*k - 1] && c[*k] >= c[*k + 1]).unwrap_or(*i);
            (first as f64, v / noise)
        })
        .collect()
}

/// Plays a sound through an output and records it with a microphone, from
/// before it starts until `after` seconds past its end. `done` hears how far it
/// is, from 0 to 1, and stops it by returning false.
pub fn play_and_record(
    output: Option<&str>,
    input: Option<&str>,
    sound: &[f32],
    after: f32,
    rate: u32,
    mut done: impl FnMut(f32) -> bool,
) -> Result<Vec<f32>, DeviceError> {
    let mut mic = Recorder::open(input, rate)?;
    let device = match output {
        Some(id) => find(host().output_devices(), id)?,
        None => host().default_output_device().ok_or(DeviceError::None)?,
    };
    // Bluetooth and sleeping speakers need a moment.
    let lead = rate as usize * 12 / 10;
    let total = lead + sound.len() + (after * rate as f32) as usize;
    let (x, mut at) = (sound.to_vec(), 0usize);
    let stream = device
        .build_output_stream(
            StreamConfig { channels: 2, sample_rate: rate, buffer_size: BufferSize::Default },
            move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
                for f in out.chunks_mut(2) {
                    f.fill(at.checked_sub(lead).and_then(|k| x.get(k)).copied().unwrap_or(0.0));
                    at += 1;
                }
            },
            |_| {},
            None,
        )
        .map_err(|e| DeviceError::Open(e.to_string()))?;
    stream.play().map_err(|e| DeviceError::Open(e.to_string()))?;
    let mut raw = vec![];
    let begun = Instant::now();
    let wanted = total * mic.channels;
    while raw.len() < wanted {
        std::thread::sleep(Duration::from_millis(30));
        mic.take(&mut raw);
        if !done((raw.len() as f32 / wanted as f32).min(1.0)) {
            return Err(DeviceError::NotHeard);
        }
        if begun.elapsed().as_secs_f32() > total as f32 / rate as f32 + 3.0 {
            // A microphone that sends nothing at all.
            return Err(DeviceError::NoInput);
        }
    }
    Ok(raw.chunks(mic.channels).map(|f| f.iter().sum::<f32>() / f.len() as f32).collect())
}

/// Plays chirps through an output and listens for them. Returns how many
/// milliseconds later than reported the sound really arrives. The recording is
/// thrown away. Takes about five seconds.
pub fn measure_delay(output: Option<&str>, input: Option<&str>, volume: f32, rate: u32) -> Result<f32, DeviceError> {
    const COUNT: usize = 6;
    let chirp = chirp(rate);
    let mut mic = Recorder::open(input, rate)?;
    let device = match output {
        Some(id) => find(host().output_devices(), id)?,
        None => host().default_output_device().ok_or(DeviceError::None)?,
    };
    // Noted by the audio thread before it is asked for here.
    let starts: Arc<Mutex<Vec<Instant>>> = Arc::new(Mutex::new(Vec::with_capacity(COUNT)));
    let (s, c) = (starts.clone(), chirp.clone());
    // Bluetooth needs a moment before its delay settles.
    let (lead, gap) = (rate as usize * 14 / 10, rate as usize * 6 / 10);
    let mut at = 0usize;
    let stream = device
        .build_output_stream(
            StreamConfig { channels: 2, sample_rate: rate, buffer_size: BufferSize::Default },
            move |out: &mut [f32], about: &cpal::OutputCallbackInfo| {
                let t = about.timestamp();
                let first = Instant::now() + t.playback.saturating_duration_since(t.callback);
                for (i, f) in out.chunks_mut(2).enumerate() {
                    let v = at.checked_sub(lead).filter(|k| k / gap < COUNT).map_or(0.0, |k| {
                        if k % gap == 0
                            && let Ok(mut s) = s.try_lock()
                        {
                            s.push(first + Duration::from_secs_f64(i as f64 / rate as f64));
                        }
                        c.get(k % gap).copied().unwrap_or(0.0)
                    });
                    f.fill(v * volume);
                    at += 1;
                }
            },
            |_| {},
            None,
        )
        .map_err(|e| DeviceError::Open(e.to_string()))?;
    stream.play().map_err(|e| DeviceError::Open(e.to_string()))?;
    std::thread::sleep(Duration::from_millis(1400 + 600 * COUNT as u64 + 700));
    drop(stream);
    let mut raw = vec![];
    mic.take(&mut raw);
    let heard: Vec<f32> = raw.chunks(mic.channels).map(|f| f.iter().sum::<f32>() / f.len() as f32).collect();
    let begin = mic.first().ok_or(DeviceError::NoInput)?;
    let sent = starts.lock().map(|s| s.clone()).unwrap_or_default();

    // A speaker that wakes up may swallow the first ones, so most are enough.
    let mut late: Vec<f64> = find_chirps(&heard, &chirp, COUNT, rate)
        .iter()
        .filter(|f| f.1 > 4.0)
        .filter_map(|(p, _)| {
            let arrived = begin + Duration::from_secs_f64(p / rate as f64);
            let after = |s: &Instant| if arrived > *s { (arrived - *s).as_secs_f64() } else { -(*s - arrived).as_secs_f64() };
            // They are 0.6 s apart, so only one can be meant.
            sent.iter().map(after).find(|d| (-0.05..0.5).contains(d))
        })
        .collect();
    if late.len() < COUNT / 2 + 1 {
        return Err(DeviceError::NotHeard);
    }
    late.sort_by(f64::total_cmp);
    let middle = &late[1..late.len() - 1];
    if middle[middle.len() - 1] - middle[0] > 0.03 {
        return Err(DeviceError::Unsteady);
    }
    Ok((late[late.len() / 2] * 1000.0) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_time_stamps_at_the_start_do_not_matter() {
        let (mut t, base) = (Times::default(), Instant::now() + Duration::from_secs(5));
        for i in 0..60 {
            let s = i as f64 * 0.02;
            let wrong = if i < 10 { 0.1 } else { 0.0004 * (i % 3) as f64 };
            t.add(base + Duration::from_secs_f64(s + wrong), s);
        }
        let off = t.zero().unwrap().saturating_duration_since(base).as_secs_f64();
        assert!(off < 0.001, "{off}");
    }

    #[test]
    fn chirps_are_found_under_noise_and_before_their_echo() {
        let rate = 48000;
        let c = chirp(rate);
        let mut rng = foley_dsp::Rng::new(3);
        let mut x: Vec<f32> = (0..rate as usize * 4).map(|_| rng.both() * 0.05).collect();
        let at = [20_000usize, 50_111, 81_003, 111_500, 142_042];
        for a in at {
            for (i, v) in c.iter().enumerate() {
                x[a + i] += v * 0.04;
                // A wall three metres away.
                x[a + i + 200] += v * 0.03;
            }
        }
        for ((f, clear), a) in find_chirps(&x, &c, 5, rate).into_iter().zip(at) {
            assert!(clear > 4.0, "{clear}");
            // Half a millisecond, a sixtieth of a video frame.
            assert!((f - a as f64).abs() <= 24.0, "{f} instead of {a}");
        }
        let clear = find_chirps(&x[..19_000], &c, 1, rate)[0].1;
        assert!(clear < 4.0, "finds chirps in plain noise ({clear})");
    }
}
