//! Serverless input links. Discovery is untrusted. Only an authenticated
//! connection whose static key both people approved can carry app packets.

mod clipboard;
mod discovery;
mod key;
mod layout;
mod outbox;
mod transfer;
mod wire;

pub use clipboard::{ClipboardBuffer, ClipboardChunk};
use flume::{Receiver, Sender};
use hkdf::Hkdf;
pub use key::DiscoveryKey;
pub use layout::{Layout, MOST_PLACES};
use outbox::Outbox;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, OnceLock, Weak, mpsc::SyncSender},
    thread,
};
use tokio::sync::oneshot;
use transfer::Download;
pub use transfer::{
    Content, FILES as TRANSFER_FILES, HANDOFF_MEDIA_LIMIT, LIMIT as TRANSFER_LIMIT, file_name,
};
use wire::{Hello, Message};
use zeroize::Zeroizing;

/// Full public key. Never identify a peer by its name or its IP address.
pub type Id = [u8; 32];
/// Fresh at every mesh start, even when the same Discovery Key is reused.
type Alias = [u8; 16];

/// Observations from the current browse. None of these establish identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiscoveryIssue {
    Silent,
    Unresolved,
    NoMatch,
    Unreachable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Packet {
    Clock {
        counter: u64,
    },
    Focus {
        counter: u64,
        target: Id,
        name: String,
        /// The sender returned to itself, instead of going on to the next
        /// computer. Versions before this one leave it out.
        #[serde(default)]
        home: bool,
    },
    Key {
        counter: u64,
        /// evdev keyboard position or mouse button.
        code: u16,
        down: bool,
    },
    /// Relative movement, positive right and down. No screen coordinates.
    Motion {
        counter: u64,
        dx: i32,
        dy: i32,
    },
    /// 120 units per detent, positive right and up.
    Scroll {
        counter: u64,
        dx: i32,
        dy: i32,
    },
    Release {
        counter: u64,
    },
    Clipboard {
        counter: u64,
        chunk: ClipboardChunk,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// `trusted` is this user's approval. `ready` requires both approvals.
    Peer {
        id: Id,
        name: String,
        os: Option<String>,
        trusted: bool,
        ready: bool,
        receive_only: bool,
        clipboard: bool,
        /// Takes a clipboard from this computer on request.
        transfer: bool,
    },
    Gone(Id),
    Received(Id, Packet),
    /// Another computer sent its clipboard.
    Transfer(Id, Content),
    /// A snapshot for one specific switch. Check the route before applying it.
    Handoff(Id, u64, Content),
    /// Whether the other computer took our clipboard.
    Sent(Id, bool),
    /// Where the computers are, as another one knows it.
    Layout(Id, Layout),
    Discovery(Option<DiscoveryIssue>),
    Incompatible,
    Error(String),
}

pub use wire::generate_secret;

/// Keep the calling thread responsive while other applications are busy.
/// Input passes through it, so any delay is visible in the pointer.
pub fn prioritize_thread() {
    #[cfg(target_os = "macos")]
    // SAFETY: This only changes the scheduling class of the calling thread. A
    // failure leaves the default class in place.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
    }
}

// Each queued packet belongs to one TCP session. Even if a peer has already
// reconnected by the time we poll, old keystrokes must never reach the app.
enum Delivery {
    State(Event),
    Data(Event, Weak<oneshot::Sender<()>>),
}

impl Delivery {
    fn current(self) -> Option<Event> {
        match self {
            Self::State(event) => Some(event),
            Self::Data(event, session) if session.strong_count() > 0 => Some(event),
            Self::Data(..) => None,
        }
    }
}

