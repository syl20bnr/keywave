use super::{Alias, Delivery, DiscoveryIssue, Event, Hub, LinkError, wire};
use hmac::{Hmac, KeyInit, Mac};
use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent, ServiceInfo};
use sha2::Sha256;
use std::{
    collections::{HashMap, HashSet},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::JoinSet,
    time::{self, Instant, timeout},
};

const VERSION: &str = "3";
const SERVICE: &str = "_keywave._tcp.local.";
const MAX_CONNECTIONS: usize = 32;

pub(super) struct Discovery {
    daemon: ServiceDaemon,
    info: ServiceInfo,
    events: mdns_sd::Receiver<ServiceEvent>,
    listener: TcpListener,
}

impl Drop for Discovery {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(self.info.get_fullname());
        let _ = self.daemon.shutdown();
    }
}

impl Discovery {
    pub(super) fn new(hub: &Hub) -> Result<Self, LinkError> {
        let listener = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        listener.set_nonblocking(true)?;
        let listener = TcpListener::from_std(listener)?;
        let port = listener.local_addr()?.port();
        let instance = format!("keywave-{}", hex::encode(hub.alias));
        let proof = hex::encode(advertisement(hub, hub.alias, port).finalize().into_bytes());
        let info = ServiceInfo::new(
            SERVICE,
            &instance,
            &format!("{instance}.local."),
            "",
            port,
            &[("proof", proof.as_str()), ("protocol", VERSION)][..],
        )?
        .enable_addr_auto();
        let daemon = ServiceDaemon::new()?;
        let setup = || {
            daemon.disable_interface(IfKind::IPv6)?;
            daemon.register(info.clone())?;
            daemon.browse(SERVICE)
        };
        let events = setup().inspect_err(|_| {
            let _ = daemon.shutdown();
        })?;
        Ok(Self {
            daemon,
            info,
            events,
            listener,
        })
    }

    pub(super) async fn run(mut self, hub: Arc<Hub>, mut stop: oneshot::Receiver<()>) {
        let mut retry = time::interval(Duration::from_secs(2));
        retry.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
        let mut found = HashMap::<String, (Alias, Vec<SocketAddr>)>::new();
        let mut observed = HashMap::new();
        let mut idle = Instant::now();
        let mut refreshed = idle;
        let mut reported = None;
        let mut active = HashSet::new();
        let mut outgoing = JoinSet::new();
        let mut incoming = JoinSet::new();
        let mut browsing = true;
        let mut warned = false;
        loop {
            tokio::select! {
                _ = &mut stop => break,
                event = self.events.recv_async(), if browsing => match event {
                    Ok(ServiceEvent::ServiceFound(_, name)) => {
                        if name != self.info.get_fullname() && observed.len() < MAX_CONNECTIONS {
                            observed.entry(name).or_insert(false);
                        }
                    }
                    Ok(ServiceEvent::ServiceResolved(info)) => {
                        if info.fullname == self.info.get_fullname() {
                            continue;
                        }
                        if observed.len() < MAX_CONNECTIONS || observed.contains_key(&info.fullname) {
                            observed.insert(info.fullname.clone(), true);
                        }
                        // A version is only a diagnostic hint, never proof of identity.
                        if !warned && info.get_property_val_str("protocol").is_some_and(|v| v != VERSION) {
                            warned = hub.events.try_send(Delivery::State(Event::Incompatible)).is_ok();
                        }
                        if found.len() >= MAX_CONNECTIONS && !found.contains_key(&info.fullname) {
                            continue;
                        }
                        let Some(alias) = info.get_property_val_str("proof").and_then(|tag| {
                            verify_advertisement(&hub, &info.fullname, info.port, tag)
                        }) else {
                            continue;
                        };
                        if alias == hub.alias || info.port < 1024 {
                            continue;
                        }
                        let addresses = info.get_addresses_v4().into_iter()
                            .map(|ip| SocketAddr::from((ip, info.port)))
                            .filter(|addr| is_lan(addr.ip()))
                            .take(8)
                            .collect();
                        found.insert(info.fullname, (alias, addresses));
                    }
                    Ok(ServiceEvent::ServiceRemoved(_, fullname)) => {
                        found.remove(&fullname);
                        observed.remove(&fullname);
                    }
                    Ok(_) => {}
                    Err(_) => {
                        browsing = false;
                        let _ = hub.events.try_send(Delivery::State(Event::Error("LAN discovery stopped".into())));
                    }
                },
                accepted = self.listener.accept(), if incoming.len() < MAX_CONNECTIONS => {
                    match accepted {
                        Ok((socket, addr)) if is_lan(addr.ip()) => {
                            incoming.spawn(wire::connect(hub.clone(), socket, None));
                        }
                        Ok(_) => {}
                        Err(error) => {
                            let _ = hub.events.try_send(Delivery::State(Event::Error(format!("LAN listener: {error}"))));
                            time::sleep(Duration::from_secs(1)).await;
                        }
                    }
                }
                _ = incoming.join_next(), if !incoming.is_empty() => {}
                result = outgoing.join_next(), if !outgoing.is_empty() => {
                    if let Some(Ok(alias)) = result {
                        active.remove(&alias);
                    }
                }
                _ = retry.tick() => {
                    if !hub.peers.lock().unwrap().links.is_empty() {
                        idle = Instant::now();
                        refreshed = idle;
                    }
                    let issue = discovery_issue(idle.elapsed(), &observed, !found.is_empty());
                    if issue != reported && hub.events.try_send(Delivery::State(Event::Discovery(issue))).is_ok() {
                        reported = issue;
                    }
                    // The initial queries may precede the user's Local Network
                    // grant. Refresh both sides of mDNS without resetting TCP,
                    // rotating the alias or interrupting input.
                    if refreshed.elapsed() >= Duration::from_secs(30) {
                        refreshed = Instant::now();
                        if let Ok(events) = self.daemon.browse(SERVICE) {
                            self.events = events;
                            observed.clear();
                            found.clear();
                        }
                        let _ = self.daemon.register(self.info.clone());
                    }
                    for (alias, addresses) in found.values() {
                        if active.len() < MAX_CONNECTIONS && !connected(&hub, *alias) && active.insert(*alias) {
                            outgoing.spawn(dial(hub.clone(), *alias, addresses.clone()));
                        }
                    }
                }
            }
        }
    }
}

