//! The way to a plugin process and back, with a stand-in for the plugin.

use foley_dsp::{Fx, Slot, spec};
use std::time::Duration;

/// Registers the stand-in through the same path as a real plugin.
fn setup() {
    foley_plugins::set_program(env!("CARGO_BIN_EXE_foley-plugin-worker").into());
    let dir = std::env::temp_dir().join(format!("foley-plugins-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let knob =
        |id: u32, name: &str, default: f64| foley_plugins::Knob { id, name: name.into(), min: 0.0, max: 2.0, default, steps: vec![] };
    foley_plugins::add_for_test(&foley_plugins::Plugin {
        path: "/fake".into(),
        id: "fake".into(),
        name: "Fake".into(),
        maker: String::new(),
        latency: 0,
        knobs: vec![knob(1, "Gain", 0.5), knob(2, "Crash", 0.0)],
    });
}

fn feed(fx: &mut dyn Fx, x: &[f32], pause: bool) -> Vec<f32> {
    let (mut l, mut r) = (x.to_vec(), x.to_vec());
    for (i, (a, b)) in l.chunks_mut(64).zip(r.chunks_mut(64)).enumerate() {
        fx.run(a, b, None);
        if pause && i % 16 == 15 {
            // As a sound card would: 1024 samples, then a pause.
            std::thread::sleep(Duration::from_millis(8));
        }
    }
    l
}

/// Plays until the plugin is loaded and heard.
fn warm(fx: &mut dyn Fx) {
    for _ in 0..500 {
        let y = feed(fx, &[0.5; 1024], true);
        if (y[1023] - 0.25).abs() < 1e-6 {
            return;
        }
    }
    panic!("the plugin was never heard");
}

fn tone(n: usize) -> Vec<f32> {
    (0..n).map(|i| (i as f32 * 0.03).sin() * 0.5).collect()
}

#[test]
fn sound_comes_back_changed_and_on_time() {
    setup();
    let s = spec("clap:fake").expect("registered");
    let x = tone(48_000);
    // Rendering a file: nothing may be missing, however slow the plugin starts.
    let mut fx = s.make(48_000.0);
    fx.offline();
    let y = feed(&mut *fx, &x, false);
    let d = fx.latency();
    assert!((d..x.len()).all(|i| (y[i] - x[i - d] * 0.5).abs() < 1e-6));
    // Playing: at first the sound passes, then it has to be right and in time.
    let mut fx = s.make(48_000.0);
    fx.set(0, 0.5);
    warm(&mut *fx);
    fx.reset();
    let y = feed(&mut *fx, &x, true);
    let bad = (d..x.len()).filter(|i| (y[*i] - x[*i - d] * 0.5).abs() > 1e-6).count();
    assert_eq!(bad, 0, "{bad} samples are wrong");
    fx.set(0, 2.0);
    fx.reset();
    let y = feed(&mut *fx, &x, true);
    let bad = (d..x.len()).filter(|i| (y[*i] - x[*i - d] * 2.0).abs() > 1e-6).count();
    assert_eq!(bad, 0, "after a jump, {bad} samples are wrong");
}

#[test]
fn a_crash_lets_the_sound_pass() {
    setup();
    let mut slot = Slot::new(spec("clap:fake").expect("registered"), 48_000.0);
    let x = tone(60_000);
    let play = |slot: &mut Slot, x: &[f32]| {
        let (mut l, mut r) = (x.to_vec(), x.to_vec());
        for (i, (a, b)) in l.chunks_mut(64).zip(r.chunks_mut(64)).enumerate() {
            slot.run(a, b, None);
            if i % 16 == 15 {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        l
    };
    warm(&mut *slot.fx);
    foley_plugins::crashed();
    slot.fx.set(1, 1.0);
    let y = play(&mut slot, &x);
    let d = slot.latency();
    assert!((30_000..x.len()).all(|i| (y[i] - x[i - d]).abs() < 1e-6), "the sound did not go on");
    // The system may write a crash dump first, so the end is seen a bit later.
    let mut gone = vec![];
    for _ in 0..100 {
        play(&mut slot, &x[..4096]);
        gone = foley_plugins::crashed();
        if !gone.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(gone, vec!["Fake"]);
}

#[test]
fn a_file_that_is_no_plugin_is_reported() {
    setup();
    let dir = std::env::temp_dir().join(format!("foley-plugins-scan-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("broken.clap"), "not a library").unwrap();
    let bad = foley_plugins::scan(std::slice::from_ref(&dir), &dir.join("known.json"));
    assert_eq!(bad.len(), 1);
    assert!(!bad[0].1.is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}
