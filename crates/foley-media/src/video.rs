//! The picture: facts about a video, a preview copy that can be scrubbed
//! instantly, and where it cuts and moves.

use crate::MediaError;
use foley_core::{FrameRate, Time};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};
use zune_jpeg::{JpegDecoder, zune_core::bytestream::ZCursor};

#[derive(Clone, Debug, Default)]
pub struct Info {
    pub len: Time,
    /// Sample rate and channels.
    pub audio: Option<(u32, u32)>,
    /// Frame rate, width and height.
    pub video: Option<(FrameRate, u32, u32)>,
}

pub fn probe(path: &Path) -> Result<Info, MediaError> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-print_format", "json", "-show_format", "-show_streams"])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|_| MediaError::NoFfmpeg)?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let streams = v["streams"].as_array().cloned().unwrap_or_default();
    if streams.is_empty() {
        return Err(MediaError::Unreadable(path.into(), crate::encode::last_line(&out.stderr)));
    }
    let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
    let mut info = Info { len: Time::from_secs(text(&v["format"]["duration"]).parse().unwrap_or(0.0)), ..Info::default() };
    for s in &streams {
        match s["codec_type"].as_str() {
            Some("audio") if info.audio.is_none() => {
                info.audio = Some((text(&s["sample_rate"]).parse().unwrap_or(48000), s["channels"].as_u64().unwrap_or(2) as u32));
            }
            // A cover picture inside a music file is not a video.
            Some("video") if info.video.is_none() && s["disposition"]["attached_pic"].as_u64() != Some(1) => {
                let rate = |k: &str| {
                    let t = text(&s[k]);
                    let (a, b) = t.split_once('/')?;
                    let (a, b): (u32, u32) = (a.parse().ok()?, b.parse().ok()?);
                    if a > 0 && b > 0 && a as f64 / b as f64 <= 1000.0 { Some(a as f64 / b as f64) } else { None }
                };
                let fps = FrameRate::from_f64(rate("avg_frame_rate").or(rate("r_frame_rate")).unwrap_or(30.0));
                let (mut w, mut h) = (s["width"].as_u64().unwrap_or(0) as u32, s["height"].as_u64().unwrap_or(0) as u32);
                let turn = s["side_data_list"].as_array().and_then(|l| l.iter().find_map(|d| d["rotation"].as_i64())).unwrap_or(0);
                if turn.abs() % 180 == 90 {
                    (w, h) = (h, w);
                }
                info.video = Some((fps, w, h));
            }
            _ => {}
        }
    }
    Ok(info)
}

/// One decoded picture.
pub struct Frame {
    pub index: usize,
    pub width: usize,
    pub height: usize,
    /// Red, green, blue.
    pub rgb: Vec<u8>,
}

#[derive(Default)]
struct Shared {
    /// Start and length of each frame in the preview file.
    index: Vec<(u64, u32)>,
    done: bool,
    error: Option<String>,
    motion: Vec<f32>,
}

/// A small copy of the video in which every frame is a full picture, so any
/// frame can be shown at once. It can be used while it is still being made.
pub struct Preview {
    file: PathBuf,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    pub total: usize,
}

const HEIGHT: u32 = 540;

pub fn cache_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    let base = base.or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")));
    base.unwrap_or_else(std::env::temp_dir).join("foleybench")
}