pub struct Mesh {
    hub: Arc<Hub>,
    events: Receiver<Delivery>,
    stop: Option<oneshot::Sender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Drop for Mesh {
    fn drop(&mut self) {
        // Retire all sockets and the old advertisement before changing keys.
        self.stop.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Mesh {
    /// Register once before polling to wake the consumer on incoming data.
    pub fn wake_on_input(&self, wake: SyncSender<()>) {
        self.hub.wake.set(wake).expect("already registered");
    }

    pub fn start(
        secret: [u8; 32],
        name: String,
        trusted: Vec<Id>,
        discovery_key: &DiscoveryKey,
    ) -> Result<Self, String> {
        Self::start_with(
            secret,
            name,
            trusted,
            discovery_key,
            HashSet::new(),
            HashSet::new(),
            HashSet::new(),
        )
    }

    pub fn start_with(
        secret: [u8; 32],
        name: String,
        trusted: Vec<Id>,
        discovery_key: &DiscoveryKey,
        outbound_only: HashSet<Id>,
        clipboard: HashSet<Id>,
        clipboard_files: HashSet<Id>,
    ) -> Result<Self, String> {
        let (mut mesh, stop) = Self::new(secret, name, trusted, discovery_key)?;
        {
            let mut peers = mesh.hub.peers.lock().unwrap();
            peers.outbound_only = outbound_only;
            peers.clipboard = clipboard;
            peers.clipboard_files = clipboard_files;
        }
        let hub = mesh.hub.clone();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let discovery = {
            let _guard = runtime.enter();
            discovery::Discovery::new(&hub).map_err(|e| format!("LAN discovery: {e}"))?
        };
        mesh.worker = Some(
            thread::Builder::new()
                .name("keyboard-lan".into())
                .spawn(move || {
                    prioritize_thread();
                    runtime.block_on(discovery.run(hub, stop))
                })
                .map_err(|e| e.to_string())?,
        );
        Ok(mesh)
    }

    fn new(
        secret: [u8; 32],
        name: String,
        trusted: Vec<Id>,
        discovery_key: &DiscoveryKey,
    ) -> Result<(Self, oneshot::Receiver<()>), String> {
        let mut alias = [0; 16];
        getrandom::fill(&mut alias).map_err(|e| e.to_string())?;
        // The broadcast filter and the encrypted transport use independent keys.
        let hkdf = Hkdf::<Sha256>::new(None, discovery_key.bytes());
        let derive = |purpose: &[u8]| {
            let mut key = Zeroizing::new([0; 32]);
            hkdf.expand(purpose, key.as_mut())
                .expect("32-byte HKDF output");
            key
        };
        let (tx, events) = flume::bounded(1024);
        let (stop, stopped) = oneshot::channel();
        let hub = Arc::new(Hub {
            wake: OnceLock::new(),
            alias,
            // Don't offer keyboard-only peers as switch targets. They
            // would drop the connection on the first pointer packet.
            mdns_key: derive(b"keywave/mdns/v3"),
            psk: derive(b"keywave/noise/v3"),
            secret,
            id: x25519_dalek::x25519(secret, x25519_dalek::X25519_BASEPOINT_BYTES),
            events: tx,
            peers: Mutex::new(Peers {
                name: display_name(&name),
                trusted: trusted.into_iter().collect(),
                outbound_only: HashSet::new(),
                clipboard: HashSet::new(),
                clipboard_files: HashSet::new(),
                links: HashMap::new(),
            }),
        });
        Ok((
            Self {
                hub,
                events,
                stop: Some(stop),
                worker: None,
            },
            stopped,
        ))
    }

    pub fn id(&self) -> Id {
        self.hub.id
    }

    pub fn try_recv(&self) -> Option<Event> {
        while let Ok(delivery) = self.events.try_recv() {
            if let Some(event) = delivery.current() {
                return Some(event);
            }
        }
        None
    }

    /// Never blocks the caller on a socket. Pointer movement merges while the
    /// link stalls. Otherwise, a full queue tears the link down, so a dropped
    /// key-up causes cleanup on both ends.
    pub fn send(&self, id: Id, packet: Packet) -> bool {
        // Clipboard transfers must go through send_clipboard's consent and
        // capacity checks as one batch. They must never displace key-ups.
        if matches!(packet, Packet::Clipboard { .. }) {
            return false;
        }
        let mut peers = self.hub.peers.lock().unwrap();
        peers.ready(id)
            && peers
                .links
                .get_mut(&id)
                .unwrap()
                .queue(Message::Data(packet))
    }

    /// Tell a computer where all of them are, unless its version can't know.
    pub fn arrange(&self, id: Id, layout: &Layout) {
        let mut peers = self.hub.peers.lock().unwrap();
        if !peers.ready(id) {
            return;
        }
        let link = peers.links.get_mut(&id).unwrap();
        if link.remote.as_ref().is_some_and(|remote| remote.layout) {
            for part in layout.parts() {
                link.queue(Message::Place(part));
            }
        }
    }

    pub fn trust(&self, id: Id, trusted: bool) {
        self.approve(id, trusted, true)
    }

    pub fn approve(&self, id: Id, trusted: bool, allow_input: bool) {
        let mut peers = self.hub.peers.lock().unwrap();
        if !trusted {
            peers.trusted.remove(&id);
            peers.outbound_only.remove(&id);
            peers.clipboard.remove(&id);
            peers.clipboard_files.remove(&id);
            // Drop the session and all unsent data. Discovery will establish
            // a new, unapproved connection if this peer is still nearby.
            if let Some(link) = peers.links.get_mut(&id) {
                link.close();
            }
        } else if peers.trusted.insert(id) {
            if !allow_input {
                peers.outbound_only.insert(id);
            }
            peers.hello(id);
            peers.publish(id, &self.hub.events);
        }
    }

    pub fn rename(&self, name: String) {
        let mut peers = self.hub.peers.lock().unwrap();
        peers.name = display_name(&name);
        for id in peers.links.keys().copied().collect::<Vec<_>>() {
            peers.hello(id);
        }
    }
}

// The non-blocking UI methods and socket tasks share just this small registry.
// The lock is never held across I/O.
struct Hub {
    wake: OnceLock<SyncSender<()>>,
    alias: Alias,
    mdns_key: Zeroizing<[u8; 32]>,
    psk: Zeroizing<[u8; 32]>,
    secret: [u8; 32],
    id: Id,
    events: Sender<Delivery>,
    peers: Mutex<Peers>,
}

struct Peers {
    name: String,
    trusted: HashSet<Id>,
    outbound_only: HashSet<Id>,
    clipboard: HashSet<Id>,
    clipboard_files: HashSet<Id>,
    links: HashMap<Id, Link>,
}

struct Link {
    /// Used only to suppress redundant discovery attempts.
    alias: Alias,
    outgoing: Arc<Outbox>,
    stop: Option<Arc<oneshot::Sender<()>>>,
    remote: Option<Hello>,
    download: Option<Download>,
    /// The parts of a layout so far.
    layout: Option<Layout>,
}

impl Link {
    fn close(&mut self) {
        self.stop.take();
    }

    fn queue(&mut self, message: Message) -> bool {
        if self.stop.is_some() && self.outgoing.push(message) {
            true
        } else {
            self.close();
            false
        }
    }
}

impl Peers {
    fn shares_clipboard(&self, id: Id) -> bool {
        self.ready(id)
            && self.clipboard.contains(&id)
            && self.links[&id].remote.as_ref().is_some_and(|r| r.clipboard)
    }

    fn ready(&self, id: Id) -> bool {
        self.trusted.contains(&id)
            && self.links.get(&id).is_some_and(|link| {
                link.stop.is_some() && link.remote.as_ref().is_some_and(|r| r.trusted)
            })
    }

    fn hello(&mut self, id: Id) {
        if let Some(link) = self.links.get_mut(&id) {
            let trusted = self.trusted.contains(&id);
            link.queue(Message::Hello(Hello {
                name: self.name.clone(),
                trusted,
                receive_only: trusted && self.outbound_only.contains(&id),
                clipboard: trusted && self.clipboard.contains(&id),
                clipboard_files: trusted && self.clipboard_files.contains(&id),
                handoff: trusted && self.clipboard.contains(&id),
                transfer: trusted,
                layout: trusted,
                os: trusted.then(|| std::env::consts::OS.to_owned()),
            }));
        }
    }

    fn publish(&mut self, id: Id, events: &Sender<Delivery>) {
        let ready = self.ready(id);
        let transfer = self.accepts_transfer(id);
        if let Some(link) = self.links.get_mut(&id)
            && let Some(remote) = &link.remote
        {
            let event = Event::Peer {
                id,
                name: remote.name.clone(),
                os: remote.os.clone(),
                trusted: self.trusted.contains(&id),
                ready,
                receive_only: remote.receive_only,
                clipboard: remote.clipboard && self.clipboard.contains(&id),
                transfer,
            };
            if events.try_send(Delivery::State(event)).is_err() {
                link.close();
            }
        }
    }
}

impl Hub {
    fn deliver(&self, peers: &Peers, id: Id, event: Event) -> Result<(), LinkError> {
        let Some(session) = &peers.links[&id].stop else {
            return Ok(());
        };
        self.events
            .try_send(Delivery::Data(event, Arc::downgrade(session)))
            .map_err(|_| "event queue full")?;
        if let Some(wake) = self.wake.get() {
            let _ = wake.try_send(());
        }
        Ok(())
    }

    fn receive(&self, id: Id, message: Message) -> Result<(), LinkError> {
        let mut peers = self.peers.lock().unwrap();
        match message {
            Message::Hello(mut remote) => {
                remote.name = display_name(&remote.name);
                remote.os = remote
                    .os
                    .filter(|os| matches!(os.as_str(), "windows" | "macos" | "linux"));
                let link = peers.links.get_mut(&id).unwrap();
                if link.remote.as_ref() != Some(&remote) {
                    link.remote = Some(remote);
                    peers.publish(id, &self.events);
                }
            }
            Message::Data(mut packet) if peers.ready(id) => {
                if matches!(packet, Packet::Clipboard { .. }) && !peers.shares_clipboard(id) {
                    return Ok(());
                }
                if let Packet::Focus { name, .. } = &mut packet {
                    *name = display_name(name);
                }
                self.deliver(&peers, id, Event::Received(id, packet))?;
            }
            Message::Transfer(step) if peers.ready(id) => {
                if let Some(event) = peers.step(id, step) {
                    self.deliver(&peers, id, event)?;
                }
            }
            Message::Place(part) if peers.ready(id) => {
                let link = peers.links.get_mut(&id).unwrap();
                if let Some(layout) = Layout::collect(&mut link.layout, part) {
                    self.deliver(&peers, id, Event::Layout(id, layout))?;
                }
            }
            Message::Data(_) | Message::Transfer(_) | Message::Place(_) => {
                return Err("peer not mutually trusted".into());
            }
            Message::Alive => {}
        }
        Ok(())
    }
}

// Names come from the network. Exclude controls and direction overrides that
// could disguise the fingerprint or buttons beside a label.
fn display_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(24)
        .collect();
    match clean.trim() {
        "" => "Computer".into(),
        name => name.to_owned(),
    }
}

type LinkError = Box<dyn std::error::Error + Send + Sync>;

#[cfg(test)]
mod tests;
