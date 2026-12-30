//! Turning any file into samples.

use crate::MediaError;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    process::{Command, Stdio},
};
use symphonia::core::{
    codecs::audio::AudioDecoderOptions,
    errors::Error,
    formats::{TrackType, probe::Hint},
    io::MediaSourceStream,
};

/// One list of samples per channel, and the sample rate.
pub struct Raw {
    pub rate: u32,
    pub ch: Vec<Vec<f32>>,
}

pub fn decode(path: &Path) -> Result<Raw, MediaError> {
    let meta = std::fs::metadata(path).map_err(|e| MediaError::Open(path.into(), e.to_string()))?;
    if meta.is_dir() {
        return Err(MediaError::Open(path.into(), "it is a folder".into()));
    }
    if meta.len() == 0 {
        return Err(MediaError::Unreadable(path.into(), "the file is empty".into()));
    }
    // Video and Opus go straight to FFmpeg. The rest falls back to it.
    let ours = if crate::is_video(path) { Err("video".to_string()) } else { symphonia(path) };
    match ours {
        Ok(raw) if raw.ch.first().is_some_and(|c| !c.is_empty()) => Ok(raw),
        Ok(_) => ffmpeg(path, "no sound was found".into()),
        Err(why) => ffmpeg(path, why),
    }
}

fn symphonia(path: &Path) -> Result<Raw, String> {
    let text = |e: Error| e.to_string();
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut hint = Hint::new();
    if let Some(e) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(e);
    }
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut format = symphonia::default::get_probe().probe(&hint, stream, Default::default(), Default::default()).map_err(text)?;
    let track = format.default_track(TrackType::Audio).ok_or("no sound was found")?;
    let id = track.id;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or("unknown kind of sound")?.clone();
    let mut decoder = symphonia::default::get_codecs().make_audio_decoder(&params, &AudioDecoderOptions::default()).map_err(text)?;
    let (mut raw, mut buf, mut bad) = (Raw { rate: 0, ch: vec![] }, Vec::<f32>::new(), 0);
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) | Err(Error::ResetRequired) => break,
            // A file cut short still has a usable beginning.
            Err(Error::IoError(_)) if !raw.ch.is_empty() => break,
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id != id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(audio) => {
                let (n, rate) = (audio.spec().channels().count(), audio.spec().rate());
                if raw.ch.is_empty() {
                    raw = Raw { rate, ch: vec![vec![]; n] };
                }
                if n != raw.ch.len() || rate != raw.rate {
                    return Err("the format changes halfway".into());
                }
                audio.copy_to_vec_interleaved(&mut buf);
                for (c, out) in raw.ch.iter_mut().enumerate() {
                    out.extend(buf.iter().skip(c).step_by(n));
                }
            }
            Err(Error::DecodeError(_) | Error::IoError(_)) => {
                bad += 1;
                if bad > 200 {
                    return Err("the file is damaged".into());
                }
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(raw)
}

fn ffmpeg(path: &Path, why: String) -> Result<Raw, MediaError> {
    let info = crate::video::probe(path)?;
    let Some((rate, channels)) = info.audio else {
        return Err(if info.video.is_some() { MediaError::NoSound(path.into()) } else { MediaError::Unreadable(path.into(), why) });
    };
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-map", "0:a:0", "-f", "f32le", "-ar", &rate.to_string(), "-ac", &channels.to_string(), "-"])
        .stderr(Stdio::null())
        .output()
        .map_err(|_| MediaError::NoFfmpeg)?;
    if out.stdout.is_empty() {
        return Err(MediaError::Unreadable(path.into(), why));
    }
    let n = channels.max(1) as usize;
    let mut ch = vec![Vec::with_capacity(out.stdout.len() / 4 / n); n];
    for frame in out.stdout.chunks_exact(4 * n) {
        for (c, s) in frame.chunks_exact(4).enumerate() {
            ch[c].push(f32::from_le_bytes([s[0], s[1], s[2], s[3]]));
        }
    }
    Ok(Raw { rate, ch })
}

/// Tells files apart by content. Reads only parts of large files.
pub fn file_hash(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    const PART: u64 = 1 << 20;
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ len;
    let mut buf = vec![0; PART as usize];
    let spots: &[u64] = if len <= PART * 3 { &[0, PART, PART * 2] } else { &[0, len / 2, len - PART] };
    for at in spots {
        if *at >= len {
            continue;
        }
        f.seek(SeekFrom::Start(*at))?;
        let mut n = 0;
        while n < buf.len() {
            match f.read(&mut buf[n..])? {
                0 => break,
                k => n += k,
            }
        }
        for b in &buf[..n] {
            h = (h ^ *b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    Ok(format!("{h:016x}"))
}
