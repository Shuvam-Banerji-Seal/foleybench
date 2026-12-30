//! Writing sound files, and putting sound into video.

use crate::MediaError;
use foley_dsp::Rng;
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Format {
    Wav,
    Aiff,
    Flac,
    Mp3,
    Aac,
    Opus,
    Ogg,
}

impl Format {
    pub const ALL: [Format; 7] = [Format::Wav, Format::Aiff, Format::Flac, Format::Mp3, Format::Aac, Format::Opus, Format::Ogg];

    pub fn name(self) -> &'static str {
        match self {
            Format::Wav => "WAV",
            Format::Aiff => "AIFF",
            Format::Flac => "FLAC",
            Format::Mp3 => "MP3",
            Format::Aac => "AAC (M4A)",
            Format::Opus => "Opus",
            Format::Ogg => "Ogg Vorbis",
        }
    }
    pub fn ending(self) -> &'static str {
        match self {
            Format::Wav => "wav",
            Format::Aiff => "aiff",
            Format::Flac => "flac",
            Format::Mp3 => "mp3",
            Format::Aac => "m4a",
            Format::Opus => "opus",
            Format::Ogg => "ogg",
        }
    }
    pub fn from_path(p: &Path) -> Option<Self> {
        let e = p.extension()?.to_str()?.to_lowercase();
        Self::ALL.into_iter().find(|f| f.ending() == e || (e == "aif" && *f == Format::Aiff) || (e == "aac" && *f == Format::Aac))
    }
    /// Whether it keeps every sample, and so has a bit depth and not a bit rate.
    pub fn exact(self) -> bool {
        matches!(self, Format::Wav | Format::Aiff | Format::Flac)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Quality {
    /// 16, 24, or 32 for floating point.
    pub bits: u16,
    /// Thousands of bits per second, for the formats that lose detail.
    pub kbps: u32,
    /// Hides the roughness of rounding under a trace of noise.
    pub dither: bool,
}

impl Default for Quality {
    fn default() -> Self {
        Quality { bits: 24, kbps: 256, dither: true }
    }
}

/// A name beside the target that nobody else is writing to.
fn beside(path: &Path, ending: &str) -> std::path::PathBuf {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    path.with_file_name(format!(".{}.{}-{n}.part.{ending}", path.file_stem().unwrap_or_default().to_string_lossy(), std::process::id()))
}

/// Writes a stereo file. A partly written file never replaces a good one.
pub fn write(path: &Path, l: &[f32], r: &[f32], rate: u32, format: Format, q: Quality) -> Result<(), MediaError> {
    let fail = |e: String| MediaError::Write(e);
    let tmp = beside(path, format.ending());
    let done = if format == Format::Wav { wav(&tmp, l, r, rate, q) } else { through_ffmpeg(&tmp, l, r, rate, format, q) };
    if let Err(e) = done {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, path).map_err(|e| fail(e.to_string()))
}

/// Rounds to whole steps, with triangular noise of one step when asked.
fn steps(x: f32, max: f32, dither: bool, rng: &mut Rng) -> i32 {
    let noise = if dither { rng.unit() - rng.unit() } else { 0.0 };
    (x * max + noise).round().clamp(-max - 1.0, max) as i32
}

fn wav(path: &Path, l: &[f32], r: &[f32], rate: u32, q: Quality) -> Result<(), MediaError> {
    let fail = |e: hound::Error| MediaError::Write(e.to_string());
    let float = q.bits >= 32;
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: rate,
        bits_per_sample: if float { 32 } else { q.bits },
        sample_format: if float { hound::SampleFormat::Float } else { hound::SampleFormat::Int },
    };
    let mut w = hound::WavWriter::create(path, spec).map_err(fail)?;
    let max = ((1i64 << (q.bits.min(31) - 1)) - 1) as f32;
    let mut rng = Rng::new(1);
    for (a, b) in l.iter().zip(r) {
        for x in [*a, *b] {
            if float { w.write_sample(x) } else { w.write_sample(steps(x, max, q.dither, &mut rng)) }.map_err(fail)?;
        }
    }
    w.finalize().map_err(fail)
}

