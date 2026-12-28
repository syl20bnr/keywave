//! Hyprland/Wayland. Only grab physical devices while the user is sending.
//! The worker owns every grab, so process or worker exit always releases them.

use std::{
    collections::BTreeSet,
    io::{self, Read, Write},
    net::Shutdown,
    os::{fd::AsRawFd, unix::net::UnixStream},
    path::{Path, PathBuf},
    sync::{atomic::Ordering::SeqCst, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use evdev::{
    AttributeSet, Device, EventType, InputEvent, KeyCode, RelativeAxisCode as Axis,
    SynchronizationCode, uinput::VirtualDevice,
};

use super::{Capture, Event, Options, codes};

const KEYBOARD: &str = "Keywave virtual keyboard";
const MOUSE: &str = "Keywave virtual mouse";
const RESCAN: Duration = Duration::from_secs(2);
const DETENT: i32 = 120;
// Commands for the worker.
const STAY: u8 = 0;
const SEND: u8 = 1;
const PICK: u8 = 2;
const PICKED: u8 = 3;

pub const NEEDS_KEYBOARD: &str = "Connect a keyboard for shortcuts and grant read access to its event-kbd device under /dev/input/by-id/.";

pub const NEEDS_MOUSE: &str = "Connect a relative mouse and grant read access to its event-mouse device under /dev/input/by-id/.";

// Resolve the links again on every scan. Event numbers can change on
// reconnect and an unrelated device may inherit the old number.
fn ignored_nodes(directory: &Path, ignored: &BTreeSet<String>) -> BTreeSet<PathBuf> {
    if ignored.is_empty() {
        return BTreeSet::new();
    }
    std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let id = entry.file_name().into_string().ok()?;
            if !ignored.contains(&id) {
                return None;
            }
            entry.path().canonicalize().ok()
        })
        .collect()
}

fn inputs(options: &Options) -> impl Iterator<Item = (PathBuf, Device)> + use<> {
    let ignored = ignored_nodes(Path::new("/dev/input/by-id"), &options.ignored_inputs);
    std::fs::read_dir("/dev/input")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(move |entry| {
            let path = entry.path();
            entry
                .file_name()
                .to_str()?
                .strip_prefix("event")?
                .parse::<u32>()
                .ok()?;
            if ignored.contains(&path) {
                return None;
            }
            let device = Device::open(&path).ok()?;
            Some((path, device))
        })
}

/// Check the same device permissions used by the input worker, without
/// creating virtual devices, grabbing physical ones or reading input.
pub fn diagnostics(options: &Options) -> Vec<String> {
    let mut issues = Vec::new();
    if let Err(error) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/uinput")
    {
        issues.push(if error.kind() == io::ErrorKind::NotFound {
            "Load the uinput kernel module with sudo modprobe uinput.".into()
        } else {
            "Grant your user read/write access to /dev/uinput with a device ACL or udev rule."
                .into()
        });
    }
    let mut found_keyboard = false;
    let mut found_mouse = false;
    let mut combined = None;
    for (_, device) in inputs(options) {
        if matches!(device.name(), Some(KEYBOARD | MOUSE)) {
            continue;
        }
        found_keyboard |= keyboard(&device);
        found_mouse |= mouse(&device);
        if let Err(issue) = should_grab(&device, options) {
            combined = Some(issue);
        }
    }
    issues.extend(combined);
    if !found_keyboard {
        issues.push(NEEDS_KEYBOARD.into());
    }
    if options.mouse && !found_mouse {
        issues.push(NEEDS_MOUSE.into());
    }
    issues
}

// Separate devices let the compositor classify the pointer independently and
// move it across the whole desktop using the normal relative mouse path.
fn virtual_devices() -> io::Result<(VirtualDevice, VirtualDevice)> {
    let mut keys = AttributeSet::<KeyCode>::new();
    let mut buttons = AttributeSet::<KeyCode>::new();
    for code in (1..=codes::MAX).filter(|&c| codes::known(c)) {
        if codes::button(code) {
            buttons.insert(KeyCode(code));
        } else {
            keys.insert(KeyCode(code));
        }
    }
    let axes = AttributeSet::from_iter([
        Axis::REL_X,
        Axis::REL_Y,
        Axis::REL_HWHEEL,
        Axis::REL_WHEEL,
        Axis::REL_HWHEEL_HI_RES,
        Axis::REL_WHEEL_HI_RES,
    ]);
    let keyboard = VirtualDevice::builder()?
        .name(KEYBOARD)
        .with_keys(&keys)?
        .build()?;
    let mouse = VirtualDevice::builder()?
        .name(MOUSE)
        .with_keys(&buttons)?
        .with_relative_axes(&axes)?
        .build()?;
    Ok((keyboard, mouse))
}

