//! The process in which a plugin runs.

use crate::{
    Knob, Plugin, RUN, SCAN,
    remote::{HELLO, PACKET},
};
use clack_extensions::{
    audio_ports::{AudioPortInfoBuffer, PluginAudioPorts},
    latency::PluginLatency,
    params::{ParamInfoBuffer, ParamInfoFlags, PluginParams},
};
use clack_host::{events::event_types::ParamValueEvent, prelude::*, utils::ClapId};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
    process::ExitCode,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::Duration,
};

#[derive(Default)]
struct Shared {
    callback: AtomicBool,
}
impl SharedHandler<'_> for Shared {
    fn request_restart(&self) {}
    fn request_process(&self) {}
    fn request_callback(&self) {
        self.callback.store(true, Relaxed);
    }
}

struct Host;
impl HostHandlers for Host {
    type Shared<'a> = Shared;
    type MainThread<'a> = ();
    type AudioProcessor<'a> = ();
}

/// Runs a worker. Returns when its work is done or nobody listens any more.
pub fn worker(args: &[String]) -> ExitCode {
    // Plugins like to print things. The real output is only for us.
    let out = rustix::io::dup(std::io::stdout()).map(File::from);
    if let Ok(null) = File::options().write(true).open("/dev/null") {
        let _ = rustix::stdio::dup2_stdout(&null);
    }
    let Ok(mut out) = out else { return ExitCode::FAILURE };
    let Ok(mut why) = out.try_clone() else { return ExitCode::FAILURE };
    let done = match args {
        [mode, path] if mode == SCAN => list(Path::new(path)).map(|p| {
            let _ = out.write_all(serde_json::to_string(&p).unwrap_or_default().as_bytes());
        }),
        [mode, path, id, rate] if mode == RUN => {
            if path == "/fake" {
                fake(out);
                Ok(())
            } else {
                run(Path::new(path), id, rate.parse().unwrap_or(48_000.0), out)
            }
        }
        _ => Err("This is not meant to be started by hand.".into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // Whoever started the search shows the reason.
            if args.first().is_some_and(|a| a == SCAN) {
                let _ = write!(why, "{e}");
            }
            ExitCode::FAILURE
        }
    }
}

type Failure = Box<dyn std::error::Error>;

#[allow(unsafe_code)]
fn load(path: &Path) -> Result<PluginEntry, Failure> {
    // SAFETY: none is possible, this runs foreign code. That is why it happens
    // in a process of its own.
    Ok(unsafe { PluginEntry::load(path) }?)
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).trim().to_string()
}

fn open(entry: &PluginEntry, id: &std::ffi::CStr) -> Result<PluginInstance<Host>, Failure> {
    let host = HostInfo::new("Foleybench", "Foleybench", "https://github.com/Shuvam-Banerji-Seal/foleybench", env!("CARGO_PKG_VERSION"))?;
    Ok(PluginInstance::<Host>::new(|_| Shared::default(), |_| (), entry, id, &host)?)
}

/// Channels of every input and output port.
fn ports(p: &mut PluginInstance<Host>) -> (Vec<u32>, Vec<u32>) {
    let h = p.plugin_handle();
    let Some(ext) = h.shared().get_extension::<PluginAudioPorts>() else { return (vec![2], vec![2]) };
    let read = |input: bool| {
        let mut b = AudioPortInfoBuffer::new();
        (0..ext.count(&h, input)).filter_map(|i| Some(ext.get(&h, i, input, &mut b)?.channel_count.min(16))).collect()
    };
    (read(true), read(false))
}

fn latency(p: &mut PluginInstance<Host>) -> u32 {
    let h = p.plugin_handle();
    h.shared().get_extension::<PluginLatency>().map_or(0, |l| l.get(&h)).min(48_000)
}

const FRAMES: u32 = PACKET as u32;

fn config(rate: f64) -> PluginAudioConfiguration {
    PluginAudioConfiguration { sample_rate: rate, min_frames_count: 1, max_frames_count: FRAMES }
}

