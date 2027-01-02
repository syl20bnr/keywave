use super::{
    Alias, Delivery, Event, Hub, Id, Link, LinkError, Outbox, Packet, layout::Part, transfer::Step,
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::{collections::hash_map::Entry, sync::Arc, time::Duration};
use tokio::{
    net::TcpStream,
    sync::oneshot,
    time::{self, Instant, timeout},
};
use tokio_util::codec::{Framed, LengthDelimitedCodec};
use zeroize::Zeroizing;

// psk0 authenticates the first message before either peer supplies a static
// key. Computer names and pairing status are exchanged only in transport mode.
const PROTOCOL: &str = "Noise_XXpsk0_25519_ChaChaPoly_BLAKE2s";
/// Fits one part of a clipboard. Every other record is much smaller.
const MAX_FRAME: usize = 8704;
const RECORD: usize = 384;
const DEADLINE: Duration = Duration::from_secs(3);
type Stream = Framed<TcpStream, LengthDelimitedCodec>;

#[derive(PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Hello {
    pub name: String,
    pub trusted: bool,
    #[serde(default)]
    pub receive_only: bool,
    #[serde(default)]
    pub clipboard: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub handoff: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clipboard_files: bool,
    /// Takes a clipboard sent on request. Older versions leave this out and
    /// can't read [`Message::Transfer`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub transfer: bool,
    /// Knows where the computers are. Older versions leave this out and can't
    /// read [`Message::Place`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub layout: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(super) enum Message {
    Hello(Hello),
    Alive,
    Data(Packet),
    Transfer(Step),
    Place(Part),
}

pub fn generate_secret() -> Result<[u8; 32], String> {
    let key = snow::Builder::new(PROTOCOL.parse().unwrap())
        .generate_keypair()
        .map_err(|e| e.to_string())?;
    key.private
        .try_into()
        .map_err(|_| "invalid Noise key length".to_owned())
}

async fn handshake(
    stream: &mut Stream,
    hub: &Hub,
    mut expected: Option<Alias>,
) -> Result<(Id, Alias, snow::TransportState), LinkError> {
    let initiator = expected.is_some();
    let builder = snow::Builder::new(PROTOCOL.parse()?)
        .prologue(b"keywave/3")?
        .psk(0, &hub.psk)?
        .local_private_key(&hub.secret)?;
    let mut noise = if initiator {
        builder.build_initiator()?
    } else {
        builder.build_responder()?
    };
    let mut buffer = [0; MAX_FRAME];
    while !noise.is_handshake_finished() {
        if noise.is_my_turn() {
            let n = noise.write_message(&hub.alias, &mut buffer)?;
            stream.send(&buffer[..n]).await?;
        } else {
            let frame = stream.next().await.ok_or("closed")??;
            let n = noise.read_message(&frame, &mut buffer)?;
            let alias: Alias = buffer[..n].try_into()?;
            // Bind the discovery record and every handshake frame to one
            // peer, whichever side could open the TCP connection.
            if expected.is_some_and(|a| a != alias) || alias == hub.alias {
                return Err("unexpected discovery alias".into());
            }
            expected = Some(alias);
        }
    }
    let id = noise
        .get_remote_static()
        .ok_or("missing peer key")?
        .try_into()?;
    Ok((
        id,
        expected.ok_or("missing discovery alias")?,
        noise.into_transport_mode()?,
    ))
}

/// Trust and duplicate suppression use only the authenticated static key.
pub(super) async fn connect(
    hub: Arc<Hub>,
    socket: TcpStream,
    expected: Option<Alias>,
) -> Result<(), LinkError> {
    socket.set_nodelay(true)?;
    let mut stream = LengthDelimitedCodec::builder()
        .length_field_type::<u16>()
        .max_frame_length(MAX_FRAME)
        .new_framed(socket);
    let (id, alias, transport) =
        timeout(DEADLINE, handshake(&mut stream, &hub, expected)).await??;
    if id == hub.id {
        return Err("duplicate local identity".into());
    }

    let outgoing = Arc::new(Outbox::default());
    let (stop, stopped) = oneshot::channel();
    {
        let mut peers = hub.peers.lock().unwrap();
        let Entry::Vacant(slot) = peers.links.entry(id) else {
            return Err("already connected".into());
        };
        slot.insert(Link {
            alias,
            outgoing: outgoing.clone(),
            stop: Some(Arc::new(stop)),
            remote: None,
            download: None,
            layout: None,
        });
        peers.hello(id);
    }
    tokio::select! {
        biased;
        _ = stopped => {}
        _ = exchange(&hub, id, &mut stream, transport, &outgoing) => {}
    }
    // Close TCP immediately, even if the application is behind on events.
    drop(stream);
    hub.peers
        .lock()
        .unwrap()
        .links
        .get_mut(&id)
        .unwrap()
        .close();
    // Hold the slot until Gone is enqueued, so a reconnect can't overtake it.
    let _ = hub
        .events
        .send_async(Delivery::State(Event::Gone(id)))
        .await;
    hub.peers.lock().unwrap().links.remove(&id);
    Ok(())
}

async fn exchange(
    hub: &Hub,
    id: Id,
    stream: &mut Stream,
    mut noise: snow::TransportState,
    outgoing: &Outbox,
) -> Result<(), LinkError> {
    let mut heartbeat = time::interval(Duration::from_secs(1));
    heartbeat.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    heartbeat.tick().await;
    let mut deadline = Instant::now() + DEADLINE;
    let mut buffer = [0; MAX_FRAME];
    loop {
        let message = tokio::select! {
            _ = time::sleep_until(deadline) => return Err("peer timed out".into()),
            frame = stream.next() => {
                let frame = frame.ok_or("closed")??;
                let n = noise.read_message(&frame, &mut buffer)?;
                hub.receive(id, serde_json::from_slice(&buffer[..n])?)?;
                deadline = Instant::now() + DEADLINE;
                continue;
            }
            message = outgoing.next() => message,
            _ = heartbeat.tick() => Message::Alive,
        };
        let payload = record(&message)?;
        let n = noise.write_message(&payload, &mut buffer)?;
        timeout(DEADLINE, stream.send(&buffer[..n])).await??;
    }
}

fn record(message: &Message) -> Result<Zeroizing<Vec<u8>>, LinkError> {
    let mut payload = Zeroizing::new(Vec::with_capacity(MAX_FRAME));
    serde_json::to_writer(&mut *payload, message)?;
    if !matches!(message, Message::Transfer(Step::Part(_))) {
        // Fixed-size records keep decimal key lengths and press vs. release
        // from being visible in ciphertext sizes. JSON permits trailing spaces.
        if payload.len() > RECORD {
            return Err("record too long".into());
        }
        payload.resize(RECORD, b' ');
    }
    Ok(payload)
}
