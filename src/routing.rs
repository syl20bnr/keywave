//! Only an explicit *local* switch can arm forwarding. A remote focus
//! announcement may select our injector or update the on-screen indicator.
use keywave::{Id, Snapshot};
use relay_links::Packet;

#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    Route(bool),
    Send(Id, Packet),
    Inject(u16, bool),
    Motion(i32, i32),
    Scroll(i32, i32),
    Feedback,
    /// Feedback for a return home, which shows only that computer.
    Home,
}

#[derive(Debug)]
pub struct Router {
    pub state: Snapshot,
    // Logical time breaks simultaneous switches consistently without NTP.
    clock: u64,
    focus: (u64, Id),
    // Returning to the controller transfers text without reversing input.
    return_clipboard: Option<(Id, bool)>,
    remainder: [i64; 2],
}

impl Router {
    pub fn new(state: Snapshot) -> Self {
        Self {
            clock: 0,
            focus: (0, state.local),
            return_clipboard: None,
            remainder: [0; 2],
            state,
        }
    }

    pub fn sending(&self) -> bool {
        self.focus.1 == self.state.local && self.state.target != self.state.local
    }

    pub fn clipboard_route(&self) -> Option<(Id, u64, bool)> {
        if let Some((peer, send)) = self.return_clipboard {
            return Some((peer, self.focus.0, send));
        }
        if self.sending() {
            Some((self.state.target, self.focus.0, true))
        } else {
            self.state
                .runtime
                .receiving
                .map(|id| (id, self.focus.0, false))
        }
    }

    fn ready(&self, id: Id) -> bool {
        id == self.state.local || self.state.peers.iter().any(|p| p.id == id && p.ready)
    }

    pub fn joined(&self, peer: Id) -> Vec<Effect> {
        let mut actions = vec![Effect::Send(
            peer,
            Packet::Clock {
                counter: self.clock,
            },
        )];
        if self.sending() {
            actions.push(Effect::Send(
                peer,
                Packet::Focus {
                    counter: self.focus.0,
                    target: self.state.target,
                    name: self.state.target_name().to_owned(),
                    home: false,
                },
            ));
        }
        actions
    }

    pub fn next(&mut self) -> Vec<Effect> {
        let order = self.state.cycle();
        let current = order
            .iter()
            .position(|&id| id == self.state.target)
            .unwrap_or(0);
        self.select(order[(current + 1) % order.len()])
    }

    pub fn home(&mut self) -> Vec<Effect> {
        self.switch(self.state.local, true)
    }

    pub fn select(&mut self, target: Id) -> Vec<Effect> {
        self.switch(target, false)
    }

    fn switch(&mut self, target: Id, home: bool) -> Vec<Effect> {
        // A tray menu may have been open while the peer disconnected.
        if !self.ready(target) || !self.state.can_send(target) {
            return vec![];
        }
        let mut actions = vec![];
        self.return_clipboard =
            (self.sending() && target == self.state.local && self.ready(self.state.target))
                .then_some((self.state.target, false));
        if self.sending() {
            actions.push(Effect::Send(
                self.state.target,
                Packet::Release {
                    counter: self.focus.0,
                },
            ));
        }
        self.clock = self.clock.saturating_add(1);
        self.state.runtime.receiving = None;
        self.focus = (self.clock, self.state.local);
        self.state.target = target;
        self.remainder = [0; 2];
        actions.push(Effect::Route(self.sending()));
        for peer in self.state.peers.iter().filter(|p| p.ready) {
            actions.push(Effect::Send(
                peer.id,
                Packet::Focus {
                    counter: self.clock,
                    target,
                    name: self.state.target_name().to_owned(),
                    home,
                },
            ));
        }
        actions.push(if home { Effect::Home } else { Effect::Feedback });
        actions
    }

    pub fn key(&self, code: u16, down: bool) -> Vec<Effect> {
        self.forward(|counter| Packet::Key {
            counter,
            code,
            down,
        })
    }