fn discovery_issue(
    idle: Duration,
    observed: &HashMap<String, bool>,
    matched: bool,
) -> Option<DiscoveryIssue> {
    if idle < Duration::from_secs(8) {
        None
    } else if matched {
        Some(DiscoveryIssue::Unreachable)
    } else if observed.values().any(|resolved| *resolved) {
        Some(DiscoveryIssue::NoMatch)
    } else if !observed.is_empty() {
        Some(DiscoveryIssue::Unresolved)
    } else {
        Some(DiscoveryIssue::Silent)
    }
}

fn connected(hub: &Hub, alias: Alias) -> bool {
    hub.peers
        .lock()
        .unwrap()
        .links
        .values()
        .any(|link| link.alias == alias)
}

async fn dial(hub: Arc<Hub>, alias: Alias, addresses: Vec<SocketAddr>) -> Alias {
    // Give the smaller alias the first attempt, as in earlier versions.
    // If only one host accepts inbound TCP (or only one sees mDNS), the
    // other direction must still be able to establish the link.
    if hub.alias > alias {
        time::sleep(Duration::from_secs(3)).await;
    }
    for addr in addresses {
        if connected(&hub, alias) {
            break;
        }
        if let Ok(Ok(socket)) = timeout(Duration::from_secs(1), TcpStream::connect(addr)).await
            && wire::connect(hub.clone(), socket, Some(alias))
                .await
                .is_ok()
        {
            break;
        }
    }
    alias
}

// This filter keeps different groups from connecting or consuming discovery
// slots. Only the subsequent Noise handshake authenticates a peer.
fn advertisement(hub: &Hub, alias: Alias, port: u16) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(hub.mdns_key.as_ref()).expect("32-byte HMAC key");
    mac.update(&alias);
    mac.update(&port.to_be_bytes());
    mac
}

fn verify_advertisement(hub: &Hub, fullname: &str, port: u16, tag: &str) -> Option<Alias> {
    let encoded = fullname
        .strip_prefix("keywave-")?
        .strip_suffix(SERVICE)?
        .strip_suffix('.')?;
    let mut alias = [0; 16];
    let mut proof = [0; 32];
    hex::decode_to_slice(encoded, &mut alias).ok()?;
    hex::decode_to_slice(tag, &mut proof).ok()?;
    advertisement(hub, alias, port).verify_slice(&proof).ok()?;
    Some(alias)
}