fn relative(axis: Axis, value: i32) -> InputEvent {
    InputEvent::new(EventType::RELATIVE.0, axis.0, value)
}

// Linux reports both high-resolution units and whole detents for older clients.
fn detents(remainder: &mut i32, delta: i32) -> i32 {
    let total = i64::from(*remainder) + i64::from(delta);
    *remainder = (total % i64::from(DETENT)) as i32;
    (total / i64::from(DETENT)) as i32
}

/// The compositor keeps the layout to itself.
pub fn character(_: u16) -> Option<char> {
    None
}

pub struct Platform {
    control: UnixStream,
    replies: mpsc::Receiver<Result<(), String>>,
    worker: Option<JoinHandle<()>>,
    keyboard: VirtualDevice,
    mouse: VirtualDevice,
    wheel_remainder: (i32, i32),
}

impl Platform {
    pub fn start(capture: Capture) -> Result<Self, String> {
        let (keyboard, mouse) = virtual_devices()
            .map_err(|e| format!("Check read/write access to /dev/uinput. {e}"))?;
        let (control, commands) = UnixStream::pair().map_err(|e| e.to_string())?;
        let (tx, replies) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("input".into())
            .spawn(move || {
                let mut seat = Seat {
                    capture,
                    devices: vec![],
                    pending: Pending::default(),
                    picking: false,
                };
                seat.run(commands, tx);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            control,
            replies,
            worker: Some(worker),
            keyboard,
            mouse,
            wheel_remainder: (0, 0),
        })
    }

    pub fn set_remote(&mut self, enabled: bool) -> Result<(), String> {
        // Never complete a previous sender's partial wheel step.
        self.wheel_remainder = (0, 0);
        self.command(if enabled { SEND } else { STAY })
    }

    pub fn set_picking(&mut self, picking: bool) -> Result<(), String> {
        self.command(if picking { PICK } else { PICKED })
    }

    fn command(&mut self, command: u8) -> Result<(), String> {
        self.control
            .write_all(&[command])
            .map_err(|e| e.to_string())?;
        self.replies.recv().map_err(|e| e.to_string())?
    }

    pub fn inject(&mut self, code: u16, down: bool, held: &BTreeSet<u16>) -> Result<(), String> {
        let device = if codes::button(code) {
            &mut self.mouse
        } else {
            &mut self.keyboard
        };
        let value = if !codes::button(code) && down && held.contains(&code) {
            2
        } else {
            i32::from(down)
        };
        device
            .emit(&[InputEvent::new(EventType::KEY.0, code, value)])
            .map_err(|e| e.to_string())
    }

    pub fn motion(&mut self, dx: i32, dy: i32, _held: &BTreeSet<u16>) -> Result<(), String> {
        self.mouse
            .emit(&[relative(Axis::REL_X, dx), relative(Axis::REL_Y, dy)])
            .map_err(|e| e.to_string())
    }

    pub fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), String> {
        let (mut x, mut y) = self.wheel_remainder;
        self.mouse
            .emit(&[
                relative(Axis::REL_HWHEEL_HI_RES, dx),
                relative(Axis::REL_HWHEEL, detents(&mut x, dx)),
                relative(Axis::REL_WHEEL_HI_RES, dy),
                relative(Axis::REL_WHEEL, detents(&mut y, dy)),
            ])
            .map_err(|e| e.to_string())?;
        self.wheel_remainder = (x, y);
        Ok(())
    }
}

