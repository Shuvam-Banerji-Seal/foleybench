//! The part that runs in the background: it sits in front of the speakers,
//! and tells windows how things are going.
//!
//! For every speaker with an equaliser there is a pair of streams. The first
//! looks like a speaker to the system. WirePlumber calls such a pair a smart
//! filter and puts it between all programs and the real speaker by itself, so
//! volume keys and the choice of speaker work as always. When this process
//! ends, sound goes straight to the speaker again.

use crate::{
    chain::{Chain, Plan},
    model::{RATE, Settings, Speaker},
    talk::{Ask, Info, News, Server},
};
use foley_dsp::analysis::Spectrum;
use pipewire::{
    self as pw, keys,
    loop_::Timeout,
    metadata::{Metadata, MetadataListener},
    node::{Node, NodeListener},
    properties::properties,
    spa::{self, pod::Pod},
    stream::{StreamFlags, StreamListener, StreamRc},
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

type Failure = Box<dyn std::error::Error>;

/// The most samples in one go. PipeWire's own limit is 8192.
const BIG: usize = 8192;
/// Bars of the spectrum.
pub const BARS: usize = 120;

/// The highest values since somebody last looked.
#[derive(Default)]
struct Meters {
    input: [AtomicU32; 2],
    output: [AtomicU32; 2],
    cut: AtomicU32,
}

fn raise(a: &AtomicU32, v: f32) {
    // Levels are never negative, and such numbers sort like their bits.
    a.fetch_max(v.abs().to_bits(), Relaxed);
}
fn take(a: &AtomicU32) -> f32 {
    f32::from_bits(a.swap(0, Relaxed))
}

/// What both streams of a filter share. They run on the same thread, one
/// after the other, so the lock is always free.
struct Work {
    chain: Chain,
    plans: rtrb::Consumer<Plan>,
    tap: rtrb::Producer<f32>,
    l: Vec<f32>,
    r: Vec<f32>,
    n: usize,
}

struct Filter {
    // Listeners go before the streams they listen to.
    _listeners: (StreamListener<()>, StreamListener<()>),
    _streams: (StreamRc, StreamRc),
    plans: rtrb::Producer<Plan>,
    tap: rtrb::Consumer<f32>,
    meters: Arc<Meters>,
    spectrum: Spectrum,
}

fn format() -> Result<Vec<u8>, Failure> {
    let mut a = spa::param::audio::AudioInfoRaw::new();
    a.set_format(spa::param::audio::AudioFormat::F32P);
    a.set_rate(RATE as u32);
    a.set_channels(2);
    let mut at = [0; spa::param::audio::MAX_CHANNELS];
    at[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
    at[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
    a.set_position(at);
    let object = spa::pod::Object { type_: spa::sys::SPA_TYPE_OBJECT_Format, id: spa::sys::SPA_PARAM_EnumFormat, properties: a.into() };
    let made = spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(vec![]), &spa::pod::Value::Object(object));
    Ok(made.map_err(|e| format!("{e:?}"))?.0.into_inner())
}

fn read(from: &[u8], to: &mut [f32]) {
    for (x, b) in to.iter_mut().zip(from.as_chunks::<4>().0) {
        *x = f32::from_le_bytes(*b);
    }
}
fn write(from: &[f32], to: &mut [u8]) {
    for (x, b) in from.iter().zip(to.as_chunks_mut::<4>().0) {
        *b = x.to_le_bytes();
    }
}

impl Filter {
    fn new(core: &pw::core::CoreRc, target: &str, name: &str, plan: &Plan) -> Result<Self, Failure> {
        let (plans, plans_in) = rtrb::RingBuffer::new(64);
        let (tap_out, tap) = rtrb::RingBuffer::new(1 << 14);
        let meters = Arc::new(Meters::default());
        let work = Work { chain: Chain::new(plan), plans: plans_in, tap: tap_out, l: vec![0.0; BIG], r: vec![0.0; BIG], n: 0 };
        let work = Arc::new(Mutex::new(work));
        let group = format!("speaker-eq-{target}");
        let quoted = serde_json::to_string(target)?;

        let output = StreamRc::new(
            core.clone(),
            "Speaker EQ",
            properties! {
                *keys::MEDIA_TYPE => "Audio",
                *keys::MEDIA_CATEGORY => "Playback",
                *keys::MEDIA_CLASS => "Stream/Output/Audio",
                *keys::NODE_NAME => format!("speaker-eq-out.{target}"),
                *keys::NODE_DESCRIPTION => format!("Speaker EQ for {name}"),
                *keys::NODE_PASSIVE => "true",
                "node.group" => group.clone(),
                "node.link-group" => group.clone(),
                "target.object" => target,
                "state.restore-props" => "false",
                "audio.position" => "[ FL FR ]",
            },
        )?;
        let shared = work.clone();
        let seen = meters.clone();
        let heard = output
            .add_local_listener::<()>()
            .process(move |s, _| {
                let Some(mut b) = s.dequeue_buffer() else { return };
                let Ok(w) = shared.try_lock() else { return };
                let datas = b.datas_mut();
                for (d, x) in datas.iter_mut().zip([&w.l, &w.r]) {
                    let room = d.data().map_or(0, |bytes| {
                        let n = w.n.min(bytes.len() / 4);
                        write(&x[..n], bytes);
                        n
                    });
                    let c = d.chunk_mut();
                    (*c.offset_mut(), *c.stride_mut(), *c.size_mut()) = (0, 4, room as u32 * 4);
                }
                for (m, x) in seen.output.iter().zip([&w.l, &w.r]) {
                    raise(m, x[..w.n].iter().fold(0.0, |a: f32, v| a.max(v.abs())));
                }
            })
            .register()?;

        let input = StreamRc::new(
            core.clone(),
            "Speaker EQ",
            properties! {
                *keys::MEDIA_TYPE => "Audio",
                *keys::MEDIA_CATEGORY => "Capture",
                *keys::MEDIA_CLASS => "Audio/Sink",
                *keys::NODE_NAME => format!("speaker-eq.{target}"),
                *keys::NODE_DESCRIPTION => format!("Speaker EQ ({name})"),
                *keys::NODE_VIRTUAL => "true",
                "node.group" => group.clone(),
                "node.link-group" => group.clone(),
                "filter.smart" => "true",
                "filter.smart.name" => group,
                "filter.smart.target" => format!("{{ \"node.name\": {quoted} }}"),
                "audio.position" => "[ FL FR ]",
            },
        )?;
        let next = output.clone();
        let seen = meters.clone();
        let fed = input
            .add_local_listener::<()>()
            .process(move |s, _| {
                {
                    let Some(mut b) = s.dequeue_buffer() else { return };
                    let Ok(mut w) = work.try_lock() else { return };
                    let w = &mut *w;
                    while let Ok(p) = w.plans.pop() {
                        w.chain.set(&p);
                    }
                    let datas = b.datas_mut();
                    let mut n = BIG;
                    for (d, x) in datas.iter_mut().zip([&mut w.l, &mut w.r]) {
                        let (at, size) = (d.chunk().offset() as usize, d.chunk().size() as usize);
                        let bytes = d.data().and_then(|b| b.get(at..(at + size).min(b.len()))).unwrap_or(&[]);
                        n = n.min(bytes.len() / 4);
                        read(bytes, x);
                    }
                    w.n = if datas.len() < 2 { 0 } else { n };
                    let (l, r) = (&mut w.l[..w.n], &mut w.r[..w.n]);
                    for (m, x) in seen.input.iter().zip([&*l, &*r]) {
                        raise(m, x.iter().fold(0.0, |a: f32, v| a.max(v.abs())));
                    }
                    w.chain.run(l, r);
                    raise(&seen.cut, w.chain.reduction());
                    for (a, b) in l.iter().zip(&*r) {
                        // When nobody looks, this is full, and that is fine.
                        let _ = w.tap.push((a + b) * 0.5);
                    }
                }
                let _ = next.trigger_process();
            })
            .register()?;

        let pod = format()?;
        let flags = StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS;
        let params = || Pod::from_bytes(&pod).ok_or("the sound format is not valid");
        input.connect(spa::utils::Direction::Input, None, flags, &mut [params()?])?;
        output.connect(spa::utils::Direction::Output, None, flags | StreamFlags::TRIGGER, &mut [params()?])?;
        Ok(Filter { _listeners: (fed, heard), _streams: (input, output), plans, tap, meters, spectrum: Spectrum::new(RATE, BARS) })
    }
}

/// A speaker the system knows.
struct Sink {
    id: u32,
    node: String,
    name: String,
    /// In decibels.
    volume: f32,
    channels: u32,
}

#[derive(Default)]
struct World {
    sinks: RefCell<Vec<Sink>>,
    default: RefCell<Option<String>>,
    changed: Cell<bool>,
    /// The volume of a speaker moved.
    turned: Cell<bool>,
}

impl World {
    fn sink(&self, id: u32, f: impl FnOnce(&mut Sink) -> bool) {
        if let Some(s) = self.sinks.borrow_mut().iter_mut().find(|s| s.id == id)
            && f(s)
        {
            self.turned.set(true);
        }
    }
}

/// The volume in a node's properties, in decibels.
fn volume(pod: &Pod) -> Option<f32> {
    use spa::pod::{Value, ValueArray};
    let (_, v) = spa::pod::deserialize::PodDeserializer::deserialize_any_from(pod.as_bytes()).ok()?;
    let Value::Object(o) = v else { return None };
    let v = o.properties.into_iter().find(|p| p.key == spa::sys::SPA_PROP_channelVolumes)?.value;
    let Value::ValueArray(ValueArray::Float(v)) = v else { return None };
    let loudest = v.iter().copied().fold(0.0, f32::max);
    Some(foley_dsp::db(loudest).max(-90.0))
}

/// Runs until somebody asks it to stop, or the sound system goes away.
pub fn run() -> Result<(), Failure> {
    let (wake, asks) = pw::channel::channel::<Ask>();
    let server = Server::start(move |a| {
        let _ = wake.send(a);
    })?;
    pw::init();
    let main = pw::main_loop::MainLoopRc::new(None)?;
    let inbox: Rc<RefCell<Vec<Ask>>> = Rc::default();
    let _inbox = asks.attach(main.loop_(), {
        let inbox = inbox.clone();
        move |a| inbox.borrow_mut().push(a)
    });
    let mut settings = Settings::load();
    let mut save_at: Option<Instant> = None;
    // The sound system can be restarted, which ends the connection.
    let mut tries = 0;
    loop {
        let began = Instant::now();
        match connected(&main, &server, &inbox, &mut settings, &mut save_at) {
            Ok(true) => break,
            Ok(false) => {}
            Err(e) => eprintln!("speaker-eq: {e}"),
        }
        tries = if began.elapsed() > Duration::from_secs(10) { 0 } else { tries + 1 };
        if tries > 60 {
            return Err("The sound system does not answer. Is PipeWire running?".into());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    if save_at.is_some() {
        settings.save()?;
    }
    Ok(())
}

/// One connection to PipeWire. Returns true when asked to stop.
fn connected(
    main: &pw::main_loop::MainLoopRc,
    server: &Server,
    inbox: &Rc<RefCell<Vec<Ask>>>,
    settings: &mut Settings,
    save_at: &mut Option<Instant>,
) -> Result<bool, Failure> {
    let context = pw::context::ContextRc::new(main, None)?;
    let core = context.connect_rc(None)?;
    let lost = Rc::new(Cell::new(false));
    let _core = core
        .add_listener_local()
        .error({
            let lost = lost.clone();
            move |id, _, _, text| {
                // Only trouble with the connection itself is the end of it.
                if id == pw::core::PW_ID_CORE {
                    eprintln!("speaker-eq: {text}");
                    lost.set(true);
                }
            }
        })
        .register();
    let world: Rc<World> = Rc::default();
    let registry = core.get_registry_rc()?;
    let meta: Rc<RefCell<Option<(Metadata, MetadataListener)>>> = Rc::default();
    let nodes: Rc<RefCell<BTreeMap<u32, (Node, NodeListener)>>> = Rc::default();
    let _registry = registry
        .add_listener_local()
        .global({
            let (world, meta, nodes, registry) = (world.clone(), meta.clone(), nodes.clone(), registry.downgrade());
            move |g| {
                let Some(p) = g.props else { return };
                if g.type_ == pw::types::ObjectType::Metadata && p.get("metadata.name") == Some("default") {
                    let Some(m) = registry.upgrade().and_then(|r| r.bind::<Metadata, _>(g).ok()) else { return };
                    let world = world.clone();
                    let l = m
                        .add_listener_local()
                        .property(move |_, key, _, value| {
                            if key == Some("default.audio.sink") {
                                let name = value.and_then(|v| serde_json::from_str::<serde_json::Value>(v).ok());
                                *world.default.borrow_mut() = name.and_then(|v| Some(v.get("name")?.as_str()?.to_string()));
                                world.changed.set(true);
                            }
                            0
                        })
                        .register();
                    *meta.borrow_mut() = Some((m, l));
                }
                // Real speakers belong to a device. Virtual ones do not.
                let Some(node) = p.get("node.name").filter(|_| p.get("media.class") == Some("Audio/Sink") && p.get("device.id").is_some())
                else {
                    return;
                };
                let name = p.get("node.description").or(p.get("node.nick")).unwrap_or(node);
                world.sinks.borrow_mut().push(Sink { id: g.id, node: node.into(), name: name.into(), volume: 0.0, channels: 2 });
                world.changed.set(true);
                // Volume and channels are not in the list, so ask the node.
                let Some(n) = registry.upgrade().and_then(|r| r.bind::<Node, _>(g).ok()) else { return };
                let (id, w, v) = (g.id, world.clone(), world.clone());
                let l = n
                    .add_listener_local()
                    .info(move |i| {
                        let c = i.n_input_ports();
                        w.sink(id, |s| c > 0 && std::mem::replace(&mut s.channels, c) != c);
                    })
                    .param(move |_, _, _, _, pod| {
                        if let Some(db) = pod.and_then(volume) {
                            v.sink(id, |s| (std::mem::replace(&mut s.volume, db) - db).abs() > 0.01);
                        }
                    })
                    .register();
                n.subscribe_params(&[spa::param::ParamType::Props]);
                nodes.borrow_mut().insert(id, (n, l));
            }
        })
        .global_remove({
            let (world, nodes) = (world.clone(), nodes.clone());
            move |id| {
                nodes.borrow_mut().remove(&id);
                let mut s = world.sinks.borrow_mut();
                let n = s.len();
                s.retain(|s| s.id != id);
                if s.len() != n {
                    world.changed.set(true);
                }
            }
        })
        .register();

    let mut filters: BTreeMap<String, Filter> = BTreeMap::new();
    let mut looked = Instant::now();
    world.changed.set(true);
    loop {
        let busy = server.watchers() > 0;
        main.loop_().iterate(Timeout::Finite(if busy { Duration::from_millis(33) } else { Duration::from_millis(1000) }));
        if lost.get() {
            return Ok(false);
        }
        let asks: Vec<Ask> = inbox.borrow_mut().drain(..).collect();
        for a in asks {
            let from = match a {
                Ask::Quit => return Ok(true),
                Ask::Hello(from) => {
                    server.send_to(from, &News::Settings(settings.clone()));
                    world.changed.set(true);
                    continue;
                }
                Ask::Speaker(from, node, s) => {
                    let volume = world.sinks.borrow().iter().find(|s| s.node == node).map_or(0.0, |s| s.volume);
                    if let Some(f) = filters.get_mut(&node) {
                        // A full queue means the sound is paused. The last
                        // settings are sent again below.
                        if f.plans.push(Plan::new(&s, volume)).is_err() {
                            filters.remove(&node);
                        }
                    }
                    settings.speakers.insert(node, s);
                    world.changed.set(true);
                    from
                }
                Ask::Presets(from, p) => {
                    settings.presets = p;
                    from
                }
            };
            *save_at = Some(Instant::now() + Duration::from_millis(600));
            // The sender knows already, and may have moved on since.
            server.send_except(from, &News::Settings(settings.clone()));
        }
        if save_at.is_some_and(|t| t <= Instant::now()) {
            *save_at = None;
            if let Err(e) = settings.save() {
                eprintln!("speaker-eq: the settings could not be saved: {e}");
            }
        }
        let turned = world.turned.replace(false);
        if turned {
            for s in world.sinks.borrow().iter() {
                let (Some(f), Some(k)) = (filters.get_mut(&s.node), settings.speakers.get(&s.node)) else { continue };
                if k.loudness > 0.0 {
                    // If it does not fit, sound is paused, and a new one is made.
                    if f.plans.push(Plan::new(k, s.volume)).is_err() {
                        filters.remove(&s.node);
                        world.changed.set(true);
                    }
                }
            }
        }
        if world.changed.replace(false) || turned {
            let sinks = world.sinks.borrow();
            // Two channels only: a filter would fold surround sound down.
            filters.retain(|n, _| sinks.iter().any(|s| s.node == *n && s.channels <= 2));
            for s in sinks.iter() {
                let known =
                    settings.speakers.entry(s.node.clone()).or_insert_with(|| Speaker { name: s.name.clone(), ..Default::default() });
                known.name.clone_from(&s.name);
                // Speakers that never had an equaliser are left alone. One
                // that is switched off stays in place, so comparing is instant.
                if known.on && s.channels <= 2 && !filters.contains_key(&s.node) {
                    match Filter::new(&core, &s.node, &s.name, &Plan::new(known, s.volume)) {
                        Ok(f) => {
                            filters.insert(s.node.clone(), f);
                        }
                        Err(e) => eprintln!("speaker-eq: {}: {e}", s.name),
                    }
                }
            }
            let default = world.default.borrow();
            let list = sinks.iter().map(|s| Info {
                node: s.node.clone(),
                name: s.name.clone(),
                current: default.as_ref() == Some(&s.node),
                running: filters.contains_key(&s.node),
                volume: s.volume,
                channels: s.channels,
            });
            server.send(&News::Speakers(list.collect()));
        }
        if busy {
            let fall = looked.elapsed().as_secs_f32() * 60.0;
            looked = Instant::now();
            for (node, f) in &mut filters {
                let n = f.tap.slots();
                if let Ok(c) = f.tap.read_chunk(n) {
                    c.into_iter().for_each(|x| f.spectrum.push(x));
                }
                if n == 0 {
                    (0..1600).for_each(|_| f.spectrum.push(0.0));
                }
                f.spectrum.update(fall);
                server.send(&News::Levels {
                    node: node.clone(),
                    input: [0, 1].map(|i| take(&f.meters.input[i])),
                    output: [0, 1].map(|i| take(&f.meters.output[i])),
                    cut: take(&f.meters.cut),
                    bars: f.spectrum.bars.iter().map(|b| b.round() as i16).collect(),
                });
            }
        }
    }
}