fn is_lan(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(ip) if ip.is_private() || ip.is_link_local())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DiscoveryKey, Mesh, generate_secret};

    #[tokio::test]
    #[ignore = "advertises two temporary peers and waits for the automatic mDNS refresh"]
    async fn a_silent_first_browse_recovers_without_restarting_either_peer() {
        let key = DiscoveryKey::generate().unwrap();
        let (silent, events) = flume::bounded(1);
        let start = |name: &str| {
            let (mesh, stop) =
                Mesh::new(generate_secret().unwrap(), name.into(), vec![], &key).unwrap();
            let mut discovery = Discovery::new(&mesh.hub).unwrap();
            // Simulate a subscription that receives nothing until replaced.
            discovery.events = events.clone();
            tokio::spawn(discovery.run(mesh.hub.clone(), stop));
            mesh
        };
        let a = start("Test A");
        let b = start("Test B");
        for mesh in [&a, &b] {
            let event = timeout(Duration::from_secs(12), mesh.events.recv_async())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                event.current(),
                Some(Event::Discovery(Some(DiscoveryIssue::Silent)))
            );
        }
        for (local, remote) in [(&a, &b), (&b, &a)] {
            timeout(Duration::from_secs(35), async {
                while let Ok(event) = local.events.recv_async().await {
                    if matches!(event.current(), Some(Event::Peer { id, ready: false, .. }) if id == remote.id()) {
                        return;
                    }
                }
                panic!("discovery stopped");
            }).await.unwrap();
        }
        drop(silent);
    }

    #[test]
    fn diagnostics_follow_the_furthest_discovery_stage_after_a_grace_period() {
        let mut seen = HashMap::new();
        let idle = Duration::from_secs(8);
        assert_eq!(discovery_issue(Duration::ZERO, &seen, false), None);
        assert_eq!(
            discovery_issue(idle, &seen, false),
            Some(DiscoveryIssue::Silent)
        );
        seen.insert("other".into(), false);
        assert_eq!(
            discovery_issue(idle, &seen, false),
            Some(DiscoveryIssue::Unresolved)
        );
        seen.insert("resolved".into(), true);
        assert_eq!(
            discovery_issue(idle, &seen, false),
            Some(DiscoveryIssue::NoMatch)
        );
        assert_eq!(
            discovery_issue(idle, &seen, true),
            Some(DiscoveryIssue::Unreachable)
        );
        assert_eq!(discovery_issue(Duration::ZERO, &seen, true), None);
    }

    #[tokio::test]
    async fn only_the_larger_alias_can_reach_the_other_listener() {
        let node = || {
            Mesh::new(
                generate_secret().unwrap(),
                "Desk".into(),
                vec![],
                &DiscoveryKey::open(),
            )
            .unwrap()
            .0
        };
        let (mut a, mut b) = (node(), node());
        if a.hub.alias > b.hub.alias {
            std::mem::swap(&mut a, &mut b);
        }
        // Only A listens. Previously B would wait forever for A to dial.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(dial(b.hub.clone(), a.hub.alias, vec![addr]));
        let (socket, _) = timeout(Duration::from_secs(6), listener.accept())
            .await
            .unwrap()
            .unwrap();
        tokio::spawn(wire::connect(a.hub.clone(), socket, None));
        for (local, remote) in [(&a, &b), (&b, &a)] {
            let event = timeout(Duration::from_secs(4), local.events.recv_async())
                .await
                .unwrap()
                .unwrap();
            assert!(
                matches!(event.current(), Some(Event::Peer { id, ready: false, trusted: false, .. }) if id == remote.id())
            );
            assert!(connected(&local.hub, remote.hub.alias));
            assert!(!local.send(remote.id(), crate::Packet::Clock { counter: 1 }));
        }
        // A's next retry must leave the existing inbound connection alone.
        timeout(
            Duration::from_secs(1),
            dial(a.hub.clone(), b.hub.alias, vec![addr]),
        )
        .await
        .unwrap();
    }

    #[test]
    fn announcements_are_ephemeral_and_bound_to_the_alias_port_and_group() {
        let key = DiscoveryKey::generate().unwrap();
        let secret = generate_secret().unwrap();
        let node = |k: &DiscoveryKey| Mesh::new(secret, "Desk".into(), vec![], k).unwrap().0;
        let first = node(&key);
        let second = node(&key);
        let public = node(&DiscoveryKey::open());
        let public_peer = node(&DiscoveryKey::open());
        let stranger = node(&DiscoveryKey::generate().unwrap());
        assert_eq!(first.id(), second.id());
        assert_ne!(first.hub.alias, second.hub.alias);
        let alias = first.hub.alias;
        let name = |alias| format!("keywave-{}.{SERVICE}", hex::encode(alias));
        let tag = hex::encode(
            advertisement(&first.hub, alias, 4321)
                .finalize()
                .into_bytes(),
        );
        let public_tag = hex::encode(
            advertisement(&public.hub, alias, 4321)
                .finalize()
                .into_bytes(),
        );
        assert_eq!(
            verify_advertisement(&public_peer.hub, &name(alias), 4321, &public_tag),
            Some(alias)
        );
        assert!(verify_advertisement(&first.hub, &name(alias), 4321, &public_tag).is_none());
        assert!(verify_advertisement(&public.hub, &name(alias), 4321, &tag).is_none());
        assert_eq!(
            verify_advertisement(&second.hub, &name(alias), 4321, &tag),
            Some(alias)
        );
        assert!(verify_advertisement(&stranger.hub, &name(alias), 4321, &tag).is_none());
        assert!(verify_advertisement(&second.hub, &name(second.hub.alias), 4321, &tag).is_none());
        assert!(verify_advertisement(&second.hub, &name(alias), 4322, &tag).is_none());
        assert!(verify_advertisement(&second.hub, &name(alias), 4321, "invalid").is_none());
    }
}