impl Preview {
    pub fn open(video: &Path, fps: FrameRate, len: Time, wake: impl Fn() + Send + 'static) -> Result<Self, MediaError> {
        let dir = cache_dir().join("video");
        std::fs::create_dir_all(&dir).map_err(|e| MediaError::Write(e.to_string()))?;
        let hash = crate::file_hash(video).map_err(|e| MediaError::Open(video.into(), e.to_string()))?;
        let file = dir.join(format!("{hash}-{HEIGHT}-{}-{}.mjpeg", fps.num, fps.den));
        let shared = Arc::new(Mutex::new(Shared::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let me = Preview { file: file.clone(), shared: shared.clone(), stop: stop.clone(), total: fps.frame_at(len).max(1) as usize };
        if file.exists() {
            std::thread::spawn(move || {
                if let Ok(mut f) = File::open(&file) {
                    let _ = scan(&mut f, &shared, &stop, None, &wake);
                }
                finish(&file, &shared, &stop, &wake);
            });
            return Ok(me);
        }
        let mut child = Command::new("ffmpeg")
            .args(["-v", "error", "-nostdin", "-i"])
            .arg(video)
            .args(["-map", "0:v:0", "-an", "-sn", "-fps_mode", "cfr", "-r", &format!("{}/{}", fps.num, fps.den)])
            .args([
                "-vf",
                &format!("scale=-2:'min({HEIGHT},ih)':flags=fast_bilinear"),
                "-q:v",
                "4",
                "-pix_fmt",
                "yuvj420p",
                "-f",
                "mjpeg",
                "-",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| MediaError::NoFfmpeg)?;
        std::thread::spawn(move || {
            let part = file.with_extension("part");
            let ok = make(&mut child, &part, &file, &shared, &stop, &wake);
            if let Err(e) = ok {
                let _ = child.kill();
                let _ = std::fs::remove_file(&part);
                if let Ok(mut s) = shared.lock() {
                    s.error = Some(e.to_string());
                }
            }
            let _ = child.wait();
            finish(&file, &shared, &stop, &wake);
        });
        Ok(me)
    }

    /// How many frames can be shown already.
    pub fn ready(&self) -> usize {
        self.shared.lock().map_or(0, |s| s.index.len())
    }
    pub fn is_done(&self) -> bool {
        self.shared.lock().is_ok_and(|s| s.done)
    }
    pub fn error(&self) -> Option<String> {
        self.shared.lock().ok()?.error.clone()
    }

    pub fn frame(&self, i: usize) -> Option<Frame> {
        let (at, len, i) = {
            let s = self.shared.lock().ok()?;
            let i = i.min(s.index.len().checked_sub(1)?);
            (s.index[i].0, s.index[i].1, i)
        };
        read_frame(&mut self.file_now()?, at, len, i)
    }
    fn file_now(&self) -> Option<File> {
        File::open(&self.file).or_else(|_| File::open(self.file.with_extension("part"))).ok()
    }

    /// How much the picture changes at each frame, once that is known.
    pub fn motion(&self) -> Vec<f32> {
        self.shared.lock().map(|s| s.motion.clone()).unwrap_or_default()
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

fn read_frame(f: &mut File, at: u64, len: u32, index: usize) -> Option<Frame> {
    let mut buf = vec![0; len as usize];
    f.seek(SeekFrom::Start(at)).ok()?;
    f.read_exact(&mut buf).ok()?;
    let mut d = JpegDecoder::new(ZCursor::new(&buf));
    let rgb = d.decode().ok()?;
    let (width, height) = d.dimensions()?;
    Some(Frame { index, width, height, rgb })
}

fn make(child: &mut Child, part: &Path, file: &Path, shared: &Mutex<Shared>, stop: &AtomicBool, wake: &dyn Fn()) -> std::io::Result<()> {
    let mut out = File::create(part)?;
    let mut pipe = child.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
    scan(&mut pipe, shared, stop, Some(&mut out), wake)?;
    if stop.load(Relaxed) {
        return Err(std::io::ErrorKind::Interrupted.into());
    }
    if !child.wait()?.success() {
        return Err(std::io::Error::other("the video could not be read"));
    }
    out.sync_all()?;
    std::fs::rename(part, file)
}

/// Finds where each picture begins and ends in a run of JPEG files.
fn scan(
    from: &mut dyn Read,
    shared: &Mutex<Shared>,
    stop: &AtomicBool,
    mut copy: Option<&mut File>,
    wake: &dyn Fn(),
) -> std::io::Result<()> {
    let mut buf = vec![0; 1 << 18];
    let (mut at, mut start, mut last) = (0u64, 0u64, 0u8);
    while !stop.load(Relaxed) {
        let n = from.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if let Some(c) = &mut copy {
            c.write_all(&buf[..n])?;
        }
        let mut found = vec![];
        for (i, b) in buf[..n].iter().enumerate() {
            if last == 0xFF && *b == 0xD8 {
                start = at + i as u64 - 1;
            } else if last == 0xFF && *b == 0xD9 {
                found.push((start, (at + i as u64 + 1 - start) as u32));
            }
            last = *b;
        }
        at += n as u64;
        if !found.is_empty() {
            if let Ok(mut s) = shared.lock() {
                s.index.extend(found);
            }
            wake();
        }
    }
    Ok(())
}

/// Compares neighbouring frames, for the motion lane and for finding cuts.
fn finish(file: &Path, shared: &Mutex<Shared>, stop: &AtomicBool, wake: &dyn Fn()) {
    let index = match shared.lock() {
        Ok(mut s) => {
            s.done = true;
            s.index.clone()
        }
        Err(_) => return,
    };
    wake();
    let Ok(mut f) = File::open(file) else { return };
    let mut before: Option<Vec<u8>> = None;
    let mut motion = Vec::with_capacity(index.len());
    for (i, (at, len)) in index.iter().enumerate() {
        if stop.load(Relaxed) {
            return;
        }
        let small = read_frame(&mut f, *at, *len, i).map(|fr| {
            let (cols, rows) = (32, 18);
            let mut s = vec![0u8; cols * rows];
            for y in 0..rows {
                for x in 0..cols {
                    // Averages a few points per cell so grain does not count as movement.
                    let mut sum = 0u32;
                    for k in 0..16 {
                        let px = ((x * 4 + k % 4) * fr.width / (cols * 4)).min(fr.width - 1);
                        let py = ((y * 4 + k / 4) * fr.height / (rows * 4)).min(fr.height - 1);
                        let o = (py * fr.width + px) * 3;
                        sum += (fr.rgb[o] as u32 * 3 + fr.rgb[o + 1] as u32 * 6 + fr.rgb[o + 2] as u32) / 10;
                    }
                    s[y * cols + x] = (sum / 16) as u8;
                }
            }
            s
        });
        let change = match (&before, &small) {
            (Some(a), Some(b)) => a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as f32).sum::<f32>() / a.len() as f32 / 255.0,
            _ => 0.0,
        };
        motion.push(change);
        before = small.or(before);
        if i % 200 == 199
            && let Ok(mut s) = shared.lock()
        {
            s.motion = motion.clone();
            wake();
        }
    }
    if let Ok(mut s) = shared.lock() {
        s.motion = motion;
    }
    wake();
}

/// Frames on which the picture jumps to something else.
pub fn cuts(motion: &[f32]) -> Vec<usize> {
    let mut out: Vec<usize> = vec![];
    for i in 1..motion.len() {
        let near = motion[i.saturating_sub(6)..(i + 7).min(motion.len())].iter().enumerate();
        let me = i.min(6);
        let around: Vec<f32> = near.filter(|(k, _)| *k != me).map(|(_, v)| *v).collect();
        let usual = around.iter().sum::<f32>() / around.len().max(1) as f32;
        if motion[i] > 0.06 && motion[i] > usual * 4.0 + 0.02 && out.last().is_none_or(|l| i > l + 4) {
            out.push(i);
        }
    }
    out
}

/// Something in the picture that asks for a sound.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Event {
    /// The picture jumps to something else.
    Cut { frame: usize },
    /// Something travels: first frame, liveliest frame, last frame, and how
    /// strong it is from 0 to 1.
    Move { from: usize, top: usize, to: usize, size: f32 },
    /// Something small appears.
    Blip { frame: usize, size: f32 },
}

/// Reads the movement of a video as a list of moments. `fps` decides what
/// counts as short.
pub fn events(motion: &[f32], cuts: &[usize], fps: f64) -> Vec<Event> {
    let mut m = motion.to_vec();
    // A cut is not movement, so it takes the level of its neighbours.
    for c in cuts {
        if *c > 0 && *c + 1 < m.len() {
            m[*c] = m[*c - 1].min(m[*c + 1]);
        }
    }
    let smooth: Vec<f32> = (0..m.len())
        .map(|i| {
            m[i.saturating_sub(1)..(i + 2).min(m.len())].iter().sum::<f32>()
                / (i + 2).min(m.len()).saturating_sub(i.saturating_sub(1)) as f32
        })
        .collect();
    let top = smooth.iter().copied().fold(0.0, f32::max);
    let mut out: Vec<Event> = cuts.iter().map(|c| Event::Cut { frame: *c }).collect();
    if top < 0.002 {
        return out;
    }
    // Busy pictures always move a little. Only what rises above that counts.
    let mut sorted = smooth.clone();
    sorted.sort_by(f32::total_cmp);
    let calm = sorted[sorted.len() * 3 / 10];
    let floor = calm + (top - calm) * 0.10;
    let mut i = 0;
    while i < smooth.len() {
        if smooth[i] <= floor {
            i += 1;
            continue;
        }
        let from = i;
        while i < smooth.len() && smooth[i] > floor && !(i > from && cuts.contains(&i)) {
            i += 1;
        }
        let to = i.max(from + 1);
        let best = (from..to).max_by(|a, b| smooth[*a].total_cmp(&smooth[*b])).unwrap_or(from);
        let size = ((smooth[best] - calm) / (top - calm)).clamp(0.0, 1.0).sqrt();
        let secs = (to - from) as f64 / fps;
        if secs < 0.2 || size < 0.34 {
            out.push(Event::Blip { frame: from, size });
        } else {
            out.push(Event::Move { from, top: best, to, size });
        }
        // What follows a cut directly belongs to the cut.
        i = i.max(from + 1);
    }
    let near = (fps * 0.12) as usize;
    let at = |e: &Event| match e {
        Event::Cut { frame } | Event::Blip { frame, .. } => *frame,
        Event::Move { top, .. } => *top,
    };
    let cut_list = cuts.to_vec();
    out.retain(|e| matches!(e, Event::Cut { .. }) || !cut_list.iter().any(|c| (*c..=*c + near).contains(&at(e))));
    out.sort_by_key(at);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn movement_becomes_moments() {
        let mut m = vec![0.002f32; 200];
        // A sweep over 20 frames, a blip, and a cut.
        (0..20).for_each(|i| m[40 + i] += 0.05 * (i as f32 / 19.0 * std::f32::consts::PI).sin());
        m[100] += 0.012;
        m[101] += 0.01;
        m[150] = 0.4;
        let e = events(&m, &cuts(&m), 30.0);
        assert_eq!(e.len(), 3, "{e:?}");
        assert!(matches!(e[0], Event::Move { top, size, .. } if (48..=52).contains(&top) && size > 0.9), "{e:?}");
        assert!(matches!(e[1], Event::Blip { frame, .. } if (98..=101).contains(&frame)), "{e:?}");
        assert_eq!(e[2], Event::Cut { frame: 150 });
        assert!(events(&[0.0; 50], &[], 30.0).is_empty());
    }
}