    pub fn motion(&mut self, dx: i32, dy: i32) -> Vec<Effect> {
        if !self.sending() {
            return vec![];
        }
        let speed = self
            .state
            .preferences
            .controls
            .rule(self.state.target)
            .speed;
        // Preserve subpixel motion even for slow or negative one-count deltas.
        let mut scale = |axis: usize, value: i32| {
            let total = i64::from(value) * i64::from(speed) + self.remainder[axis];
            self.remainder[axis] = total % 100;
            (total / 100).clamp(i32::MIN as i64, i32::MAX as i64) as i32
        };
        let (dx, dy) = (scale(0, dx), scale(1, dy));
        if dx == 0 && dy == 0 {
            return vec![];
        }
        self.forward(|counter| Packet::Motion { counter, dx, dy })
    }

    pub fn scroll(&self, dx: i32, dy: i32) -> Vec<Effect> {
        self.forward(|counter| Packet::Scroll { counter, dx, dy })
    }

    fn forward(&self, packet: impl FnOnce(u64) -> Packet) -> Vec<Effect> {
        if self.sending() {
            vec![Effect::Send(self.state.target, packet(self.focus.0))]
        } else {
            vec![]
        }
    }

    pub fn receive(&mut self, sender: Id, packet: Packet) -> Vec<Effect> {
        if !self.ready(sender) || sender == self.state.local {
            return vec![];
        }
        let allow_input = self.state.preferences.controls.rule(sender).receive;
        match packet {
            // Even a one-way pair must agree on the next switch after a restart.
            Packet::Clock { counter } => self.clock = self.clock.max(counter),
            Packet::Focus {
                counter,
                target,
                name,
                home,
            } if (counter, sender) > self.focus => {
                self.clock = self.clock.max(counter);
                if !allow_input {
                    // Our destination can end a handoff. It cannot choose a
                    // new destination for us or take control of this computer.
                    if self.sending() && self.state.target == sender {
                        self.focus = (self.clock, self.state.local);
                        self.state.target = self.state.local;
                        return vec![Effect::Route(false), Effect::Feedback];
                    }
                    return vec![];
                }
                self.return_clipboard = (self.focus.1 == sender
                    && self.state.target == self.state.local
                    && target == sender)
                    .then_some((sender, true));
                self.focus = (counter, sender);
                self.state.runtime.receiving = (target == self.state.local).then_some(sender);
                self.state.target = target;
                self.state.announced_name = name;
                let feedback = if home { Effect::Home } else { Effect::Feedback };
                return vec![Effect::Route(false), feedback];
            }
            _ if !allow_input => {}
            Packet::Key {
                counter,
                code,
                down,
            } if self.accepts(sender, counter) => {
                return vec![Effect::Inject(code, down)];
            }
            Packet::Motion { counter, dx, dy } if self.accepts(sender, counter) => {
                return vec![Effect::Motion(dx, dy)];
            }
            Packet::Scroll { counter, dx, dy } if self.accepts(sender, counter) => {
                return vec![Effect::Scroll(dx, dy)];
            }
            Packet::Release { counter } if self.accepts(sender, counter) => {
                // Keep the focus owner until the following Focus tells us
                // whether the controller went home. Stop input immediately.
                self.state.runtime.receiving = None;
                return vec![Effect::Route(false)];
            }
            _ => {}
        }
        vec![]
    }

    fn accepts(&self, sender: Id, counter: u64) -> bool {
        self.focus == (counter, sender) && self.state.runtime.receiving == Some(sender)
    }

    pub fn lost(&mut self, id: Id) -> Vec<Effect> {
        if matches!(self.return_clipboard, Some((peer, _)) if peer == id) {
            self.return_clipboard = None;
        }
        if let Some(peer) = self.state.peers.iter_mut().find(|p| p.id == id) {
            peer.ready = false;
        }
        if id != self.state.target && id != self.focus.1 {
            return vec![];
        }
        if self.sending() {
            return self.select(self.state.local);
        }
        self.return_clipboard = None;
        self.state.runtime.receiving = None;
        self.focus = (self.clock, self.state.local);
        self.state.target = self.state.local;
        vec![Effect::Route(false), Effect::Feedback]
    }
}