fn through_ffmpeg(path: &Path, l: &[f32], r: &[f32], rate: u32, format: Format, q: Quality) -> Result<(), MediaError> {
    let kbps = format!("{}k", q.kbps.clamp(32, 512));
    let codec: Vec<&str> = match (format, q.bits) {
        (Format::Aiff, 16) => vec!["-c:a", "pcm_s16be"],
        (Format::Aiff, 32) => vec!["-c:a", "pcm_f32be"],
        (Format::Aiff, _) => vec!["-c:a", "pcm_s24be"],
        (Format::Flac, 16) => vec!["-c:a", "flac", "-sample_fmt", "s16"],
        (Format::Flac, _) => vec!["-c:a", "flac", "-sample_fmt", "s32", "-bits_per_raw_sample", "24"],
        (Format::Mp3, _) => vec!["-c:a", "libmp3lame", "-b:a", if q.kbps > 320 { "320k" } else { &kbps }],
        (Format::Aac, _) => vec!["-c:a", "aac", "-b:a", &kbps, "-movflags", "+faststart"],
        (Format::Opus, _) => vec!["-c:a", "libopus", "-b:a", &kbps],
        (Format::Ogg, _) => vec!["-c:a", "libvorbis", "-b:a", &kbps],
        (Format::Wav, _) => vec![],
    };
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-y", "-f", "f32le", "-ar", &rate.to_string(), "-ac", "2", "-i", "-"]);
    if format == Format::Opus && ![48000, 24000, 16000].contains(&rate) {
        cmd.args(["-ar", "48000"]);
    }
    let mut child = cmd
        .args(codec)
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| MediaError::NoFfmpeg)?;
    let max = if q.bits == 16 { 32767.0 } else { 8_388_607.0 };
    let mut rng = Rng::new(1);
    let mut sent = Ok(());
    if let Some(input) = child.stdin.take() {
        let mut input = std::io::BufWriter::with_capacity(1 << 16, input);
        for (a, b) in l.iter().zip(r) {
            for x in [*a, *b] {
                let v = if format.exact() && q.bits < 32 { steps(x, max, q.dither, &mut rng) as f32 / (max + 1.0) } else { x };
                sent = sent.and_then(|_| input.write_all(&v.to_le_bytes()));
            }
            if sent.is_err() {
                break;
            }
        }
        let _ = input.flush();
    }
    let out = child.wait_with_output().map_err(|e| MediaError::Write(e.to_string()))?;
    if !out.status.success() || sent.is_err() {
        return Err(MediaError::Ffmpeg(last_line(&out.stderr)));
    }
    Ok(())
}

pub(crate) fn last_line(text: &[u8]) -> String {
    String::from_utf8_lossy(text).lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no reason was given").to_string()
}

/// Puts sound into a copy of a video. The picture is copied as it is.
pub fn mux(video: &Path, l: &[f32], r: &[f32], rate: u32, out: &Path, q: Quality) -> Result<(), MediaError> {
    if video == out {
        return Err(MediaError::Write("the new video needs another name than the original".into()));
    }
    let ending = out.extension().and_then(|e| e.to_str()).unwrap_or("mp4").to_lowercase();
    let sound = beside(&std::env::temp_dir().join("foleybench"), "wav");
    wav(&sound, l, r, rate, Quality { bits: 24, ..q })?;
    let kbps = format!("{}k", q.kbps.clamp(32, 512));
    let codec: &[&str] = match ending.as_str() {
        "webm" => &["-c:a", "libopus", "-b:a", &kbps],
        "mov" | "mkv" if q.bits >= 24 && q.kbps == 0 => &["-c:a", "pcm_s24le"],
        _ => &["-c:a", "aac", "-b:a", &kbps],
    };
    let tmp = beside(out, &ending);
    let run = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-nostdin", "-i"])
        .arg(video)
        .arg("-i")
        .arg(&sound)
        .args(["-map", "0:v:0", "-map", "1:a:0", "-map_metadata", "0", "-c:v", "copy"])
        .args(codec)
        .args(if matches!(ending.as_str(), "mp4" | "mov" | "m4v") { &["-movflags", "+faststart"][..] } else { &[] })
        .arg(&tmp)
        .output();
    let _ = std::fs::remove_file(&sound);
    let run = run.map_err(|_| MediaError::NoFfmpeg)?;
    if !run.status.success() {
        let _ = std::fs::remove_file(&tmp);
        return Err(MediaError::Ffmpeg(last_line(&run.stderr)));
    }
    std::fs::rename(&tmp, out).map_err(|e| MediaError::Write(e.to_string()))
}
