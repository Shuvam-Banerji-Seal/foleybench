//! Reading and writing real files. Needs FFmpeg.

use foley_core::{FrameRate, Time};
use foley_media::{video::*, *};
use std::{path::PathBuf, process::Command};

struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("foley-media-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn ffmpeg(&self, args: &str) {
        let ok = Command::new("ffmpeg").current_dir(&self.0).args(["-v", "error", "-y"]).args(args.split(' ')).status().unwrap().success();
        assert!(ok, "ffmpeg {args}");
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn freq(x: &[f32], rate: f32) -> f32 {
    let c: Vec<usize> = x.windows(2).enumerate().filter(|(_, w)| w[0] <= 0.0 && w[1] > 0.0).map(|(i, _)| i).collect();
    (c.len() - 1) as f32 * rate / (c[c.len() - 1] - c[0]) as f32
}

#[test]
fn many_formats_can_be_read() {
    let d = Dir::new("read");
    let list = [
        ("a.wav", ""),
        ("b.wav", "-c:a pcm_u8"),
        ("c.wav", "-c:a pcm_s24le"),
        ("d.wav", "-c:a pcm_f32le"),
        ("e.flac", ""),
        ("f.mp3", "-b:a 192k"),
        ("g.ogg", "-c:a libvorbis"),
        ("h.opus", "-c:a libopus"),
        ("i.m4a", "-c:a aac"),
        ("j.aiff", ""),
        ("k.m4a", "-c:a alac"),
        ("l.wma", ""),
        ("m.caf", "-c:a pcm_s16le"),
    ];
    for (name, codec) in list {
        d.ffmpeg(format!("-f lavfi -i sine=frequency=1000:sample_rate=44100:duration=1 -ac 2 {codec} {name}").replace("  ", " ").trim());
        let s = Source::load(&d.0.join(name), 48000).unwrap_or_else(|e| panic!("{name}: {e}"));
        let secs = s.pcm.len() as f32 / 48000.0;
        assert!((secs - 1.0).abs() < 0.08, "{name}: {secs} s");
        let f = freq(&s.pcm.l[8000..40000], 48000.0);
        assert!((f - 1000.0).abs() < 1.0, "{name}: {f} Hz");
        // FFmpeg's test tone is an eighth of full level, less 3 dB for spreading it to two channels.
        let peak = s.pcm.l[8000..40000].iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!((peak - 0.0884).abs() < 0.008, "{name}: peak {peak}");
    }
}

#[test]
fn surround_folds_down_without_getting_louder() {
    let d = Dir::new("fold");
    d.ffmpeg("-f lavfi -i sine=frequency=500:duration=1 -af pan=5.1|c0=c0|c1=0*c0|c2=0*c0|c3=0*c0|c4=0*c0|c5=0*c0 a.wav");
    let s = Source::load(&d.0.join("a.wav"), 48000).unwrap();
    let peak = |x: &[f32]| x.iter().fold(0f32, |m, v| m.max(v.abs()));
    assert_eq!(s.original_channels, 6);
    assert!(peak(&s.pcm.l) > 0.04 && peak(&s.pcm.l) <= 0.13 && peak(s.pcm.right()) < 1e-3);
}

#[test]
fn bad_files_are_explained() {
    let d = Dir::new("bad");
    std::fs::write(d.0.join("empty.wav"), "").unwrap();
    std::fs::write(d.0.join("text.wav"), "this is not sound at all, just text".repeat(50)).unwrap();
    d.ffmpeg("-f lavfi -i testsrc=duration=1 silent.mp4");
    d.ffmpeg("-f lavfi -i sine=duration=2 cut.mp3");
    let full = std::fs::read(d.0.join("cut.mp3")).unwrap();
    std::fs::write(d.0.join("cut.mp3"), &full[..full.len() / 2]).unwrap();
    let err = |n: &str| Source::load(&d.0.join(n), 48000).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(err("empty.wav").contains("empty"), "{}", err("empty.wav"));
    assert!(err("text.wav").contains("not a sound"), "{}", err("text.wav"));
    assert!(err("silent.mp4").contains("no sound"), "{}", err("silent.mp4"));
    assert!(err("missing.wav").contains("could not be opened"));
    let half = Source::load(&d.0.join("cut.mp3"), 48000).unwrap().pcm.len();
    assert!((40000..60000).contains(&half), "{half}");
}

#[test]
fn every_format_can_be_written_and_read_back() {
    let d = Dir::new("write");
    let l: Vec<f32> = (0..48000).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
    let r: Vec<f32> = (0..48000).map(|i| (i as f32 * 0.09).sin() * 0.25).collect();
    for f in Format::ALL {
        for bits in if f.exact() { vec![16, 24, 32] } else { vec![24] } {
            let p = d.0.join(format!("x{bits}.{}", f.ending()));
            write(&p, &l, &r, 48000, f, Quality { bits, ..Quality::default() }).unwrap_or_else(|e| panic!("{f:?} {bits}: {e}"));
            let s = Source::load(&p, 48000).unwrap();
            if f.exact() {
                assert_eq!(s.pcm.len(), 48000);
                let worst = l.iter().zip(&s.pcm.l).chain(r.iter().zip(s.pcm.right())).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
                let step = if bits == 16 { 1.0 / 32768.0 } else { 1.0 / 8_388_608.0 };
                assert!(worst <= step * 2.1, "{f:?} {bits}: off by {} steps", worst / step);
            }
            assert_eq!(Format::from_path(&p), Some(f));
        }
    }
    assert!(!std::fs::read_dir(&d.0).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().contains(".part")));
}