#[cfg(test)]
mod lan_test;

#[cfg(test)]
mod tests {
    use super::*;
    use keywave::{Computer, Preferences};

    const A: Id = [1; 32];
    const B: Id = [2; 32];
    const C: Id = [3; 32];

    fn desk(local: Id) -> Router {
        Router::new(Snapshot {
            layout: Default::default(),
            announced_name: String::new(),
            local,
            target: local,
            preferences: Preferences::new(format!("Desk {}", local[0])),
            runtime: Default::default(),
            notice: None,
            peers: [A, B, C]
                .into_iter()
                .filter(|id| *id != local)
                .map(|id| Computer {
                    id,
                    name: format!("Desk {}", id[0]),
                    os: None,
                    trusted: true,
                    online: true,
                    ready: true,
                })
                .collect(),
        })
    }

    #[test]
    fn f9_at_home_then_f8_delivers_input_to_the_next_peer() {
        let (mut a, mut b) = (desk(A), desk(B));
        for _ in 0..3 {
            for remote in [false, true, false] {
                let actions = if remote { a.next() } else { a.home() };
                assert!(actions.contains(&Effect::Route(remote)));
                for action in actions {
                    if let Effect::Send(B, packet) = action {
                        b.receive(A, packet);
                    }
                }
                if remote {
                    for down in [true, false] {
                        let [Effect::Send(B, packet)] = &a.key(30, down)[..] else {
                            panic!("expected a key event for B");
                        };
                        assert_eq!(b.receive(A, packet.clone()), [Effect::Inject(30, down)]);
                    }
                }
            }
        }
    }

    #[test]
    fn full_cycle_fans_out_feedback_and_sends_keys_only_to_target() {
        let (mut a, mut b, mut c) = (desk(A), desk(B), desk(C));
        for target in [B, C, A] {
            let effects = a.next();
            assert_eq!(a.state.target, target);
            assert!(effects.contains(&Effect::Feedback));
            for observer in [&mut b, &mut c] {
                let mut feedback = 0;
                for effect in &effects {
                    if let Effect::Send(id, packet) = effect
                        && *id == observer.state.local
                    {
                        feedback += usize::from(
                            observer
                                .receive(A, packet.clone())
                                .contains(&Effect::Feedback),
                        );
                    }
                }
                assert_eq!(feedback, 1);
                assert_eq!(observer.state.target, target);
                assert!(!observer.sending());
            }
            let keys = a.key(30, true);
            if target == A {
                assert!(keys.is_empty());
            } else {
                let [Effect::Send(id, packet)] = keys.as_slice() else {
                    panic!()
                };
                assert_eq!(*id, target);
                assert_eq!(
                    b.receive(A, packet.clone())
                        .contains(&Effect::Inject(30, true)),
                    target == B
                );
                assert_eq!(
                    c.receive(A, packet.clone())
                        .contains(&Effect::Inject(30, true)),
                    target == C
                );
            }
        }
    }

    #[test]
    fn mouse_follows_the_keyboard_across_displays_until_release() {
        let (mut a, mut b) = (desk(A), desk(B));
        assert!(a.motion(1, 2).is_empty());
        assert!(a.scroll(0, 120).is_empty());
        for action in a.next() {
            if let Effect::Send(B, packet) = action {
                b.receive(A, packet);
            }
        }
        for (actions, expected) in [
            (a.key(272, true), Effect::Inject(272, true)),
            (a.motion(-8000, 3000), Effect::Motion(-8000, 3000)),
            (a.scroll(-120, 30), Effect::Scroll(-120, 30)),
        ] {
            let [Effect::Send(B, packet)] = actions.as_slice() else {
                panic!("only B should receive mouse input")
            };
            assert!(b.receive(C, packet.clone()).is_empty());
            assert_eq!(b.receive(A, packet.clone()), [expected]);
            assert_eq!(a.state.target, B);
            assert_eq!(b.state.target, B);
        }
        let release = a.next();
        assert!(release.contains(&Effect::Send(B, Packet::Release { counter: 1 })));
        assert_eq!(
            b.receive(A, Packet::Release { counter: 1 }),
            [Effect::Route(false)]
        );
        assert!(
            b.receive(
                A,
                Packet::Motion {
                    counter: 1,
                    dx: 1,
                    dy: 2
                }
            )
            .is_empty()
        );
        assert!(
            b.receive(
                A,
                Packet::Scroll {
                    counter: 1,
                    dx: 0,
                    dy: 120
                }
            )
            .is_empty()
        );
        assert_eq!(a.state.target, C);
        assert!(a.home().contains(&Effect::Route(false)));
        assert!(a.motion(10, 10).is_empty());
    }

