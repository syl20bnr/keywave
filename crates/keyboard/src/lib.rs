//! Physical keyboard and mouse routing for an interactive desktop session.
//!
//! The wire format uses a subset of Linux input-event key codes. The target's
//! current keyboard layout translates those positions to characters.

use std::{
    collections::BTreeSet,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
};

#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(target_os = "linux", path = "linux.rs")]
mod platform;

#[cfg(target_os = "macos")]
mod caps_lock;
mod codes;
#[cfg(target_os = "macos")]
mod layout;
#[cfg(target_os = "macos")]
mod media;
mod shortcut;
mod sound;
pub use codes::button as is_button;
pub use platform::diagnostics;
#[cfg(target_os = "macos")]
pub use platform::{ACCESSIBILITY, INPUT_MONITORING, PERMISSIONS};
#[cfg(target_os = "linux")]
pub use platform::{NEEDS_KEYBOARD, NEEDS_MOUSE};
pub use shortcut::{Modifiers, Shortcut};
pub use sound::{Clip, HeldSound, RATE, Sound, Vibe, hold_sound, play_sound};

/// Shortcuts and devices shared by this sender. Shortcuts stay active when
/// only the mouse is shared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    pub next: Shortcut,
    pub home: Shortcut,
    pub direct: Vec<Shortcut>,
    /// Send this computer's clipboard. While another computer has the
    /// keyboard, the key goes there like any other.
    pub share: Option<Shortcut>,
    pub keyboard: bool,
    pub mouse: bool,
    /// Names under /dev/input/by-id to skip, even when readable.
    #[cfg(target_os = "linux")]
    pub ignored_inputs: std::collections::BTreeSet<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            next: Shortcut::function(8).unwrap(),
            home: Shortcut::function(9).unwrap(),
            direct: Vec::new(),
            share: None,
            keyboard: true,
            mouse: true,
            #[cfg(target_os = "linux")]
            ignored_inputs: Default::default(),
        }
    }
}

impl Options {
    pub fn validate(&self) -> Result<(), String> {
        if !self.keyboard && !self.mouse {
            return Err("Share at least one of the keyboard and mouse.".into());
        }
        let mut assigned = BTreeSet::new();
        for (shortcut, _) in self.shortcuts() {
            if !shortcut.is_valid() {
                return Err("Choose another shortcut.".into());
            }
            if !assigned.insert(shortcut) {
                return Err(format!(
                    "{shortcut} is already assigned to another shortcut."
                ));
            }
        }
        Ok(())
    }

    /// Whether a key from another computer is this one's clipboard shortcut.
    pub fn is_share(&self, code: u16, held: Modifiers) -> bool {
        self.shortcut(code, held) == Some(Event::Share)
    }

    /// What a key does in a list that the clipboard shortcut opened. With Shift,
    /// this shortcut goes backward.
    pub fn pick(&self, code: u16, held: Modifiers) -> Option<Pick> {
        if self.share.is_some_and(|share| share.is_shifted(code, held)) {
            return Some(Pick::Previous);
        }
        Pick::from_code(code)
    }

    fn shortcuts(&self) -> impl Iterator<Item = (Shortcut, Event)> {
        [(self.home, Event::Home), (self.next, Event::Next)]
            .into_iter()
            .chain(self.direct.iter().map(|s| (*s, Event::Direct(*s))))
            .chain(self.share.map(|s| (s, Event::Share)))
    }

    fn shortcut(&self, code: u16, held: Modifiers) -> Option<Event> {
        self.shortcuts()
            .filter(|(shortcut, _)| shortcut.matches(code, held))
            .max_by_key(|(shortcut, _)| shortcut.is_exact(code, held))
            .map(|(_, event)| event)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Next,
    Home,
    Direct(Shortcut),
    Share,
    /// The first shortcut pressed after [`Keyboard::set_recording`].
    Recorded(Shortcut),
    /// A key for the open picker.
    Pick(Pick),
    Key {
        code: u16,
        down: bool,
    },
    Motion {
        dx: i32,
        dy: i32,
    },
    Scroll {
        dx: i32,
        dy: i32,
    },
    Error(String),
}

/// What a key does in a list on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Previous,
    Next,
    /// Counted from zero.
    Item(u8),
    Confirm,
    Cancel,
}

