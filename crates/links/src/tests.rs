use super::*;
use std::time::Duration;
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};

fn pair() -> (Mesh, Mesh) {
    let key = DiscoveryKey::generate().unwrap();
    pair_with(&key, &key)
}

fn pair_with(first: &DiscoveryKey, second: &DiscoveryKey) -> (Mesh, Mesh) {
    let a = Mesh::new(generate_secret().unwrap(), "First".into(), vec![], first)
        .unwrap()
        .0;
    let b = Mesh::new(generate_secret().unwrap(), "Second".into(), vec![], second)
        .unwrap()
        .0;
    if a.hub.alias < b.hub.alias {
        (a, b)
    } else {
        (b, a)
    }
}

async fn open(
    a: &Mesh,
    b: &Mesh,
    expected: Alias,
) -> [tokio::task::JoinHandle<Result<(), LinkError>>; 2] {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dial = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (accepted, _) = listener.accept().await.unwrap();
    [
        tokio::spawn(wire::connect(a.hub.clone(), dial, Some(expected))),
        tokio::spawn(wire::connect(b.hub.clone(), accepted, None)),
    ]
}

async fn next(mesh: &Mesh) -> Event {
    // Large transfers take seconds without optimizations on a busy machine.
    timeout(Duration::from_secs(20), mesh.events.recv_async())
        .await
        .unwrap()
        .unwrap()
        .current()
        .expect("event belongs to the current session")
}