impl Drop for Platform {
    fn drop(&mut self) {
        let _ = self.control.shutdown(Shutdown::Both);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn keyboard(device: &Device) -> bool {
    device.supported_keys().is_some_and(|keys| {
        [
            KeyCode::KEY_A,
            KeyCode::KEY_Z,
            KeyCode::KEY_SPACE,
            KeyCode::KEY_ENTER,
        ]
        .iter()
        .all(|&k| keys.contains(k))
    })
}

fn mouse(device: &Device) -> bool {
    device
        .supported_keys()
        .is_some_and(|keys| keys.contains(KeyCode::BTN_LEFT))
        && device
            .supported_relative_axes()
            .is_some_and(|axes| axes.contains(Axis::REL_X) && axes.contains(Axis::REL_Y))
}

/// Many keyboards report their media keys through a device of their own.
fn media(device: &Device) -> bool {
    !keyboard(device)
        && !mouse(device)
        && device.supported_keys().is_some_and(|keys| {
            keys.iter()
                .any(|key| codes::MEDIA.contains(&physical_code(key)))
        })
}

fn should_grab(device: &Device, options: &Options) -> Result<bool, String> {
    match (keyboard(device), mouse(device)) {
        // EVIOCGRAB operates on a whole evdev node. Never silently swallow
        // the other device's local input on a shared node.
        (true, true) if options.keyboard != options.mouse => {
            Err("Combined input device. Enable both keyboard and mouse sharing.".into())
        }
        (true, _) => Ok(options.keyboard),
        (_, true) => Ok(options.mouse),
        _ => Ok(options.keyboard && media(device)),
    }
}

fn physical_code(key: KeyCode) -> u16 {
    match key {
        KeyCode::BTN_BACK => codes::BACK,
        KeyCode::BTN_FORWARD => codes::FORWARD,
        // Headsets and remotes.
        KeyCode::KEY_PLAYCD | KeyCode::KEY_PAUSECD | KeyCode::KEY_PLAY => codes::PLAY_PAUSE,
        KeyCode::KEY_STOPCD => codes::STOP,
        _ => key.0,
    }
}

#[derive(Default)]
struct MouseReport {
    dx: i32,
    dy: i32,
    horizontal: i32,
    vertical: i32,
    horizontal_hi_res: Option<i32>,
    vertical_hi_res: Option<i32>,
}

impl MouseReport {
    fn add(&mut self, axis: Axis, value: i32) {
        let sum = match axis {
            Axis::REL_X => &mut self.dx,
            Axis::REL_Y => &mut self.dy,
            Axis::REL_HWHEEL => &mut self.horizontal,
            Axis::REL_WHEEL => &mut self.vertical,
            Axis::REL_HWHEEL_HI_RES => self.horizontal_hi_res.get_or_insert(0),
            Axis::REL_WHEEL_HI_RES => self.vertical_hi_res.get_or_insert(0),
            _ => return,
        };
        *sum = sum.saturating_add(value);
    }

    fn flush(&mut self, capture: &mut Capture) {
        if self.dx != 0 || self.dy != 0 {
            capture.motion(self.dx, self.dy);
        }
        // One physical wheel tick can produce both formats in the same report.
        let x = self
            .horizontal_hi_res
            .unwrap_or_else(|| self.horizontal.saturating_mul(DETENT));
        let y = self
            .vertical_hi_res
            .unwrap_or_else(|| self.vertical.saturating_mul(DETENT));
        if x != 0 || y != 0 {
            capture.scroll(x, y);
        }
        *self = Self::default();
    }
}

/// Shortcuts pressed on this computer. Both edges of their keys must reach the
/// compositor before EVIOCGRAB. Otherwise a held key would repeat indefinitely.
#[derive(Default)]
struct Pending(Vec<PendingShortcut>);

struct PendingShortcut {
    code: u16,
    event: Event,
    released: bool,
}

impl Pending {
    /// Whether the key belongs to a shortcut that waits for its release.
    fn take(&mut self, capture: &mut Capture, code: u16, value: i32) -> bool {
        if let Some(held) = (self.0.iter_mut()).find(|held| held.code == code && !held.released) {
            held.released = value == 0;
            return true;
        }
        if value != 1 || capture.route.recording.load(SeqCst) {
            return false;
        }
        match capture.options.shortcut(code, capture.held) {
            Some(event) if event != Event::Home => {
                self.0.push(PendingShortcut {
                    code,
                    event,
                    released: false,
                });
                true
            }
            _ => false,
        }
    }

    /// Run the released ones, once no modifier is held either.
    fn run(&mut self, capture: &Capture) {
        if capture.held.is_empty() {
            for ready in self.0.extract_if(.., |held| held.released) {
                capture.run(ready.event);
            }
        }
    }
}

// Device::fetch_events yields complete reports. Keep each X/Y pair together
// and deliver motion before a later button transition in the same report.
fn process_events(
    capture: &mut Capture,
    pending: &mut Pending,
    events: impl Iterator<Item = InputEvent>,
) {
    let mut report = MouseReport::default();
    for event in events {
        match event.event_type() {
            EventType::RELATIVE => report.add(Axis(event.code()), event.value()),
            EventType::SYNCHRONIZATION if event.code() == SynchronizationCode::SYN_REPORT.0 => {
                report.flush(capture);
            }
            EventType::KEY => {
                report.flush(capture);
                let code = physical_code(KeyCode(event.code()));
                let down = event.value() != 0;
                let local = capture.route.generation.load(SeqCst) & 1 == 0;
                if !local || !pending.take(capture, code, event.value()) {
                    capture.key(code, down);
                }
                pending.run(capture);
            }
            _ => {}
        }
    }
}

struct Seat {
    capture: Capture,
    devices: Vec<(PathBuf, Device)>,
    pending: Pending,
    /// The keyboards are grabbed for a list on screen.
    picking: bool,
}

impl Seat {
    fn remote(&self) -> bool {
        self.capture.route.generation.load(SeqCst) & 1 == 1
    }

    fn scan(&mut self) {
        for (path, mut device) in inputs(&self.capture.options) {
            if self.devices.iter().any(|(known, _)| known == &path)
                || matches!(device.name(), Some(KEYBOARD | MOUSE))
                || !(keyboard(&device)
                    || (self.capture.options.mouse && mouse(&device))
                    || (self.capture.options.keyboard && media(&device)))
                || device.set_nonblocking(true).is_err()
            {
                continue;
            }
            if media(&device) {
                // Connecting a headset must not end a session.
                if self.remote() {
                    let _ = device.grab();
                }
            } else if self.remote() {
                self.capture.interrupt();
                self.ungrab();
            }
            self.devices.push((path, device));
        }
    }

    fn ungrab(&mut self) {
        // Closing the fd also releases a grab if the device is disappearing.
        self.devices
            .retain_mut(|(_, device)| device.ungrab().is_ok());
        self.pending.0.clear();
        self.picking = false;
    }

    /// Hold the keyboards while a list is on screen, or its keys would also
    /// reach the application in front.
    fn pick(&mut self) -> Result<(), String> {
        if self.remote() {
            return Ok(());
        }
        self.picking = true;
        for (_, device) in &mut self.devices {
            if !keyboard(device) {
                continue;
            }
            let held = device.get_key_state().map_err(|e| e.to_string())?;
            if held.iter().any(|key| codes::known(physical_code(key))) {
                return Err("Release held keys and try again.".into());
            }
            device
                .grab()
                .map_err(|e| format!("Could not grab a keyboard or mouse. {e}"))?;
        }
        Ok(())
    }

    fn switch(&mut self, enabled: bool) -> Result<(), String> {
        if !enabled {
            self.capture.route.switch(false);
            self.ungrab();
            return Ok(());
        }
        if !self.remote() {
            self.scan();
            if !self.devices.iter().any(|(_, device)| keyboard(device)) {
                return Err(
                    "No keyboard available. Check read access to /dev/input/event*.".into(),
                );
            }
            if !self.capture.options.keyboard
                && !self.devices.iter().any(|(_, device)| mouse(device))
            {
                return Err("No mouse available. Check read access to /dev/input/event*.".into());
            }
            for (_, device) in &mut self.devices {
                if !should_grab(device, &self.capture.options)? {
                    continue;
                }
                let grabbed = device.grab();
                if !media(device) {
                    grabbed.map_err(|e| format!("Could not grab a keyboard or mouse. {e}"))?;
                }
            }
            // Drain locally, with grabs already held. A concurrent Home or
            // device removal cancels the handoff.
            let before = self.capture.route.generation.load(SeqCst);
            self.read_input();
            if self.capture.route.generation.load(SeqCst) != before {
                return Err("Switch cancelled. Returned home.".into());
            }
            for (_, device) in &self.devices {
                if !device.is_grabbed() {
                    continue;
                }
                let held = device.get_key_state().map_err(|e| e.to_string())?;
                if held.iter().any(|key| codes::known(physical_code(key))) {
                    return Err("Release held keys and mouse buttons before switching.".into());
                }
            }
        }
        self.capture.route.switch(true);
        Ok(())
    }

    fn read_input(&mut self) {
        let mut removed = false;
        let capture = &mut self.capture;
        let pending = &mut self.pending;
        self.devices.retain_mut(|(_, device)| {
            let media = media(device);
            loop {
                let events = match device.fetch_events() {
                    Ok(events) => events,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(_) if media => {
                        // Let go of its keys and keep the session.
                        for code in codes::MEDIA {
                            if capture.pressed[usize::from(code)].is_some() {
                                capture.key(code, false);
                            }
                        }
                        return false;
                    }
                    Err(_) => {
                        removed = true;
                        return false;
                    }
                };
                process_events(capture, pending, events);
            }
            true
        });
        if removed {
            self.pending.0.clear();
            self.capture.interrupt();
        }
    }

    fn run(&mut self, mut commands: UnixStream, replies: mpsc::Sender<Result<(), String>>) {
        self.scan();
        let mut rescan = Instant::now() + RESCAN;
        loop {
            let mut fds = vec![poll_fd(&commands)];
            fds.extend(self.devices.iter().map(|(_, device)| poll_fd(device)));
            let timeout = rescan.saturating_duration_since(Instant::now()).as_millis() as i32;
            // SAFETY: all descriptors are borrowed from live objects owned by
            // this thread. poll writes revents only within the supplied array.
            let result = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout) };
            if result < 0 {
                if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return;
            }
            if fds[1..].iter().any(|fd| fd.revents != 0) {
                let sending = self.remote();
                self.read_input();
                if sending && !self.remote() {
                    self.ungrab();
                }
            }
            if fds[0].revents != 0 {
                let mut command = [0];
                if commands.read_exact(&mut command).is_err() {
                    return;
                }
                let result = match command[0] {
                    PICK => self.pick(),
                    PICKED => {
                        if self.picking && !self.remote() {
                            self.ungrab();
                        }
                        self.picking = false;
                        Ok(())
                    }
                    command => self.switch(command == SEND),
                };
                if result.is_err() {
                    self.capture.route.switch(false);
                    self.ungrab();
                }
                if replies.send(result).is_err() {
                    return;
                }
            }
            if Instant::now() >= rescan {
                self.scan();
                rescan = Instant::now() + RESCAN;
            }
        }
    }
}