impl Pick {
    /// None for a key that has nothing to do with a list.
    fn from_code(code: u16) -> Option<Self> {
        Some(match code {
            103 | 105 => Self::Previous,   // Up, Left
            15 | 106 | 108 => Self::Next,  // Tab, Right, Down
            28 | 57 | 96 => Self::Confirm, // Enter, Space, keypad Enter
            1 | 14 => Self::Cancel,        // Esc, Backspace
            2..=10 => Self::Item(code as u8 - 2),
            _ => return None,
        })
    }
}

pub struct Keyboard {
    platform: platform::Platform,
    events: Events,
    injected: BTreeSet<u16>,
}

impl Keyboard {
    /// Start local. No input leaves this crate except switch commands until armed.
    pub fn start() -> Result<Self, String> {
        Self::start_with(Options::default())
    }

    pub fn start_with(options: Options) -> Result<Self, String> {
        options.validate()?;
        let (capture, events) = channel_with(options);
        Ok(Self {
            platform: platform::Platform::start(capture)?,
            events,
            injected: BTreeSet::new(),
        })
    }

    /// Register once before polling. A single notification can cover many events.
    pub fn wake_on_input(&self, wake: SyncSender<()>) {
        self.events
            .route
            .wake
            .set(wake)
            .expect("already registered");
    }

    pub fn try_recv(&mut self) -> Option<Event> {
        self.events.next()
    }

    /// Call on each handoff, even from one remote computer to another.
    /// This invalidates queued input from the old route.
    pub fn set_remote(&mut self, enabled: bool) -> Result<(), String> {
        if enabled && self.events.stopped.load(SeqCst) {
            return Err("Input listener stopped. Restart the app.".into());
        }
        #[cfg(target_os = "linux")]
        return self.platform.set_remote(enabled);

        #[cfg(not(target_os = "linux"))]
        {
            #[cfg(target_os = "macos")]
            self.platform.set_remote(enabled)?;
            self.events.route.switch(enabled);
            Ok(())
        }
    }

    /// Keep the keys of a list on screen from other applications and report
    /// them as [`Event::Pick`]. Any other key reports a cancellation.
    pub fn set_picking(&mut self, picking: bool) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        self.platform.set_picking(picking)?;
        self.events.route.picking.store(picking, SeqCst);
        Ok(())
    }

    /// Report the next shortcut pressed on this keyboard as
    /// [`Event::Recorded`] instead of running it or passing it on.
    pub fn set_recording(&mut self, recording: bool) {
        // Without the grab, the key also reaches the application in front.
        #[cfg(target_os = "linux")]
        let _ = self.platform.set_picking(recording);
        self.events.route.recording.store(recording, SeqCst);
    }

    /// Call after keeping a key from Windows while another computer holds
    /// Alt or the Windows key. Releasing one alone would open a menu.
    pub fn hide_menu(&self) {
        #[cfg(windows)]
        platform::hide_menu();
    }

    /// Call when another computer starts or stops controlling this one.
    pub fn set_receiving(&mut self, receiving: bool) {
        #[cfg(target_os = "macos")]
        self.platform.set_receiving(receiving);
        #[cfg(not(target_os = "macos"))]
        let _ = receiving;
    }

    /// Apply an event from the authorized source. Never release a physical
    /// key or button for an unrelated up event. Shortcuts belong to the sender.
    /// Our native hooks filter synthetic input before matching any shortcuts.
    pub fn inject(&mut self, code: u16, down: bool) -> Result<(), String> {
        if !codes::known(code) {
            return Ok(());
        }
        let held = self.injected.contains(&code);
        // Only keyboard keys can auto-repeat.
        if (!down && !held) || (down && held && codes::button(code)) {
            return Ok(());
        }
        self.platform.inject(code, down, &self.injected)?;
        if down {
            self.injected.insert(code);
        } else {
            self.injected.remove(&code);
        }
        Ok(())
    }

    pub fn motion(&mut self, dx: i32, dy: i32) -> Result<(), String> {
        self.platform.motion(dx, dy, &self.injected)
    }

    pub fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), String> {
        self.platform.scroll(dx, dy)
    }

    pub fn release_all(&mut self) {
        release_held(&mut self.injected, |code, held| {
            self.platform.inject(code, false, held)
        });
    }
}

fn release_held(
    held: &mut BTreeSet<u16>,
    mut release: impl FnMut(u16, &BTreeSet<u16>) -> Result<(), String>,
) {
    // Button codes sort above every key. Finish a drag before releasing
    // modifiers, even on disconnect. Retain failed releases for a retry.
    for code in held.clone().into_iter().rev() {
        if release(code, held).is_ok() {
            held.remove(&code);
        }
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        self.release_all();
        let _ = self.set_remote(false);
    }
}