    #[test]
    fn ignores_old_wrong_and_unapproved_sources_and_releases_on_loss() {
        let mut a = desk(A);
        let key = Packet::Key {
            counter: 3,
            code: 42,
            down: true,
        };
        a.receive(
            B,
            Packet::Focus {
                counter: 3,
                target: A,
                name: "Desk 1".into(),
                home: true,
            },
        );
        assert_eq!(a.state.runtime.receiving, Some(B));
        assert!(a.receive(C, key.clone()).is_empty());
        assert_eq!(a.receive(B, key.clone()), [Effect::Inject(42, true)]);
        assert!(a.lost(B).contains(&Effect::Route(false)));
        assert_eq!(a.state.runtime.receiving, None);
        assert!(a.receive(B, key.clone()).is_empty());
        assert!(
            a.receive(
                B,
                Packet::Focus {
                    counter: 8,
                    target: B,
                    name: "Desk 2".into(),
                    home: false,
                }
            )
            .is_empty()
        );
        a.home();
        assert!(a.receive(C, key).is_empty());
        a.next();
        assert_eq!(a.state.target, C);
        assert!(a.lost(C).contains(&Effect::Route(false)));
        assert!(!a.sending());
    }

    #[test]
    fn tray_selection_skips_intermediate_peers_and_rechecks_availability() {
        let mut router = desk(A);
        assert!(router.select(C).contains(&Effect::Route(true)));
        router.lost(B);
        assert!(router.select(B).is_empty());
        assert_eq!(router.state.target, C);
        assert!(router.sending());
    }

    #[test]
    fn directional_permissions_apply_to_cycle_direct_selection_and_injection() {
        let mut a = desk(A);
        a.state.runtime.receive_only.push(B);
        assert!(a.select(B).is_empty());
        a.next();
        assert_eq!(a.state.target, C);
        a.state.preferences.controls.set_rule(
            B,
            keywave::Rule {
                receive: false,
                ..Default::default()
            },
        );
        assert!(
            a.receive(
                B,
                Packet::Focus {
                    counter: 100,
                    target: A,
                    name: "Desk".into(),
                    home: false,
                }
            )
            .is_empty()
        );
        assert!(
            a.receive(
                B,
                Packet::Key {
                    counter: 100,
                    code: 42,
                    down: true
                }
            )
            .is_empty()
        );
        assert_eq!(a.state.target, C);
    }

    #[test]
    fn custom_order_and_fractional_pointer_speed_are_per_destination() {
        let mut a = desk(A);
        a.state.preferences.controls.order = vec![C, B];
        a.state.preferences.controls.set_rule(
            C,
            keywave::Rule {
                speed: 50,
                ..Default::default()
            },
        );
        a.next();
        assert_eq!(a.state.target, C);
        assert!(a.motion(-1, 1).is_empty());
        assert!(matches!(
            a.motion(-1, 1).as_slice(),
            [Effect::Send(C, Packet::Motion { dx: -1, dy: 1, .. })]
        ));
        a.next();
        assert_eq!(a.state.target, B);
        assert!(!a.motion(1, 1).is_empty());
    }