fn list(path: &Path) -> Result<Vec<Plugin>, Failure> {
    let entry = load(path)?;
    let factory = entry.get_plugin_factory().ok_or("It contains no plugins.")?;
    let mut out = vec![];
    for d in factory.plugin_descriptors() {
        let Some(id) = d.id() else { continue };
        let Ok(mut p) = open(&entry, id) else { continue };
        let (ins, outs) = ports(&mut p);
        // Instruments have nothing to put the sound into.
        if ins.first().is_none_or(|c| *c == 0) || outs.first().is_none_or(|c| *c == 0) {
            continue;
        }
        let mut knobs = vec![];
        {
            let h = p.plugin_handle();
            if let Some(ext) = h.shared().get_extension::<PluginParams>() {
                let mut b = ParamInfoBuffer::new();
                for i in 0..ext.count(&h).min(2000) {
                    let Some(k) = ext.get_info(&h, i, &mut b) else { continue };
                    if k.flags.intersects(ParamInfoFlags::IS_HIDDEN | ParamInfoFlags::IS_READONLY) || k.max_value <= k.min_value {
                        continue;
                    }
                    let (module, name) = (text(k.module), text(k.name));
                    let name = if module.is_empty() || name.contains(&module) {
                        name
                    } else {
                        format!("{}: {name}", module.trim_matches('/').replace('/', " "))
                    };
                    let count = k.max_value - k.min_value;
                    let stepped = k.flags.contains(ParamInfoFlags::IS_STEPPED) && k.min_value == 0.0 && count <= 64.0;
                    let mut steps = vec![];
                    if stepped {
                        for s in 0..=count as usize {
                            let mut buf = [0u8; 128];
                            steps.push(ext.value_to_text(&h, k.id, s as f64, &mut buf).ok().map_or(s.to_string(), |t| text(t)));
                        }
                    }
                    knobs.push(Knob { id: k.id.get(), name, min: k.min_value, max: k.max_value, default: k.default_value, steps });
                }
            }
        }
        // Some only know their delay once they are switched on.
        let ready = p.activate(|_, _| (), config(48_000.0))?;
        let late = latency(&mut p);
        p.deactivate(ready);
        out.push(Plugin {
            path: path.into(),
            id: id.to_string_lossy().into(),
            name: d.name().map(|n| n.to_string_lossy().into()).unwrap_or_default(),
            maker: d.vendor().map(|n| n.to_string_lossy().into()).unwrap_or_default(),
            latency: late,
            knobs,
        });
    }
    Ok(out)
}

/// What the mixer sends.
enum Message {
    Sound(usize),
    Set(u32, f64),
    Reset,
}

fn next(from: &mut impl Read, l: &mut [f32], r: &mut [f32]) -> std::io::Result<Message> {
    let mut head = [0u8; 1];
    from.read_exact(&mut head)?;
    let mut four = [0u8; 4];
    Ok(match head[0] {
        b'A' => {
            from.read_exact(&mut four)?;
            let n = (u32::from_le_bytes(four) as usize).min(PACKET);
            let mut data = [0u8; PACKET * 8];
            from.read_exact(&mut data[..n * 8])?;
            for (i, f) in data[..n * 8].as_chunks::<8>().0.iter().enumerate() {
                l[i] = f32::from_le_bytes([f[0], f[1], f[2], f[3]]);
                r[i] = f32::from_le_bytes([f[4], f[5], f[6], f[7]]);
            }
            Message::Sound(n)
        }
        b'P' => {
            from.read_exact(&mut four)?;
            let mut eight = [0u8; 8];
            from.read_exact(&mut eight)?;
            Message::Set(u32::from_le_bytes(four), f64::from_le_bytes(eight))
        }
        _ => Message::Reset,
    })
}

fn answer(out: &mut impl Write, l: &[f32], r: &[f32]) -> std::io::Result<()> {
    let mut data = [0u8; PACKET * 8];
    for (i, f) in data.as_chunks_mut::<8>().0.iter_mut().enumerate().take(l.len()) {
        f[..4].copy_from_slice(&l[i].to_le_bytes());
        f[4..].copy_from_slice(&r[i].to_le_bytes());
    }
    out.write_all(&data[..l.len() * 8])
}

/// Tells the mixer that the plugin is ready, and how late its sound is.
fn hello(out: &mut File, latency: u32) -> std::io::Result<()> {
    out.write_all(&[HELLO, latency.to_le_bytes()].concat())
}