#[test]
fn legacy_hello_keeps_its_shape_without_an_os() {
    let message: Message =
        serde_json::from_str(r#"{"Hello":{"name":"Desk","trusted":false}}"#).unwrap();
    assert_eq!(
        serde_json::to_value(message).unwrap(),
        serde_json::json!({"Hello": {
            "name": "Desk", "trusted": false, "receive_only": false, "clipboard": false
        }})
    );
}

#[tokio::test]
async fn only_approved_recipients_get_the_senders_os() {
    let (a, b) = pair();
    a.trust(b.id(), true);
    open(&a, &b, b.hub.alias).await;
    assert!(matches!(next(&a).await, Event::Peer { os: None, .. }));
    assert!(matches!(
        next(&b).await,
        Event::Peer { os: Some(os), .. } if os == std::env::consts::OS
    ));
    b.trust(a.id(), true);
    assert!(matches!(
        next(&a).await,
        Event::Peer { os: Some(os), ready: true, .. } if os == std::env::consts::OS
    ));
    let unknown =
        serde_json::from_str(r#"{"Hello":{"name":"Desk","trusted":true,"os":"future-os"}}"#)
            .unwrap();
    a.hub.receive(b.id(), unknown).unwrap();
    assert!(matches!(
        next(&a).await,
        Event::Peer {
            os: None,
            ready: true,
            ..
        }
    ));
}

#[tokio::test]
async fn encrypted_links_require_both_approvals_then_preserve_order() {
    check_approvals(pair()).await;
}

#[tokio::test]
async fn switch_files_need_both_file_permissions_in_addition_to_text() {
    for mutual in [false, true] {
        let (a, b) = pair();
        for (local, remote) in [(&a, &b), (&b, &a)] {
            local.trust(remote.id(), true);
            let mut peers = local.hub.peers.lock().unwrap();
            peers.clipboard.insert(remote.id());
            if mutual || local.id() == a.id() {
                peers.clipboard_files.insert(remote.id());
            }
        }
        open(&a, &b, b.hub.alias).await;
        for peer in [&a, &b] {
            assert!(matches!(
                next(peer).await,
                Event::Peer {
                    clipboard: true,
                    ..
                }
            ));
        }
        assert_eq!(a.shares_files(b.id()), mutual);
        assert_eq!(b.shares_files(a.id()), mutual);
        let files = Content::Files(vec![
            ("data.xyz".into(), (0..=255).cycle().take(90_000).collect()),
            ("empty".into(), vec![]),
        ]);
        let image = Content::Image(vec![7; 8193]);
        assert_eq!(a.handoff(b.id(), 2, &files), mutual);
        assert_eq!(b.handoff(a.id(), 3, &image), mutual);
        if mutual {
            assert_eq!(next(&b).await, Event::Handoff(a.id(), 2, files));
            assert_eq!(next(&a).await, Event::Handoff(b.id(), 3, image));
        }
    }
}

#[tokio::test]
async fn clipboard_needs_both_opt_ins_but_input_can_be_one_way() {
    for mutual in [false, true] {
        let (a, b) = pair();
        a.approve(b.id(), true, false);
        b.trust(a.id(), true);
        a.hub.peers.lock().unwrap().clipboard.insert(b.id());
        if mutual {
            b.hub.peers.lock().unwrap().clipboard.insert(a.id());
        }
        open(&a, &b, b.hub.alias).await;
        for peer in [&a, &b] {
            assert!(
                matches!(next(peer).await, Event::Peer {ready: true, clipboard, ..} if clipboard == mutual)
            );
        }
        let long = Content::Text("☕".repeat(100_000).into());
        assert_eq!(a.handoff(b.id(), 4, &long), mutual);
        if mutual {
            assert_eq!(next(&b).await, Event::Handoff(a.id(), 4, long));
        }
        let text = "☕".repeat(2000);
        a.send_clipboard(b.id(), 5, &text);
        b.send_clipboard(a.id(), 6, "return trip");
        let after = Packet::Clock { counter: 6 };
        assert!(a.send(b.id(), after.clone()));
        assert!(b.send(a.id(), after.clone()));
        if mutual {
            let mut buffer = ClipboardBuffer::default();
            loop {
                let Event::Received(sender, Packet::Clipboard { counter: 5, chunk }) =
                    next(&b).await
                else {
                    panic!()
                };
                assert_eq!(sender, a.id());
                if let Some(received) = buffer.push(chunk) {
                    assert_eq!(*received, text);
                    break;
                }
            }
        }
        assert_eq!(next(&b).await, Event::Received(a.id(), after.clone()));
        if mutual {
            let Event::Received(sender, Packet::Clipboard { counter: 6, chunk }) = next(&a).await
            else {
                panic!("missing return clipboard")
            };
            assert_eq!(sender, b.id());
            assert_eq!(
                *ClipboardBuffer::default().push(chunk).unwrap(),
                "return trip"
            );
        }
        assert_eq!(next(&a).await, Event::Received(b.id(), after));
    }
}

#[tokio::test]
async fn open_discovery_still_requires_both_approvals() {
    check_approvals(pair_with(&DiscoveryKey::open(), &DiscoveryKey::open())).await;
}

async fn check_approvals((a, b): (Mesh, Mesh)) {
    let (wake, ready) = std::sync::mpsc::sync_channel(1);
    b.wake_on_input(wake);
    open(&a, &b, b.hub.alias).await;
    for (mesh, other) in [(&a, &b), (&b, &a)] {
        assert!(
            matches!(next(mesh).await, Event::Peer {id,trusted:false,ready:false,..} if id == other.id())
        );
    }

    let focus = Packet::Focus {
        counter: 1,
        target: b.id(),
        name: "Second".into(),
        home: false,
    };
    a.trust(b.id(), true);
    assert!(matches!(
        next(&a).await,
        Event::Peer {
            trusted: true,
            ready: false,
            ..
        }
    ));
    assert!(matches!(
        next(&b).await,
        Event::Peer {
            trusted: false,
            ready: false,
            ..
        }
    ));
    assert!(!a.send(b.id(), focus.clone()));
    assert!(!b.send(a.id(), focus.clone()));
    b.trust(a.id(), true);
    assert!(matches!(next(&a).await, Event::Peer { ready: true, .. }));
    assert!(matches!(next(&b).await, Event::Peer { ready: true, .. }));

    let packets = [
        Packet::Clock { counter: 0 },
        focus.clone(),
        Packet::Key {
            counter: 1,
            code: 4,
            down: true,
        },
        Packet::Key {
            counter: 1,
            code: 272,
            down: true,
        },
        Packet::Motion {
            counter: 1,
            dx: -320,
            dy: 80,
        },
        Packet::Key {
            counter: 1,
            code: 272,
            down: false,
        },
        Packet::Scroll {
            counter: 1,
            dx: 120,
            dy: -30,
        },
        Packet::Key {
            counter: 1,
            code: 4,
            down: false,
        },
        Packet::Release { counter: 1 },
    ];
    for packet in &packets {
        assert!(a.send(b.id(), packet.clone()));
    }
    for packet in packets {
        assert_eq!(next(&b).await, Event::Received(a.id(), packet));
    }
    assert_eq!(ready.try_recv(), Ok(()));
    b.rename("Desk".into());
    assert!(matches!(next(&a).await, Event::Peer {name,ready:true,..} if name == "Desk"));

    b.trust(a.id(), false);
    assert!(!b.send(a.id(), focus.clone()));
    assert_eq!(next(&b).await, Event::Gone(a.id()));
    assert_eq!(next(&a).await, Event::Gone(b.id()));
    open(&a, &b, b.hub.alias).await;
    assert!(matches!(
        next(&a).await,
        Event::Peer {
            trusted: true,
            ready: false,
            ..
        }
    ));
    assert!(matches!(
        next(&b).await,
        Event::Peer {
            trusted: false,
            ready: false,
            ..
        }
    ));
    assert!(!a.send(b.id(), focus));
}

#[tokio::test]
async fn wrong_discovery_alias_cannot_open_a_ready_link() {
    let (a, b) = pair();
    rejected(&a, &b, [255; 16]).await;
}

#[tokio::test]
async fn different_keys_block_preapproved_peers_even_with_a_direct_tcp_connection() {
    let (a, b) = pair_with(
        &DiscoveryKey::generate().unwrap(),
        &DiscoveryKey::generate().unwrap(),
    );
    rejected(&a, &b, b.hub.alias).await;
    let (a, b) = pair_with(&DiscoveryKey::open(), &DiscoveryKey::generate().unwrap());
    rejected(&a, &b, b.hub.alias).await;
}

async fn rejected(a: &Mesh, b: &Mesh, expected: Alias) {
    a.trust(b.id(), true);
    b.trust(a.id(), true);
    for task in open(a, b, expected).await {
        assert!(
            timeout(Duration::from_secs(4), task)
                .await
                .unwrap()
                .unwrap()
                .is_err()
        );
    }
    // Neither side ever reported a name, approval status or data packet.
    assert_eq!(a.try_recv(), None);
    assert_eq!(b.try_recv(), None);
    assert!(!a.send(
        b.id(),
        Packet::Key {
            counter: 1,
            code: 30,
            down: true
        }
    ));
    assert!(!b.send(a.id(), Packet::Clock { counter: 1 }));
}

#[tokio::test]
async fn duplicate_links_do_not_unseat_an_active_pair_and_overload_closes_it() {
    let (a, b) = pair();
    a.trust(b.id(), true);
    b.trust(a.id(), true);
    open(&a, &b, b.hub.alias).await;
    assert!(matches!(next(&a).await, Event::Peer { ready: true, .. }));
    assert!(matches!(next(&b).await, Event::Peer { ready: true, .. }));
    open(&a, &b, b.hub.alias).await;
    a.rename("Still here".into());
    assert!(matches!(next(&b).await, Event::Peer {name,ready:true,..} if name == "Still here"));

    // No task can drain outgoing data during this synchronous burst.
    let packet = Packet::Release { counter: 1 };
    assert!((0..256).any(|_| !a.send(b.id(), packet.clone())));
    assert_eq!(next(&a).await, Event::Gone(b.id()));
    assert_eq!(next(&b).await, Event::Gone(a.id()));
}

#[tokio::test]
async fn a_stalled_link_survives_fast_movement_and_delivers_all_of_it() {
    let (a, b) = pair();
    a.trust(b.id(), true);
    b.trust(a.id(), true);
    open(&a, &b, b.hub.alias).await;
    assert!(matches!(next(&a).await, Event::Peer { ready: true, .. }));
    assert!(matches!(next(&b).await, Event::Peer { ready: true, .. }));
    // No task can drain outgoing data during this synchronous burst.
    let motion = Packet::Motion {
        counter: 1,
        dx: 3,
        dy: -1,
    };
    assert!((0..5000).all(|_| a.send(b.id(), motion.clone())));
    assert!(a.send(b.id(), Packet::Release { counter: 1 }));
    let mut total = (0, 0);
    loop {
        match next(&b).await {
            Event::Received(_, Packet::Motion { dx, dy, .. }) => {
                total = (total.0 + dx, total.1 + dy);
            }
            Event::Received(_, Packet::Release { .. }) => break,
            event => panic!("{event:?}"),
        }
    }
    assert_eq!(total, (15_000, -5000));
}

#[test]
fn peer_labels_cannot_inject_newlines_or_override_text_direction() {
    assert_eq!(display_name(" \nDesk\u{202e} "), "Desk");
    assert_eq!(display_name("\n"), "Computer");
    assert_eq!(display_name(&"文".repeat(100)).chars().count(), 24);
}

#[tokio::test]
async fn queued_keys_expire_when_their_link_is_revoked() {
    let (a, b) = pair();
    a.trust(b.id(), true);
    b.trust(a.id(), true);
    open(&a, &b, b.hub.alias).await;
    assert!(matches!(next(&a).await, Event::Peer { ready: true, .. }));
    assert!(matches!(next(&b).await, Event::Peer { ready: true, .. }));
    assert!(a.send(
        b.id(),
        Packet::Key {
            counter: 3,
            code: 5,
            down: true
        }
    ));
    let buffered = timeout(Duration::from_secs(3), b.events.recv_async())
        .await
        .unwrap()
        .unwrap();
    b.trust(a.id(), false);
    assert_eq!(next(&a).await, Event::Gone(b.id()));
    assert_eq!(next(&b).await, Event::Gone(a.id()));
    b.trust(a.id(), true);
    open(&a, &b, b.hub.alias).await;
    assert!(matches!(next(&b).await, Event::Peer { ready: true, .. }));
    assert_eq!(buffered.current(), None);
}

#[tokio::test]
async fn a_large_clipboard_arrives_whole_while_input_keeps_flowing() {
    let (a, b) = pair();
    a.trust(b.id(), true);
    b.trust(a.id(), true);
    open(&a, &b, b.hub.alias).await;
    for peer in [&a, &b] {
        assert!(matches!(
            next(peer).await,
            Event::Peer { transfer: true, .. }
        ));
    }
    let image: Vec<u8> = (0..3_000_000_u32).map(|i| (i % 251) as u8).collect();
    let content = Content::Image(image);
    assert!(a.transfer(b.id(), &content));
    assert!(!a.transfer(b.id(), &content), "one at a time");
    // Both directions at once.
    let reply = Content::Files(vec![("a.txt".into(), vec![1; 500_000])]);
    assert!(b.transfer(a.id(), &reply));
    let key = Packet::Clock { counter: 9 };
    assert!(a.send(b.id(), key.clone()));
    assert_eq!(next(&b).await, Event::Received(a.id(), key));
    let mut events = [vec![], vec![]];
    for (peer, events) in [&a, &b].into_iter().zip(&mut events) {
        events.extend([next(peer).await, next(peer).await]);
    }
    assert!(events[0].contains(&Event::Sent(b.id(), true)));
    assert!(events[0].contains(&Event::Transfer(b.id(), reply)));
    assert!(events[1].contains(&Event::Sent(a.id(), true)));
    assert!(events[1].contains(&Event::Transfer(a.id(), content.clone())));
    assert!(a.transfer(b.id(), &content));
}

#[tokio::test]
async fn computers_that_may_not_control_this_one_can_send_it_a_clipboard() {
    let (a, b) = pair();
    a.approve(b.id(), true, false);
    b.trust(a.id(), true);
    open(&a, &b, b.hub.alias).await;
    for mesh in [&a, &b] {
        assert!(matches!(
            next(mesh).await,
            Event::Peer {
                ready: true,
                transfer: true,
                ..
            }
        ));
    }
    let content = Content::Text("hello".to_owned().into());
    for (from, to) in [(&b, &a), (&a, &b)] {
        assert!(from.transfer(to.id(), &content));
        assert_eq!(next(to).await, Event::Transfer(from.id(), content.clone()));
        assert_eq!(next(from).await, Event::Sent(to.id(), true));
    }
}

#[tokio::test]
async fn a_transfer_needs_both_approvals_and_a_recent_version() {
    let (a, b) = pair();
    a.trust(b.id(), true);
    open(&a, &b, b.hub.alias).await;
    let content = Content::Text("hello".to_owned().into());
    assert!(matches!(
        next(&a).await,
        Event::Peer {
            ready: false,
            transfer: false,
            ..
        }
    ));
    assert!(!a.transfer(b.id(), &content));
    let old = r#"{"Hello":{"name":"Desk","trusted":true}}"#;
    a.hub
        .receive(b.id(), serde_json::from_str(old).unwrap())
        .unwrap();
    assert!(matches!(
        next(&a).await,
        Event::Peer {
            ready: true,
            transfer: false,
            ..
        }
    ));
    assert!(!a.transfer(b.id(), &content));
}

#[tokio::test]
async fn a_layout_arrives_whole_and_spares_older_versions() {
    let (a, b) = pair();
    // Which one controls the other does not matter.
    a.approve(b.id(), true, false);
    b.trust(a.id(), true);
    open(&a, &b, b.hub.alias).await;
    for mesh in [&a, &b] {
        assert!(matches!(next(mesh).await, Event::Peer { ready: true, .. }));
    }
    let layout = |count: u64, most: usize| Layout {
        version: (count, u64::MAX),
        places: (0..most)
            .map(|i| ([200 + i as u8; 32], [i as i8, -(i as i8)]))
            .collect(),
        margin: 40,
    };
    for (count, most) in [(1, 1), (u64::MAX, MOST_PLACES)] {
        for (from, to) in [(&a, &b), (&b, &a)] {
            from.arrange(to.id(), &layout(count, most));
            let arrived = next(to).await;
            assert_eq!(arrived, Event::Layout(from.id(), layout(count, most)));
        }
    }

    // Nobody shares a cell, and there is an end to it.
    let mut crowded = layout(3, 2);
    crowded.places[1].1 = crowded.places[0].1;
    a.arrange(b.id(), &crowded);
    a.arrange(b.id(), &layout(3, MOST_PLACES + 1));
    a.arrange(b.id(), &Layout::default());
    let old = r#"{"Hello":{"name":"Desk","trusted":true,"transfer":true}}"#;
    a.hub
        .receive(b.id(), serde_json::from_str(old).unwrap())
        .unwrap();
    a.arrange(b.id(), &layout(4, 2));
    let key = Packet::Clock { counter: 9 };
    assert!(a.send(b.id(), key.clone()));
    assert_eq!(next(&b).await, Event::Received(a.id(), key));
}

#[test]
fn a_bad_layout_from_the_network_is_dropped() {
    let layout = Layout {
        version: (1, 1),
        places: vec![([1; 32], [0, 0]), ([2; 32], [1, 0])],
        margin: 28,
    };
    let mut arriving = None;
    let mut parts = layout.parts();
    parts[1] = parts[0].clone();
    for part in parts {
        assert_eq!(Layout::collect(&mut arriving, part), None);
    }
    // Another version starts over.
    let newer = Layout {
        version: (2, 1),
        ..layout.clone()
    };
    let [first, second] = <[_; 2]>::try_from(newer.parts()).unwrap();
    let old = layout.parts().remove(0);
    let mut arriving = None;
    assert_eq!(Layout::collect(&mut arriving, old), None);
    assert_eq!(Layout::collect(&mut arriving, first), None);
    assert_eq!(Layout::collect(&mut arriving, second), Some(newer));
}

#[test]
#[ignore = "advertises two ephemeral peers on a private IPv4 LAN with multicast"]
fn discovery_and_disconnect() {
    fn wait(mesh: &Mesh, matches: impl Fn(Event) -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while std::time::Instant::now() < deadline {
            if mesh.try_recv().is_some_and(&matches) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("Timed out waiting for a LAN event")
    }

    let key = DiscoveryKey::generate().unwrap();
    let a = Mesh::start(generate_secret().unwrap(), "Test A".into(), vec![], &key).unwrap();
    let secret = generate_secret().unwrap();
    let b = Mesh::start(secret, "Test B".into(), vec![], &key).unwrap();
    let b_id = b.id();
    wait(
        &a,
        |event| matches!(event, Event::Peer {id, ready:false, ..} if id == b_id),
    );
    wait(
        &b,
        |event| matches!(event, Event::Peer {id, ready:false, ..} if id == a.id()),
    );
    a.trust(b_id, true);
    b.trust(a.id(), true);
    wait(
        &a,
        |event| matches!(event, Event::Peer {id, ready:true, ..} if id == b_id),
    );
    assert!(a.send(b_id, Packet::Clock { counter: 42 }));
    wait(&b, |event| {
        event == Event::Received(a.id(), Packet::Clock { counter: 42 })
    });
    drop(b);
    wait(&a, |event| event == Event::Gone(b_id));

    let changed = DiscoveryKey::generate().unwrap();
    let b = Mesh::start(secret, "Test B".into(), vec![a.id()], &changed).unwrap();
    assert_eq!(b.id(), b_id);
    // Allow two discovery retries after rotation. Both devices still trust
    // each other, but differing keys must keep them separate.
    std::thread::sleep(Duration::from_secs(5));
    assert_eq!(a.try_recv(), None);
    assert_eq!(b.try_recv(), None);
    drop(b);
    let b = Mesh::start(secret, "Test B".into(), vec![a.id()], &key).unwrap();
    wait(
        &a,
        |event| matches!(event, Event::Peer {id, ready:true, ..} if id == b.id()),
    );
}