// Odd generations mean remote. Every transition invalidates the previous
// generation. The native callback can return home without waiting for the UI.
#[derive(Default)]
struct Route {
    wake: OnceLock<SyncSender<()>>,
    generation: AtomicU64,
    picking: AtomicBool,
    recording: AtomicBool,
    overflow: AtomicBool,
}

impl Route {
    fn switch(&self, remote: bool) -> bool {
        let previous = self.generation.update(SeqCst, SeqCst, |old| {
            (old.wrapping_add(2) & !1) | u64::from(remote)
        });
        previous & 1 != 0
    }
}

// Leave headroom for high polling rates (8 kHz) between worker polls.
const QUEUE_SIZE: usize = 1024;
// At 8 kHz, keep at most one millisecond of buffered movement per packet.
const MOTION_BATCH: usize = 8;

// Only merge vectors along the same ray. A turn, reversal or overflow
// starts a new packet so the remote cursor still visits the intermediate point.
fn merge_motion(dx: i32, dy: i32, x: i32, y: i32) -> Option<(i32, i32)> {
    if dx.signum() != x.signum()
        || dy.signum() != y.signum()
        || i64::from(dx) * i64::from(y) != i64::from(dy) * i64::from(x)
    {
        return None;
    }
    Some((dx.checked_add(x)?, dy.checked_add(y)?))
}

#[cfg(test)]
fn channel() -> (Capture, Events) {
    channel_with(Options::default())
}

fn channel_with(options: Options) -> (Capture, Events) {
    let (tx, rx) = mpsc::sync_channel(QUEUE_SIZE);
    let route = Arc::new(Route::default());
    (
        Capture {
            options,
            route: route.clone(),
            tx,
            held: Modifiers::default(),
            local: Modifiers::default(),
            pressed: [None; codes::MAX as usize + 1],
        },
        Events {
            route,
            rx,
            pending: None,
            stopped: AtomicBool::new(false),
        },
    )
}

struct Events {
    route: Arc<Route>,
    rx: Receiver<(u64, Event)>,
    pending: Option<(u64, Event)>,
    stopped: AtomicBool,
}

impl Events {
    fn next(&mut self) -> Option<Event> {
        loop {
            if self.route.overflow.swap(false, SeqCst) {
                self.pending = None;
                while self.rx.try_recv().is_ok() {}
                return Some(Event::Error("Input queue full. Returned home.".into()));
            }
            match self.pending.take().map_or_else(|| self.rx.try_recv(), Ok) {
                Ok((0, event)) => return Some(event), // switch or failure
                Ok((generation, mut event)) => {
                    if generation != self.route.generation.load(SeqCst) {
                        continue;
                    }
                    if let Event::Motion { dx, dy } = &mut event {
                        for next in self.rx.try_iter().take(MOTION_BATCH - 1) {
                            if let (g, Event::Motion { dx: x, dy: y }) = next
                                && g == generation
                                && let Some(sum) = merge_motion(*dx, *dy, x, y)
                            {
                                (*dx, *dy) = sum;
                            } else {
                                self.pending = Some(next);
                                break;
                            }
                        }
                        if generation != self.route.generation.load(SeqCst) {
                            continue;
                        }
                    }
                    return Some(event);
                }
                Err(TryRecvError::Disconnected) if !self.stopped.swap(true, SeqCst) => {
                    self.route.switch(false);
                    return Some(Event::Error(
                        "Input listener stopped. Restart the app.".into(),
                    ));
                }
                Err(_) => return None,
            }
        }
    }
}

/// Marks a key held since it ran a shortcut or answered a list on screen.
/// Nothing else learns about it before it is released.
const TAKEN: u64 = u64::MAX;

struct Capture {
    options: Options,
    route: Arc<Route>,
    tx: SyncSender<(u64, Event)>,
    // Track currently held physical positions only. A release belongs to
    // the destination of the down event, even across a handoff.
    pressed: [Option<u64>; codes::MAX as usize + 1],
    held: Modifiers,
    /// Those of them that this computer saw go down.
    local: Modifiers,
}

impl Capture {
    fn send(&self, generation: u64, event: Event) {
        // Never block a native input thread on networking or the UI.
        if self.tx.try_send((generation, event)).is_err() {
            self.route.switch(false);
            self.route.overflow.store(true, SeqCst);
        }
        if let Some(wake) = self.route.wake.get() {
            let _ = wake.try_send(());
        }
    }