    #[test]
    fn returning_home_brings_back_text_without_reversing_input() {
        for receive in [false, true] {
            let (mut a, mut b) = (desk(A), desk(B));
            a.state.peers.retain(|p| p.id == B);
            a.state.preferences.controls.set_rule(
                B,
                keywave::Rule {
                    receive,
                    clipboard: true,
                    ..Default::default()
                },
            );
            if !receive {
                b.state.runtime.receive_only.push(A);
            }
            let deliver = |actions: Vec<Effect>, receiver: &mut Router| {
                for action in actions {
                    if let Effect::Send(B, packet) = action {
                        receiver.receive(A, packet);
                    }
                }
            };
            for (home, counter) in [(false, 2), (true, 4)] {
                deliver(a.next(), &mut b);
                assert_eq!(a.clipboard_route(), Some((B, counter - 1, true)));
                assert_eq!(b.clipboard_route(), Some((A, counter - 1, false)));
                deliver(if home { a.home() } else { a.next() }, &mut b);
                assert_eq!(a.clipboard_route(), Some((B, counter, false)));
                assert_eq!(b.clipboard_route(), Some((A, counter, true)));
                assert!(a.state.runtime.receiving.is_none());
                assert!(!b.sending());
                assert!(
                    a.receive(
                        B,
                        Packet::Motion {
                            counter,
                            dx: 1,
                            dy: 1
                        }
                    )
                    .is_empty()
                );
            }
            a.lost(B);
            b.lost(A);
            assert_eq!(a.clipboard_route(), None);
            assert_eq!(b.clipboard_route(), None);
        }
    }

    #[test]
    fn only_the_previous_controller_can_get_return_text() {
        let mut b = desk(B);
        for (counter, sender, target) in [(1, A, A), (2, A, B), (3, C, C), (4, A, A)] {
            b.receive(
                sender,
                Packet::Focus {
                    counter,
                    target,
                    name: String::new(),
                    home: true,
                },
            );
            if target != B {
                assert_eq!(b.clipboard_route(), None);
            }
        }
    }

    #[test]
    fn outbound_only_peer_resyncs_after_restart_and_can_end_a_handoff() {
        let (mut a, mut b) = (desk(A), desk(B));
        a.state.preferences.controls.set_rule(
            B,
            keywave::Rule {
                receive: false,
                ..Default::default()
            },
        );
        b.state.runtime.receive_only.push(A);
        for _ in 0..10 {
            b.home();
        }
        let deliver = |actions: Vec<Effect>, sender: Id, receiver: &mut Router| {
            for action in actions {
                if let Effect::Send(target, packet) = action
                    && target == receiver.state.local
                {
                    receiver.receive(sender, packet);
                }
            }
        };
        deliver(b.joined(A), B, &mut a);
        deliver(a.next(), A, &mut b);
        assert_eq!(b.state.runtime.receiving, Some(A));
        deliver(b.home(), B, &mut a);
        assert!(!a.sending());
        assert_eq!(a.state.target, A);
        assert!(a.state.runtime.receiving.is_none());
        assert!(a.key(30, true).is_empty());
        deliver(a.next(), A, &mut b);
        assert_eq!(b.state.runtime.receiving, Some(A));
    }

    #[test]
    fn concurrent_switches_converge_and_only_local_action_can_redirect() {
        let (mut a, mut b) = (desk(A), desk(B));
        a.next();
        b.next();
        a.receive(
            B,
            Packet::Focus {
                counter: 1,
                target: C,
                name: "Desk 3".into(),
                home: false,
            },
        );
        b.receive(
            A,
            Packet::Focus {
                counter: 1,
                target: B,
                name: "Desk 2".into(),
                home: false,
            },
        );
        assert_eq!(a.state.target, b.state.target);
        assert!(!a.sending());
        assert!(b.sending());
        a.receive(B, Packet::Clock { counter: 110 });
        assert!(a.home().contains(&Effect::Send(
            B,
            Packet::Focus {
                counter: 111,
                target: A,
                name: "Desk 1".into(),
                home: true,
            }
        )));
        assert!(!a.sending());
    }
}