fn poll_fd(device: &impl AsRawFd) -> libc::pollfd {
    libc::pollfd {
        fd: device.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, channel};

    #[test]
    fn ignoring_one_interface_follows_its_link_after_reconnection() -> io::Result<()> {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir()?;
        let links = root.path().join("by-id");
        std::fs::create_dir(&links)?;
        let keyboard = "usb-board-event-kbd";
        let mouse = "usb-board-if01-event-mouse";
        let ignored = BTreeSet::from([keyboard.to_owned()]);
        let event = |number| root.path().join(format!("event{number}"));
        std::fs::write(event(2), [])?;
        symlink(event(2), links.join(mouse))?;
        for number in [3, 9] {
            std::fs::write(event(number), [])?;
            symlink(event(number), links.join(keyboard))?;
            assert_eq!(
                ignored_nodes(&links, &ignored),
                BTreeSet::from([event(number)])
            );
            std::fs::remove_file(links.join(keyboard))?;
            assert!(ignored_nodes(&links, &ignored).is_empty());
        }
        Ok(())
    }

    fn sync() -> InputEvent {
        InputEvent::new(
            EventType::SYNCHRONIZATION.0,
            SynchronizationCode::SYN_REPORT.0,
            0,
        )
    }

    #[test]
    fn relative_reports_preserve_button_order_and_both_scroll_resolutions() {
        let (mut capture, mut events) = channel();
        let input = [
            relative(Axis::REL_X, -5),
            relative(Axis::REL_Y, 9),
            InputEvent::new(EventType::KEY.0, KeyCode::BTN_LEFT.0, 1),
            sync(),
            relative(Axis::REL_X, 2),
            sync(),
            InputEvent::new(EventType::KEY.0, KeyCode::BTN_LEFT.0, 0),
            relative(Axis::REL_WHEEL, -1),
            relative(Axis::REL_WHEEL_HI_RES, -30),
            relative(Axis::REL_HWHEEL, 2),
            sync(),
        ];
        let mut pending = Pending::default();
        process_events(&mut capture, &mut pending, input.into_iter());
        assert!(events.next().is_none());
        capture.route.switch(true);
        process_events(&mut capture, &mut pending, input.into_iter());
        assert!(matches!(
            events.next(),
            Some(Event::Motion { dx: -5, dy: 9 })
        ));
        assert!(matches!(
            events.next(),
            Some(Event::Key {
                code: codes::LEFT,
                down: true
            })
        ));
        assert!(matches!(
            events.next(),
            Some(Event::Motion { dx: 2, dy: 0 })
        ));
        assert!(matches!(
            events.next(),
            Some(Event::Key {
                code: codes::LEFT,
                down: false
            })
        ));
        assert!(matches!(
            events.next(),
            Some(Event::Scroll { dx: 240, dy: -30 })
        ));
        assert!(events.next().is_none());
    }

    #[test]
    fn local_switch_shortcuts_wait_for_their_own_release() {
        let (mut capture, mut events) = crate::channel_with(Options {
            next: crate::Shortcut::function(11).unwrap(),
            direct: vec![crate::Shortcut::function(12).unwrap()],
            ..Options::default()
        });
        let mut pending = Pending::default();
        let key = |code: KeyCode, value| InputEvent::new(EventType::KEY.0, code.0, value);
        let input = [
            key(KeyCode::KEY_F8, 1),
            key(KeyCode::KEY_F8, 0),
            key(KeyCode::KEY_F11, 1),
            key(KeyCode::KEY_F11, 2),
            key(KeyCode::KEY_F12, 1),
        ];
        process_events(&mut capture, &mut pending, input.into_iter());
        assert_eq!(events.next(), None);
        let input = [key(KeyCode::KEY_F12, 0), key(KeyCode::KEY_F11, 0)];
        process_events(&mut capture, &mut pending, input.into_iter());
        assert_eq!(
            events.next(),
            Some(Event::Direct(crate::Shortcut::function(12).unwrap()))
        );
        assert_eq!(events.next(), Some(Event::Next));
        assert_eq!(events.next(), None);
    }

    #[test]
    fn combinations_wait_until_their_modifier_is_up_too() {
        let mut shift = crate::Modifiers::default();
        shift.key(42, true);
        let (mut capture, mut events) = crate::channel_with(Options {
            next: crate::Shortcut::new(37, shift).unwrap(),
            ..Options::default()
        });
        let mut pending = Pending::default();
        let mut key = |code: KeyCode, value| {
            let event = InputEvent::new(EventType::KEY.0, code.0, value);
            process_events(&mut capture, &mut pending, std::iter::once(event));
            events.next()
        };
        assert_eq!(key(KeyCode::KEY_LEFTSHIFT, 1), None);
        assert_eq!(key(KeyCode::KEY_K, 1), None);
        assert_eq!(key(KeyCode::KEY_K, 0), None);
        assert_eq!(key(KeyCode::KEY_LEFTSHIFT, 0), Some(Event::Next));
        assert_eq!(key(KeyCode::KEY_K, 1), None);
        assert_eq!(key(KeyCode::KEY_K, 0), None);
    }

    #[test]
    fn fractional_detents_accumulate_and_cancel_on_reversal() {
        let mut remainder = 0;
        assert_eq!(detents(&mut remainder, 80), 0);
        assert_eq!(detents(&mut remainder, 60), 1);
        assert_eq!(detents(&mut remainder, -120), 0);
        assert_eq!(detents(&mut remainder, -20), -1);
        assert_eq!(remainder, 0);
    }
}