    /// Hardware removal can strand a held key with no matching release.
    /// Invalidate queued input and release the destination without retiring
    /// a healthy listener or disturbing an unrelated incoming session.
    fn interrupt(&mut self) {
        let sending = self.route.switch(false);
        self.pressed.fill(None);
        self.held = Modifiers::default();
        self.local = Modifiers::default();
        if sending {
            self.send(0, Event::Home);
        }
    }

    /// Hand control back to this computer and report why input stopped.
    #[cfg(target_os = "macos")]
    fn fail(&mut self, reason: &str) {
        self.interrupt();
        self.send(0, Event::Error(reason.into()));
    }

    /// Returns true if the driver should consume this event locally.
    fn motion(&self, dx: i32, dy: i32) -> bool {
        self.pointer(dx, dy, Event::Motion { dx, dy })
    }

    fn scroll(&self, dx: i32, dy: i32) -> bool {
        self.pointer(dx, dy, Event::Scroll { dx, dy })
    }

    fn pointer(&self, dx: i32, dy: i32, event: Event) -> bool {
        let generation = self.route.generation.load(SeqCst);
        if !self.options.mouse || generation & 1 == 0 {
            return false;
        }
        if dx != 0 || dy != 0 {
            self.send(generation, event);
        }
        true
    }

    /// Forget modifiers that the system no longer sees. Their release can go
    /// missing, such as when Win+L locks the screen.
    #[cfg(any(windows, target_os = "macos"))]
    fn refresh_modifiers(&mut self, is_down: impl Fn(u16) -> bool) {
        for code in self.local.keys().filter(|code| !is_down(*code)) {
            self.held.key(code, false);
            self.local.key(code, false);
        }
    }

    fn follow_modifiers(&mut self, code: u16, down: bool) {
        self.held.key(code, down);
        let local = self.route.generation.load(SeqCst) & 1 == 0;
        self.local.key(code, down && local);
    }

    /// Handle a key for a prompt or the list on screen, or the release of a
    /// key taken before.
    fn pick(&mut self, code: u16, down: bool) -> Option<bool> {
        let slot = &mut self.pressed[usize::from(code)];
        if *slot == Some(TAKEN) {
            if !down {
                *slot = None;
            }
            return Some(true);
        }
        let local = self.route.generation.load(SeqCst) & 1 == 0;
        if !local || !down || slot.is_some() {
            return None;
        }
        if self.route.recording.load(SeqCst)
            && let Some(shortcut) = Shortcut::new(code, self.held)
        {
            *slot = Some(TAKEN);
            self.route.recording.store(false, SeqCst);
            self.send(0, Event::Recorded(shortcut));
            return Some(true);
        }
        if !self.route.picking.load(SeqCst) {
            return None;
        }
        if let Some(pick) = self.options.pick(code, self.held) {
            *slot = Some(TAKEN);
            self.send(0, Event::Pick(pick));
            return Some(true);
        }
        // A modifier can start any other shortcut.
        if !codes::button(code)
            && !Modifiers::is_key(code)
            && self.options.shortcut(code, self.held).is_none()
        {
            self.send(0, Event::Pick(Pick::Cancel));
        }
        None
    }

    fn run(&self, shortcut: Event) {
        if shortcut == Event::Home {
            self.route.switch(false);
        }
        self.send(0, shortcut);
    }

