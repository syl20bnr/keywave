//! Real LAN discovery and transport, stopping at the OS input boundary.
//! Only identities generated in this test are trusted.
use super::*;
use keywave::{Computer, DiscoveryKey, Preferences};
use relay_links::{Event, Mesh, generate_secret};
use std::{
    thread,
    time::{Duration, Instant},
};

struct Node {
    mesh: Mesh,
    router: Router,
}

impl Node {
    fn new(name: &str, key: &DiscoveryKey) -> Self {
        let mesh = Mesh::start(generate_secret().unwrap(), name.into(), vec![], key).unwrap();
        let router = Router::new(Snapshot {
            layout: Default::default(),
            local: mesh.id(),
            target: mesh.id(),
            announced_name: String::new(),
            preferences: Preferences::new(name.to_owned()),
            peers: vec![],
            runtime: Default::default(),
            notice: None,
        });
        Self { mesh, router }
    }

    fn until(&mut self, accept: impl Fn(&Event, &[Effect]) -> bool) {
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end {
            let Some(event) = self.mesh.try_recv() else {
                thread::sleep(Duration::from_millis(5));
                continue;
            };
            let effects = match &event {
                Event::Peer {
                    id,
                    name,
                    os,
                    ready: true,
                    ..
                } => {
                    self.router.state.peers.push(Computer {
                        id: *id,
                        name: name.clone(),
                        os: os.clone(),
                        trusted: true,
                        online: true,
                        ready: true,
                    });
                    self.router.joined(*id)
                }
                Event::Received(id, packet) => self.router.receive(*id, packet.clone()),
                Event::Gone(id) => self.router.lost(*id),
                _ => vec![],
            };
            self.send(&effects);
            if accept(&event, &effects) {
                return;
            }
        }
        panic!("Timed out at {}", self.router.state.preferences.name);
    }

    fn send(&self, effects: &[Effect]) {
        for effect in effects {
            if let Effect::Send(id, packet) = effect {
                assert!(self.mesh.send(*id, packet.clone()));
            }
        }
    }

    fn pair(&mut self, other: &mut Node) {
        let connected = |who: Id| move |event: &Event, _: &[Effect]| matches!(event,Event::Peer{id,ready:true,..} if *id==who);
        self.mesh.trust(other.mesh.id(), true);
        other.mesh.trust(self.mesh.id(), true);
        self.until(connected(other.mesh.id()));
        other.until(connected(self.mesh.id()));
    }
}

#[test]
#[ignore = "requires LAN multicast and advertises three ephemeral peers"]
fn three_computers_cycle_and_only_the_selected_peer_accepts_keys() {
    let key = DiscoveryKey::generate().unwrap();
    let mut a = Node::new("Keywave A", &key);
    let mut b = Node::new("Keywave B", &key);
    let mut c = Node::new("Keywave C", &key);
    // B and C do not grant each other any input permissions.
    a.pair(&mut b);
    a.pair(&mut c);
    // Press F9 while already home before starting the F8 cycle.
    let home = a.router.home();
    a.send(&home);
    for node in [&mut b, &mut c] {
        node.until(|_, effects| effects.contains(&Effect::Feedback));
        assert_eq!(node.router.state.target, a.mesh.id());
    }
    for target in [b.mesh.id(), c.mesh.id(), a.mesh.id()] {
        let switch = a.router.next();
        a.send(&switch);
        assert_eq!(a.router.state.target, target);
        for node in [&mut b, &mut c] {
            node.until(|_, effects| effects.contains(&Effect::Feedback));
            assert_eq!(
                node.router.state.target_name(),
                a.router.state.target_name()
            );
            assert!(!node.router.sending());
        }
        for (actions, expected) in [
            (a.router.key(30, true), Effect::Inject(30, true)),
            (a.router.key(30, false), Effect::Inject(30, false)),
            (a.router.key(272, true), Effect::Inject(272, true)),
            (a.router.motion(-4000, 17), Effect::Motion(-4000, 17)),
            (a.router.key(272, false), Effect::Inject(272, false)),
            (a.router.scroll(120, -60), Effect::Scroll(120, -60)),
        ] {
            if target == a.mesh.id() {
                assert!(actions.is_empty());
            } else {
                assert!(matches!(actions.as_slice(), [Effect::Send(id,_)] if *id==target));
                a.send(&actions);
                let recipient = if target == b.mesh.id() {
                    &mut b
                } else {
                    &mut c
                };
                recipient.until(|_, effects| effects == std::slice::from_ref(&expected));
            }
        }
    }
}
