//! Speakers and headphones.

use crate::Player;
use cpal::{
    BufferSize, ErrorKind, HostId, InterfaceType, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub id: String,
    pub name: String,
    pub bluetooth: bool,
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum DeviceError {
    #[error("No sound output was found")]
    None,
    #[error("No microphone was found")]
    NoInput,
    #[error(
        "The microphone could not hear the test sounds clearly. Turn the speaker up a little, move the microphone closer, and try again"
    )]
    NotHeard,
    #[error("The delay of this speaker kept changing while it was measured. Try again in a moment")]
    Unsteady,
    #[error("The sound output \"{0}\" is not there any more")]
    Gone(String),
    #[error("The sound output could not be opened: {0}")]
    Open(String),
}

pub(crate) fn host() -> cpal::Host {
    cpal::host_from_id(HostId::PipeWire).unwrap_or_else(|_| cpal::default_host())
}

pub(crate) fn info(d: &cpal::Device) -> Option<Info> {
    let (id, about) = (d.id().ok()?, d.description().ok()?);
    Some(Info { id: id.id().to_string(), name: about.name().to_string(), bluetooth: about.interface_type() == InterfaceType::Bluetooth })
}

/// The device with an id.
pub(crate) fn find(list: Result<impl Iterator<Item = cpal::Device>, cpal::Error>, id: &str) -> Result<cpal::Device, DeviceError> {
    let mut list = list.map_err(|e| DeviceError::Open(e.to_string()))?;
    list.find(|d| d.id().is_ok_and(|i| i.id() == id)).ok_or_else(|| DeviceError::Gone(id.into()))
}

/// Outputs a person would recognise, without the plumbing in between.
pub fn outputs() -> Vec<Info> {
    let Ok(all) = host().output_devices() else { return vec![] };
    let mut list: Vec<Info> =
        all.filter_map(|d| info(&d)).filter(|i| !matches!(i.id.as_str(), "sink_default" | "output_default" | "input_default")).collect();
    list.retain(|i| !i.id.starts_with("output.") && !i.id.starts_with("input."));
    list.dedup_by(|a, b| a.id == b.id);
    list
}

/// An open output. Closes when dropped.
pub struct Output {
    _stream: cpal::Stream,
    pub info: Info,
    lost: Arc<AtomicBool>,
    dropouts: Arc<AtomicU32>,
}

impl Output {
    /// Opens an output by its id, or the system's default. The player is
    /// shared so it can move to another output while it keeps its state. The
    /// audio thread only ever tries the lock and never waits for it.
    pub fn open(id: Option<&str>, player: Arc<Mutex<Player>>, rate: u32, buffer: Option<u32>) -> Result<Self, DeviceError> {
        let host = host();
        let device = match id {
            Some(id) => {
                let mut all = host.output_devices().map_err(|e| DeviceError::Open(e.to_string()))?;
                all.find(|d| d.id().is_ok_and(|i| i.id() == id)).ok_or_else(|| DeviceError::Gone(id.into()))?
            }
            None => host.default_output_device().ok_or(DeviceError::None)?,
        };
        let info = info(&device).ok_or(DeviceError::None)?;
        let config = StreamConfig { channels: 2, sample_rate: rate, buffer_size: buffer.map_or(BufferSize::Default, BufferSize::Fixed) };
        let lost = Arc::new(AtomicBool::new(false));
        let dropouts = Arc::new(AtomicU32::new(0));
        let (l2, d2, d3) = (lost.clone(), dropouts.clone(), dropouts.clone());
        let stream = device
            .build_output_stream(
                config,
                move |out: &mut [f32], about: &cpal::OutputCallbackInfo| {
                    let t = about.timestamp();
                    let delay = t.playback.saturating_duration_since(t.callback);
                    match player.try_lock() {
                        Ok(mut p) => p.fill(out, 2, delay),
                        Err(_) => {
                            out.fill(0.0);
                            d3.fetch_add(1, Relaxed);
                        }
                    }
                },
                move |e| match e.kind() {
                    ErrorKind::Xrun => {
                        d2.fetch_add(1, Relaxed);
                    }
                    ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated => l2.store(true, Relaxed),
                    _ => {}
                },
                None,
            )
            .map_err(|e| DeviceError::Open(e.to_string()))?;
        stream.play().map_err(|e| DeviceError::Open(e.to_string()))?;
        Ok(Output { _stream: stream, info, lost, dropouts })
    }

    pub fn is_lost(&self) -> bool {
        self.lost.load(Relaxed)
    }
    pub fn dropouts(&self) -> u32 {
        self.dropouts.load(Relaxed)
    }
}