fn run(path: &Path, id: &str, rate: f64, mut out: File) -> Result<(), Failure> {
    let entry = load(path)?;
    let id = std::ffi::CString::new(id)?;
    let mut p = open(&entry, &id)?;
    let (ins, outs) = ports(&mut p);
    let ready = p.activate(|_, _| (), config(rate))?;
    hello(&mut out, latency(&mut p))?;
    let done = AtomicBool::new(false);
    let ready = std::thread::scope(|s| {
        let sound = s.spawn(|| {
            let mut proc = ready.start_processing().ok()?;
            let mut stdin = std::io::BufReader::with_capacity(1 << 16, std::io::stdin().lock());
            let (mut l, mut r) = ([0f32; PACKET], [0f32; PACKET]);
            let make = |list: &[u32]| list.iter().map(|c| vec![vec![0f32; PACKET]; *c as usize]).collect::<Vec<_>>();
            let (mut inb, mut outb) = (make(&ins), make(&outs));
            let total = |l: &[u32]| l.iter().sum::<u32>() as usize;
            let (mut inp, mut outp) =
                (AudioPorts::with_capacity(total(&ins), ins.len()), AudioPorts::with_capacity(total(&outs), outs.len()));
            let mut events = EventBuffer::new();
            let mut heard = EventBuffer::new();
            let mut time = 0u64;
            while let Ok(m) = next(&mut stdin, &mut l, &mut r) {
                match m {
                    Message::Set(id, v) => {
                        if let Some(id) = ClapId::from_raw(id) {
                            events.push(&ParamValueEvent::new(0, id, Pckn::match_all(), v));
                        }
                    }
                    Message::Reset => proc.reset(),
                    Message::Sound(n) => {
                        for (c, b) in inb[0].iter_mut().enumerate() {
                            match (ins[0], c) {
                                (1, _) => (0..n).for_each(|i| b[i] = (l[i] + r[i]) * 0.5),
                                (_, 0) => b[..n].copy_from_slice(&l[..n]),
                                (_, 1) => b[..n].copy_from_slice(&r[..n]),
                                _ => {}
                            }
                        }
                        let input = inp.with_input_buffers(inb.iter_mut().map(|p| AudioPortBuffer {
                            latency: 0,
                            channels: AudioPortBufferType::f32_input_only(p.iter_mut().map(|c| InputChannel::variable(&mut c[..n]))),
                        }));
                        let mut output = outp.with_output_buffers(outb.iter_mut().map(|p| AudioPortBuffer {
                            latency: 0,
                            channels: AudioPortBufferType::f32_output_only(p.iter_mut().map(|c| &mut c[..n])),
                        }));
                        heard.clear();
                        let ok = proc
                            .process(
                                &input,
                                &mut output,
                                &InputEvents::from_buffer(&events),
                                &mut OutputEvents::from_buffer(&mut heard),
                                Some(time),
                                None,
                            )
                            .is_ok();
                        events.clear();
                        time += n as u64;
                        let main = &outb[0];
                        let (a, b) = (&main[0][..n], &main[if outs[0] > 1 { 1 } else { 0 }][..n]);
                        // A plugin that refuses lets the sound pass.
                        let sent = if ok { answer(&mut out, a, b) } else { answer(&mut out, &l[..n], &r[..n]) };
                        if sent.is_err() {
                            break;
                        }
                    }
                }
            }
            done.store(true, Relaxed);
            Some(proc.stop_processing())
        });
        // Plugins may ask for something to be done outside the audio thread.
        while !done.load(Relaxed) && !sound.is_finished() {
            if p.access_shared_handler(|h| h.callback.swap(false, Relaxed)) {
                p.call_on_main_thread_callback();
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        sound.join().ok().flatten()
    });
    if let Some(r) = ready {
        p.deactivate(r);
    }
    Ok(())
}

/// Stands in for a plugin in tests: halves the level, or crashes when asked.
fn fake(mut out: File) {
    let mut stdin = std::io::stdin().lock();
    let (mut l, mut r) = ([0f32; PACKET], [0f32; PACKET]);
    let mut gain = 0.5;
    if hello(&mut out, 0).is_err() {
        return;
    }
    while let Ok(m) = next(&mut stdin, &mut l, &mut r) {
        match m {
            Message::Set(1, v) => gain = v as f32,
            Message::Set(2, v) if v > 0.5 => std::process::abort(),
            Message::Sound(n) => {
                l.iter_mut().chain(&mut r).for_each(|v| *v *= gain);
                if answer(&mut out, &l[..n], &r[..n]).is_err() {
                    return;
                }
            }
            _ => {}
        }
    }
}