    fn key(&mut self, code: u16, down: bool) -> bool {
        if !codes::known(code) {
            return false;
        }
        self.follow_modifiers(code, down);
        if let Some(consumed) = self.pick(code, down) {
            return consumed;
        }
        let current = self.route.generation.load(SeqCst);
        let prior = self.pressed[usize::from(code)];
        if down
            && prior.is_none()
            && let Some(shortcut) = self.options.shortcut(code, self.held)
            // The computer in use sends its own clipboard.
            && !(shortcut == Event::Share && self.options.keyboard && current & 1 != 0)
        {
            self.pressed[usize::from(code)] = Some(TAKEN);
            self.run(shortcut);
            return true;
        }
        let shared = if codes::button(code) {
            self.options.mouse
        } else {
            self.options.keyboard
        };
        // An even generation keeps a key that is not shared on this computer.
        let owner = prior.unwrap_or(if shared { current } else { 0 });
        self.pressed[usize::from(code)] = down.then_some(owner);
        if owner & 1 == 0 {
            return false;
        }
        if owner == current && (prior.is_some() || down) {
            self.send(current, Event::Key { code, down });
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(number: u8) -> Shortcut {
        Shortcut::function(number).unwrap()
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_failure_returns_home_and_says_why() {
        const A: u16 = 30;
        let (mut capture, mut events) = channel();
        capture.route.switch(true);
        assert!(capture.key(A, true));
        capture.fail(PERMISSIONS);
        assert!(!capture.key(A, true));
        assert_eq!(events.next(), Some(Event::Home));
        assert_eq!(events.next(), Some(Event::Error(PERMISSIONS.into())));
        assert_eq!(events.next(), None);
    }

    #[test]
    fn a_list_on_screen_takes_its_keys_and_leaves_the_others() {
        const A: u16 = 30;
        const DOWN: u16 = 108;
        const ENTER: u16 = 28;
        let (mut capture, mut events) = channel();
        // Held before the list opened, so its release belongs elsewhere.
        assert!(!capture.key(ENTER, true));
        capture.route.picking.store(true, SeqCst);
        assert!(!capture.key(ENTER, false));
        for (code, pick) in [
            (DOWN, Pick::Next),
            (4, Pick::Item(2)),
            (ENTER, Pick::Confirm),
        ] {
            assert!(capture.key(code, true));
            assert!(capture.key(code, true), "repeats do nothing");
            assert_eq!(events.next(), Some(Event::Pick(pick)));
            // The list can close before the key comes up.
            capture.route.picking.store(false, SeqCst);
            assert!(capture.key(code, false));
            capture.route.picking.store(true, SeqCst);
            assert_eq!(events.next(), None);
        }
        assert!(!capture.key(A, true));
        assert_eq!(events.next(), Some(Event::Pick(Pick::Cancel)));
        assert!(capture.key(codes::NEXT, true));
        assert_eq!(events.next(), Some(Event::Next));
        assert_eq!(events.next(), None);
    }

    #[test]
    fn shift_turns_the_clipboard_shortcut_around_in_a_list() {
        const SHIFT: u16 = 42;
        const F7: u16 = 65;
        let mut shift = Modifiers::default();
        shift.key(SHIFT, true);
        let options = Options {
            share: Some(f(7)),
            // The open list comes first.
            next: Shortcut::new(F7, shift).unwrap(),
            ..Options::default()
        };
        let (mut capture, mut events) = channel_with(options.clone());
        let mut press = |capture: &mut Capture| {
            assert!(capture.key(F7, true) && capture.key(F7, false));
            events.next().unwrap()
        };
        assert_eq!(press(&mut capture), Event::Share);
        capture.route.picking.store(true, SeqCst);
        assert_eq!(press(&mut capture), Event::Share);
        assert!(!capture.key(SHIFT, true));
        assert_eq!(press(&mut capture), Event::Pick(Pick::Previous));
        capture.route.picking.store(false, SeqCst);
        assert_eq!(press(&mut capture), Event::Next);

        // A shortcut that has Shift already only goes forward.
        let shifted = Options {
            share: Shortcut::new(F7, shift),
            ..options
        };
        assert_eq!(shifted.pick(F7, shift), None);
    }

    #[test]
    fn combinations_run_with_their_exact_modifiers_and_take_only_their_key() {
        const CTRL: u16 = 29;
        const SHIFT: u16 = 42;
        const K: u16 = 37;
        let mut ctrl = Modifiers::default();
        ctrl.key(CTRL, true);
        let next = Shortcut::new(K, ctrl).unwrap();
        let (mut capture, mut events) = channel_with(Options {
            next,
            direct: vec![Shortcut::new(66, ctrl).unwrap(), f(8)],
            ..Options::default()
        });
        assert!(!capture.key(K, true) && !capture.key(K, false));
        assert!(!capture.key(CTRL, true));
        assert!(!capture.key(SHIFT, true));
        assert!(!capture.key(K, true) && !capture.key(K, false));
        assert!(!capture.key(SHIFT, false));
        assert_eq!(events.next(), None);
        assert!(capture.key(K, true) && capture.key(K, true));
        assert_eq!(events.next(), Some(Event::Next));
        // The modifier belongs to the computer that saw it go down, and the
        // key stays taken without it.
        capture.route.switch(true);
        assert!(!capture.key(CTRL, false));
        assert!(capture.key(K, true) && capture.key(K, false));
        assert_eq!(events.next(), None);
        // The remote computer gets the modifier but never the key.
        assert!(capture.key(CTRL, true) && capture.key(K, true));
        assert_eq!(
            events.next(),
            Some(Event::Key {
                code: CTRL,
                down: true
            })
        );
        assert_eq!(events.next(), Some(Event::Next));
        assert_eq!(events.next(), None);
        // The closest match wins.
        assert!(capture.key(66, true) && capture.key(66, false));
        assert!(matches!(events.next(), Some(Event::Direct(s)) if s != f(8)));
        assert!(capture.key(CTRL, false) && capture.key(66, true));
        events.next();
        assert_eq!(events.next(), Some(Event::Direct(f(8))));
    }

    #[test]
    fn recording_takes_one_shortcut_and_runs_none() {
        const SHIFT: u16 = 42;
        let (mut capture, mut events) = channel();
        capture.route.recording.store(true, SeqCst);
        assert!(!capture.key(codes::LEFT, true) && !capture.key(codes::LEFT, false));
        assert!(!capture.key(SHIFT, true));
        assert!(capture.key(codes::NEXT, true) && capture.key(codes::NEXT, false));
        let shortcut = Shortcut::new(codes::NEXT, capture.held);
        assert_eq!(events.next(), shortcut.map(Event::Recorded));
        assert_eq!(events.next(), None);
        assert!(capture.key(codes::NEXT, true));
        assert_eq!(events.next(), Some(Event::Next));
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn a_lost_release_does_not_leave_a_modifier_stuck() {
        let (mut capture, _events) = channel();
        capture.key(125, true);
        capture.route.switch(true);
        capture.key(29, true);
        // The system never saw Ctrl, so it can't tell whether it is down.
        capture.refresh_modifiers(|_| false);
        let mut ctrl = Modifiers::default();
        ctrl.key(29, true);
        assert_eq!(capture.held, ctrl);
    }

    #[test]
    fn the_clipboard_shortcut_goes_to_the_computer_that_has_the_keyboard() {
        const F10: u16 = 68;
        let share = Options {
            share: Some(f(10)),
            ..Options::default()
        };
        let (mut capture, mut events) = channel_with(share.clone());
        assert!(capture.key(F10, true) && capture.key(F10, false));
        assert_eq!(events.next(), Some(Event::Share));
        capture.route.switch(true);
        for down in [true, false] {
            assert!(capture.key(F10, down));
            assert_eq!(events.next(), Some(Event::Key { code: F10, down }));
        }
        // A shared mouse leaves the keyboard here.
        let (mut capture, mut events) = channel_with(Options {
            keyboard: false,
            ..share.clone()
        });
        capture.route.switch(true);
        assert!(capture.key(F10, true));
        assert_eq!(events.next(), Some(Event::Share));
        assert!(
            Options {
                next: f(10),
                ..share
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn interrupted_hardware_returns_home_and_allows_a_fresh_switch() {
        let (mut capture, mut events) = channel();
        assert!(!capture.key(42, true));
        capture.interrupt();
        assert_eq!(events.next(), None);
        capture.route.switch(true);
        assert!(capture.key(42, true));
        assert!(capture.key(codes::LEFT, true));
        assert!(capture.motion(10, 2));
        capture.interrupt();
        assert_eq!(events.next(), Some(Event::Home));
        assert_eq!(events.next(), None);
        assert!(!capture.motion(10, 2));
        assert!(capture.key(codes::NEXT, true));
        assert_eq!(events.next(), Some(Event::Next));
        capture.route.switch(true);
        assert!(capture.key(codes::LEFT, true));
        assert_eq!(
            events.next(),
            Some(Event::Key {
                code: codes::LEFT,
                down: true
            })
        );
    }

    #[test]
    fn options_reject_unreachable_or_ambiguous_shortcuts_and_empty_modes() {
        let mut options = Options::default();
        assert!(options.validate().is_ok());
        for direct in [vec![f(8)], vec![f(9)], vec![f(1), f(1)]] {
            options.direct = direct;
            assert!(options.validate().is_err());
        }
        options.direct.clear();
        options.next = f(9);
        assert!(options.validate().is_err());
        options.next = f(8);
        options.mouse = false;
        options.keyboard = false;
        assert!(options.validate().is_err());
    }

    #[test]
    fn remapped_shortcuts_consume_both_edges_and_restore_f8_and_f9() {
        let (mut capture, mut events) = channel_with(Options {
            home: f(11),
            next: f(12),
            direct: vec![f(1), f(10)],
            ..Options::default()
        });
        for (code, command) in [
            (59, Event::Direct(f(1))),
            (68, Event::Direct(f(10))),
            (88, Event::Next),
        ] {
            assert!(capture.key(code, true));
            assert!(capture.key(code, true));
            assert!(capture.key(code, false));
            assert_eq!(events.next(), Some(command));
            assert_eq!(events.next(), None);
        }
        capture.route.switch(true);
        for code in [codes::NEXT, codes::HOME] {
            for down in [true, false] {
                assert!(capture.key(code, down));
                assert_eq!(events.next(), Some(Event::Key { code, down }));
            }
        }
        assert!(capture.motion(1, 0));
        assert!(capture.key(87, true));
        assert!(!capture.motion(1, 0));
        assert_eq!(events.next(), Some(Event::Home));
        assert_eq!(events.next(), None);
    }

    #[test]
    fn excluded_devices_stay_local_and_shortcuts_always_work() {
        for keyboard in [true, false] {
            let (mut capture, mut events) = channel_with(Options {
                keyboard,
                mouse: !keyboard,
                ..Options::default()
            });
            assert!(capture.key(codes::NEXT, true));
            assert_eq!(events.next(), Some(Event::Next));
            capture.route.switch(true);
            assert!(capture.key(codes::NEXT, false));
            if keyboard {
                assert!(!capture.motion(5, 1));
                assert!(!capture.scroll(0, 120));
                assert!(!capture.key(codes::LEFT, true));
                assert!(!capture.key(codes::LEFT, false));
                assert!(capture.key(42, true));
                assert_eq!(
                    events.next(),
                    Some(Event::Key {
                        code: 42,
                        down: true
                    })
                );
            } else {
                assert!(!capture.key(42, true));
                assert!(!capture.key(42, false));
                assert!(capture.motion(5, 1));
                assert_eq!(events.next(), Some(Event::Motion { dx: 5, dy: 1 }));
            }
            assert!(capture.key(codes::HOME, true));
            assert_eq!(events.next(), Some(Event::Home));
            assert_eq!(events.next(), None);
        }
    }

    #[test]
    fn local_input_never_enters_the_queue_and_hotkeys_fire_on_edges() {
        let (mut capture, mut events) = channel();
        assert!(!capture.key(30, true));
        assert!(!capture.key(30, false));
        assert!(capture.key(codes::NEXT, true));
        assert!(capture.key(codes::NEXT, true));
        assert!(capture.key(codes::NEXT, false));
        assert!(matches!(events.next(), Some(Event::Next)));
        assert!(events.next().is_none());
        assert!(!capture.key(u16::MAX, true));
    }

    #[test]
    fn f9_at_home_preserves_the_next_f8() {
        let (mut capture, mut events) = channel();
        for overlap in [false, true] {
            assert!(capture.key(codes::HOME, true));
            if !overlap {
                assert!(capture.key(codes::HOME, false));
            }
            assert!(capture.key(codes::NEXT, true));
            assert!(capture.key(codes::NEXT, false));
            if overlap {
                assert!(capture.key(codes::HOME, false));
            }
            assert_eq!(events.next(), Some(Event::Home));
            capture.route.switch(false);
            assert_eq!(events.next(), Some(Event::Next));
            capture.route.switch(true);
            assert!(capture.motion(1, 0));
            assert_eq!(events.next(), Some(Event::Motion { dx: 1, dy: 0 }));
            capture.route.switch(false);
        }
    }

    #[test]
    fn disconnect_ends_modified_drag_and_retries_only_failed_releases() {
        const SHIFT: u16 = 42;
        let mut held = BTreeSet::from([SHIFT, codes::LEFT, codes::BACK]);
        let mut released = vec![];
        release_held(&mut held, |code, active| {
            assert!(active.contains(&SHIFT));
            released.push(code);
            if code == codes::BACK {
                Err("blocked".into())
            } else {
                Ok(())
            }
        });
        assert_eq!(released, [codes::BACK, codes::LEFT, SHIFT]);
        assert_eq!(held, BTreeSet::from([codes::BACK]));
        release_held(&mut held, |_, _| Ok(()));
        assert!(held.is_empty());
    }

    #[test]
    fn mouse_input_is_local_until_armed_and_moves_batch_only_between_clicks() {
        let (mut capture, mut events) = channel();
        assert!(!capture.motion(-200, 400));
        assert!(!capture.scroll(-120, 60));
        assert!(!capture.key(codes::LEFT, true));
        capture.route.switch(true);
        assert!(!capture.key(codes::LEFT, false));
        assert!(events.next().is_none());
        for _ in 0..200 {
            assert!(capture.motion(-5, 1));
        }
        assert!(capture.key(codes::LEFT, true));
        assert!(capture.motion(4000, -12));
        assert!(capture.key(codes::LEFT, false));
        assert!(capture.scroll(120, -30));
        for _ in 0..25 {
            assert_eq!(events.next(), Some(Event::Motion { dx: -40, dy: 8 }));
        }
        assert_eq!(
            events.next(),
            Some(Event::Key {
                code: codes::LEFT,
                down: true
            })
        );
        assert_eq!(events.next(), Some(Event::Motion { dx: 4000, dy: -12 }));
        assert_eq!(
            events.next(),
            Some(Event::Key {
                code: codes::LEFT,
                down: false
            })
        );
        assert_eq!(events.next(), Some(Event::Scroll { dx: 120, dy: -30 }));
        assert!(events.next().is_none());
    }

    #[test]
    fn delayed_motion_preserves_turns_and_wakes_once_per_burst() {
        let (capture, mut events) = channel();
        let (wake, ready) = mpsc::sync_channel(1);
        capture.route.wake.set(wake).unwrap();
        capture.route.switch(true);
        let path = [
            (1, 0),
            (-1, 0),
            (0, 1),
            (1, 1),
            (2, 1),
            (i32::MAX, 0),
            (1, 0),
        ];
        for (dx, dy) in path {
            assert!(capture.motion(dx, dy));
        }
        assert_eq!(ready.try_iter().count(), 1);
        for (dx, dy) in path {
            assert_eq!(events.next(), Some(Event::Motion { dx, dy }));
        }
        assert!(capture.motion(1, 0));
        assert_eq!(ready.try_recv(), Ok(()));
    }

    #[test]
    fn handoff_discards_pending_buttons_motion_and_scroll() {
        let (mut capture, mut events) = channel();
        capture.route.switch(true);
        capture.motion(1, 1);
        capture.key(codes::BACK, true);
        capture.motion(2, 2);
        capture.scroll(0, 120);
        assert_eq!(events.next(), Some(Event::Motion { dx: 1, dy: 1 }));
        capture.route.switch(true);
        assert!(capture.key(codes::BACK, false));
        assert!(capture.motion(3, 3));
        assert_eq!(events.next(), Some(Event::Motion { dx: 3, dy: 3 }));
        capture.motion(4, 4);
        capture.key(codes::HOME, true);
        assert!(!capture.motion(5, 5));
        assert_eq!(events.next(), Some(Event::Home));
        assert!(events.next().is_none());
    }

    #[test]
    fn held_modifiers_keep_their_original_owner() {
        let (mut capture, mut events) = channel();
        assert!(!capture.key(42, true));
        capture.route.switch(true);
        assert!(!capture.key(42, false));
        assert!(capture.key(29, true));
        assert!(matches!(
            events.next(),
            Some(Event::Key {
                code: 29,
                down: true
            })
        ));
        capture.route.switch(true);
        assert!(capture.key(29, true));
        assert!(capture.key(29, false));
        assert!(events.next().is_none());
        assert!(capture.key(30, true));
        assert!(capture.key(30, false));
        assert!(matches!(
            events.next(),
            Some(Event::Key {
                code: 30,
                down: true
            })
        ));
        assert!(matches!(
            events.next(),
            Some(Event::Key {
                code: 30,
                down: false
            })
        ));
    }

    #[test]
    fn emergency_return_discards_stale_input_before_app_poll() {
        let (mut capture, mut events) = channel();
        capture.route.switch(true);
        assert!(capture.key(30, true));
        assert!(capture.key(codes::HOME, true));
        assert!(capture.key(codes::HOME, true));
        assert!(capture.key(30, false));
        assert!(!capture.key(31, true));
        assert!(matches!(events.next(), Some(Event::Home)));
        assert!(events.next().is_none());
    }

    #[test]
    fn overflow_disarms_without_blocking() {
        let (mut capture, mut events) = channel();
        capture.route.switch(true);
        for _ in 0..=QUEUE_SIZE {
            capture.key(30, true);
        }
        assert!(!capture.key(31, true));
        assert!(matches!(events.next(), Some(Event::Error(_))));
        assert!(events.next().is_none());
    }
}