#[test]
fn video_frames_cuts_and_new_sound() {
    let d = Dir::new("video");
    // One second red, one second blue, with a moving pattern in the second half.
    d.ffmpeg("-f lavfi -i color=red:s=320x240:r=30:d=1 -f lavfi -i testsrc=s=320x240:r=30:d=1 -f lavfi -i sine=duration=2 -filter_complex [0][1]concat=n=2:v=1[v] -map [v] -map 2 -pix_fmt yuv420p v.mp4");
    let v = d.0.join("v.mp4");
    let info = probe(&v).unwrap();
    let (fps, w, h) = info.video.unwrap();
    assert_eq!((fps, w, h, info.audio.is_some()), (FrameRate::whole(30), 320, 240, true));
    let p = Preview::open(&v, fps, info.len, || {}).unwrap();
    let start = std::time::Instant::now();
    while p.motion().len() < 60 && start.elapsed().as_secs() < 20 {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!((p.ready(), p.is_done(), p.error()), (60, true, None));
    let f = p.frame(10).unwrap();
    assert_eq!((f.width, f.height), (320, 240));
    assert!(f.rgb[0] > 200 && f.rgb[2] < 60, "{:?}", &f.rgb[..3]);
    assert_eq!(cuts(&p.motion()), vec![30]);

    let quiet = vec![0.0; 96000];
    mux(&v, &quiet, &quiet, 48000, &d.0.join("out.mp4"), Quality::default()).unwrap();
    let s = Source::load(&d.0.join("out.mp4"), 48000).unwrap();
    assert!(s.pcm.l.iter().all(|x| x.abs() < 1e-3));
    assert!((probe(&d.0.join("out.mp4")).unwrap().len - Time::from_secs(2.0)).abs() < Time::from_ms(50.0));
    assert!(mux(&v, &quiet, &quiet, 48000, &v, Quality::default()).is_err());
}

#[test]
fn sounds_load_in_the_background() {
    let d = Dir::new("pool");
    d.ffmpeg("-f lavfi -i sine=frequency=440:sample_rate=48000:duration=1 a.wav");
    let (a, b) = (d.0.join("a.wav"), d.0.join("nope.wav"));
    let mut pool = Pool::new(48000, || {});
    pool.request(&a);
    pool.request(&b);
    assert_eq!(pool.wait().len(), 1);
    assert!(pool.get(&a).is_some() && pool.error(&b).is_some());
    let mut c = foley_core::Project::default().blank_clip(1, Time::ZERO, Time::from_secs(1.0));
    c.speed = 2.0;
    assert!(pool.variant(&a, Variant::of(&c)).is_none());
    pool.wait();
    let v = pool.variant(&a, Variant::of(&c)).unwrap();
    assert_eq!(v.pcm.len(), 24000);
    assert!((freq(&v.pcm.l[4000..20000], 48000.0) - 880.0).abs() < 1.0);
    c.keep_pitch = true;
    pool.variant(&a, Variant::of(&c));
    pool.wait();
    let v = pool.variant(&a, Variant::of(&c)).unwrap();
    assert!((freq(&v.pcm.l[6000..18000], 48000.0) - 440.0).abs() < 4.0);
}
