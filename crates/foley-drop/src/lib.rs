//! Receives files dropped onto a window on Wayland.
//!
//! The window library does not support this yet, so this listens beside it, on
//! the same connection. On X11 the window library does it by itself, and
//! [`Drops::watch`] returns `None`.

use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::{
    io::Read,
    os::fd::AsFd,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{Receiver, Sender, channel},
    },
    thread::JoinHandle,
};
use wayland_backend::client::Backend;
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::{DndAction, WlDataDeviceManager},
        wl_data_offer::{self, WlDataOffer},
        wl_registry::{self, WlRegistry},
        wl_seat::{self, WlSeat},
    },
};

const LIST: &str = "text/uri-list";

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Files are held over the window, at a place in logical pixels.
    Over(f64, f64),
    /// They left, or were let go.
    Gone,
    /// Let go at a place. One `file://` address or path per entry.
    Dropped(f64, f64, Vec<String>),
}

/// Listens until it is dropped. Drop it before the window goes away.
pub struct Drops {
    events: Receiver<Event>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drops {
    /// Starts listening. `wake` is called from another thread for every event.
    pub fn watch(window: &impl HasDisplayHandle, wake: impl Fn() + Send + 'static) -> Option<Self> {
        let RawDisplayHandle::Wayland(h) = window.display_handle().ok()?.as_raw() else { return None };
        // SAFETY: the pointer comes from a live window, and `Drops` stops its
        // thread before it goes away, which the caller does before the window.
        #[allow(unsafe_code)]
        let backend = unsafe { Backend::from_foreign_display(h.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        let (tx, events) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let thread = std::thread::Builder::new().name("drops".into()).spawn(move || {
            let mut state = State { tx, wake: Box::new(wake), offer: None, at: (0.0, 0.0) };
            // Without drag and drop the app still works, so errors only end this thread.
            let _ = listen(&conn, &mut state, &stop2);
        });
        Some(Drops { events, stop, thread: thread.ok() })
    }

    pub fn next(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }
}

impl Drop for Drops {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Offer {
    it: WlDataOffer,
    files: bool,
    /// Entered the window, as opposed to a clipboard offer.
    held: bool,
}

struct State {
    tx: Sender<Event>,
    wake: Box<dyn Fn() + Send>,
    offer: Option<Offer>,
    at: (f64, f64),
}

impl State {
    fn say(&self, e: Event) {
        let _ = self.tx.send(e);
        (self.wake)();
    }
}

fn listen(conn: &Connection, state: &mut State, stop: &AtomicBool) -> Result<(), Box<dyn std::error::Error>> {
    let (globals, mut queue) = registry_queue_init::<State>(conn)?;
    let qh = queue.handle();
    let seat: WlSeat = globals.bind(&qh, 1..=5, ())?;
    let manager: WlDataDeviceManager = globals.bind(&qh, 1..=3, ())?;
    let device = manager.get_data_device(&seat, &qh, ());
    while !stop.load(Relaxed) {
        queue.dispatch_pending(state)?;
        conn.flush()?;
        // Returns at least five times a second, to notice when to stop.
        let Some(guard) = queue.prepare_read() else { continue };
        let fd = guard.connection_fd();
        let mut fds = [PollFd::new(&fd, PollFlags::IN)];
        let ready = poll(&mut fds, Some(&Timespec { tv_sec: 0, tv_nsec: 200_000_000 })).unwrap_or(0) > 0;
        if ready {
            // Another thread may have read it already, which is not an error.
            let _ = guard.read();
        }
    }
    if device.version() >= 2 {
        device.release();
    }
    conn.flush()?;
    Ok(())
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(s: &mut Self, _: &WlDataDevice, e: wl_data_device::Event, _: &(), conn: &Connection, _: &QueueHandle<Self>) {
        use wl_data_device::Event as E;
        match e {
            E::DataOffer { id } => s.offer = Some(Offer { it: id, files: false, held: false }),
            E::Enter { serial, x, y, id: Some(_), .. } => {
                if let Some(o) = &mut s.offer {
                    o.held = true;
                    if o.files {
                        o.it.accept(serial, Some(LIST.into()));
                        if o.it.version() >= 3 {
                            o.it.set_actions(DndAction::Copy, DndAction::Copy);
                        }
                        s.at = (x, y);
                        s.say(Event::Over(x, y));
                    } else {
                        o.it.accept(serial, None);
                    }
                }
            }
            E::Motion { x, y, .. } => {
                s.at = (x, y);
                if s.offer.as_ref().is_some_and(|o| o.files && o.held) {
                    s.say(Event::Over(x, y));
                }
            }
            E::Leave => {
                if let Some(o) = s.offer.take_if(|o| o.held) {
                    o.it.destroy();
                    s.say(Event::Gone);
                }
            }
            E::Drop => {
                let Some(o) = s.offer.take_if(|o| o.held) else { return };
                let list = if o.files { read(&o.it, conn) } else { vec![] };
                if o.it.version() >= 3 && !list.is_empty() {
                    o.it.finish();
                }
                o.it.destroy();
                s.say(if list.is_empty() { Event::Gone } else { Event::Dropped(s.at.0, s.at.1, list) });
            }
            // A clipboard offer belongs to somebody else.
            E::Selection { .. } => {
                if let Some(o) = s.offer.take_if(|o| !o.held) {
                    o.it.destroy();
                }
            }
            _ => {}
        }
    }

    event_created_child!(State, WlDataDevice, [wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ())]);
}

/// Asks the other program for its list, and waits at most two seconds for it.
fn read(o: &WlDataOffer, conn: &Connection) -> Vec<String> {
    let Ok((from, to)) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC) else { return vec![] };
    o.receive(LIST.into(), to.as_fd());
    drop(to);
    if conn.flush().is_err() {
        return vec![];
    }
    let mut file = std::fs::File::from(from);
    let (mut data, mut buf) = (vec![], [0; 4096]);
    loop {
        let mut fds = [PollFd::new(&file, PollFlags::IN)];
        if poll(&mut fds, Some(&Timespec { tv_sec: 2, tv_nsec: 0 })).unwrap_or(0) == 0 {
            break;
        }
        match file.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => data.extend_from_slice(&buf[..n]),
        }
    }
    parse(&String::from_utf8_lossy(&data))
}

/// Lines starting with `#` are comments.
fn parse(text: &str) -> Vec<String> {
    text.lines().map(|l| l.trim()).filter(|l| !l.is_empty() && !l.starts_with('#')).map(String::from).collect()
}

impl Dispatch<WlDataOffer, ()> for State {
    fn event(s: &mut Self, it: &WlDataOffer, e: wl_data_offer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_data_offer::Event::Offer { mime_type } = e
            && mime_type == LIST
            && let Some(o) = s.offer.as_mut().filter(|o| o.it == *it)
        {
            o.files = true;
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<WlSeat, ()> for State {
    fn event(_: &mut Self, _: &WlSeat, _: wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<WlDataDeviceManager, ()> for State {
    fn event(
        _: &mut Self,
        _: &WlDataDeviceManager,
        _: <WlDataDeviceManager as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn lists_are_read_line_by_line() {
        assert_eq!(
            super::parse("# from a file manager\r\nfile:///a%20b.wav\r\n\r\nfile:///c.mp4\r\n"),
            vec!["file:///a%20b.wav", "file:///c.mp4"]
        );
    }
}
