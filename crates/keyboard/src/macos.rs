use std::{
    collections::BTreeSet,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use core_foundation::runloop::{CFRunLoop, CFRunLoopRunResult, kCFRunLoopDefaultMode};
use core_graphics::{
    display::{CGDisplay, CGPoint, CGRect},
    event::{
        CGEvent, CGEventFlags as Flags, CGEventTap, CGEventTapLocation, CGEventTapOptions,
        CGEventTapPlacement, CGEventType as Kind, CGMouseButton, CallbackResult, EventField,
        ScrollEventUnit,
    },
    event_source::{CGEventSource, CGEventSourceStateID},
};
use objc2::{
    rc::Retained,
    runtime::{NSObjectProtocol, ProtocolObject},
};
use objc2_app_kit::NSEvent;
use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

use super::{
    Capture,
    caps_lock::CapsLock,
    codes::{
        self,
        macos::{decode, encode},
    },
    media,
};

pub use crate::layout::character;

const MARKER: i64 = 0x4b657977617665; // Keywave
pub const PERMISSIONS: &str =
    "Allow Accessibility and Input Monitoring in Privacy & Security, then restart the app.";
// 120 wire units per wheel detent, or 40 points of continuous scrolling.
const UNITS_PER_POINT: i32 = 3;

pub const ACCESSIBILITY: &str = "Accessibility";
pub const INPUT_MONITORING: &str = "Input Monitoring";

/// Read the two independent privacy grants without prompting the user.
pub fn diagnostics(_: &super::Options) -> Vec<String> {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightListenEventAccess() -> bool;
        fn CGPreflightPostEventAccess() -> bool;
    }
    let mut issues = Vec::new();
    // SAFETY: Both are parameterless Core Graphics queries available on
    // every supported macOS version.
    for (allowed, permission) in unsafe {
        [
            (CGPreflightListenEventAccess(), INPUT_MONITORING),
            (CGPreflightPostEventAccess(), ACCESSIBILITY),
        ]
    } {
        if !allowed {
            issues.push(permission.into());
        }
    }
    issues
}

const ACCESS_INTERVAL: Duration = Duration::from_secs(1);

/// Report once if `denied` ever names a permission that was there at first.
/// Ends when the other side of `alive` is dropped.
///
/// macOS does not turn off the taps of an application that loses its access,
/// such as after an update signed by another certificate. It asks them about
/// every click and key, then refuses to deliver the answer. Until the taps are
/// gone, no keyboard or trackpad works on this Mac.
fn watch_access(
    alive: &mpsc::Receiver<()>,
    interval: Duration,
    initially: &[String],
    denied: impl Fn() -> Vec<String>,
    lost: impl FnOnce(),
) {
    while alive.recv_timeout(interval) == Err(mpsc::RecvTimeoutError::Timeout) {
        if denied().iter().any(|issue| !initially.contains(issue)) {
            return lost();
        }
    }
}

fn cursor() -> Result<CGPoint, String> {
    CGEventSource::new(CGEventSourceStateID::CombinedSessionState)
        .and_then(CGEvent::new)
        .map(|event| event.location())
        .map_err(|_| PERMISSIONS.into())
}

// Dropping a session event stops applications from seeing it, but the
// hardware cursor can move independently of the event stream.
#[derive(Default)]
struct CursorLock(Mutex<Option<CGPoint>>);

impl CursorLock {
    fn engage(&self) -> Result<(), String> {
        let mut anchor = self.0.lock().unwrap();
        if anchor.is_none() {
            *anchor = Some(cursor()?);
            let _ = CGDisplay::associate_mouse_and_mouse_cursor_position(false);
        }
        Ok(())
    }

    fn hold(&self, position: CGPoint) {
        // WindowServer may restore the association when another app takes
        // focus. Warping back generates no extra mouse events.
        if let Ok(anchor) = self.0.try_lock()
            && let Some(point) = *anchor
            && (position.x != point.x || position.y != point.y)
        {
            let _ = CGDisplay::warp_mouse_cursor_position(point);
        }
    }

    fn release(&self) {
        if self.0.lock().unwrap().take().is_some() {
            let _ = CGDisplay::associate_mouse_and_mouse_cursor_position(true);
        }
    }
}

fn modifier(code: u16) -> Flags {
    match code {
        42 | 54 => Flags::CGEventFlagShift,
        29 | 97 => Flags::CGEventFlagControl,
        56 | 100 => Flags::CGEventFlagAlternate,
        125 | 126 => Flags::CGEventFlagCommand,
        _ => Flags::empty(),
    }
}

// Physical keyboards also report which side is held (NX_DEVICE*KEYMASK in
// IOLLEvent.h). Some applications ignore modifiers without these bits.
fn sided_modifier(code: u16) -> Flags {
    let side = match code {
        29 => 0x1,
        42 => 0x2,
        54 => 0x4,
        125 => 0x8,
        126 => 0x10,
        56 => 0x20,
        100 => 0x40,
        97 => 0x2000,
        _ => 0,
    };
    modifier(code) | Flags::from_bits_retain(side)
}

/// Modifier state once `code` goes down or up while `held` is still held.
fn flags_after(code: u16, down: bool, held: &BTreeSet<u16>) -> Flags {
    held.iter()
        .copied()
        .filter(|&other| other != code)
        .chain(down.then_some(code))
        .fold(Flags::empty(), |flags, key| flags | sided_modifier(key))
}

fn consume(capture: &mut Capture, lock: &CursorLock, kind: Kind, event: &CGEvent) -> bool {
    if event.get_integer_value_field(EventField::EVENT_SOURCE_USER_DATA) == MARKER
        || event.get_integer_value_field(EventField::EVENT_SOURCE_STATE_ID)
            != CGEventSourceStateID::HIDSystemState as i64
    {
        return false;
    }
    if matches!(kind, Kind::KeyDown | Kind::KeyUp | Kind::FlagsChanged) {
        return consume_key(capture, kind, event);
    }
    consume_mouse(
        capture,
        kind,
        |key| event.get_integer_value_field(key) as i32,
        || lock.hold(event.location()),
    )
}

fn consume_mouse(
    capture: &mut Capture,
    kind: Kind,
    field: impl Fn(u32) -> i32,
    hold: impl FnOnce(),
) -> bool {
    match kind {
        Kind::MouseMoved
        | Kind::LeftMouseDragged
        | Kind::RightMouseDragged
        | Kind::OtherMouseDragged => {
            if !capture.motion(
                field(EventField::MOUSE_EVENT_DELTA_X),
                field(EventField::MOUSE_EVENT_DELTA_Y),
            ) {
                return false;
            }
            hold();
            true
        }
        Kind::LeftMouseDown | Kind::LeftMouseUp => {
            capture.key(codes::LEFT, matches!(kind, Kind::LeftMouseDown))
        }
        Kind::RightMouseDown | Kind::RightMouseUp => {
            capture.key(codes::RIGHT, matches!(kind, Kind::RightMouseDown))
        }
        Kind::OtherMouseDown | Kind::OtherMouseUp => {
            let code = match field(EventField::MOUSE_EVENT_BUTTON_NUMBER) {
                2 => codes::MIDDLE,
                3 => codes::BACK,
                4 => codes::FORWARD,
                _ => {
                    return capture.options.mouse && capture.route.generation.load(SeqCst) & 1 != 0;
                }
            };
            capture.key(code, matches!(kind, Kind::OtherMouseDown))
        }
        Kind::ScrollWheel => {
            let (x, y, scale) = if field(EventField::SCROLL_WHEEL_EVENT_IS_CONTINUOUS) != 0 {
                (
                    EventField::SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS_2,
                    EventField::SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS_1,
                    UNITS_PER_POINT,
                )
            } else {
                (
                    EventField::SCROLL_WHEEL_EVENT_DELTA_AXIS_2,
                    EventField::SCROLL_WHEEL_EVENT_DELTA_AXIS_1,
                    120,
                )
            };
            // Quartz's horizontal axis is positive to the left.
            capture.scroll(
                field(x).saturating_mul(-scale),
                field(y).saturating_mul(scale),
            )
        }
        _ => false,
    }
}

fn consume_key(capture: &mut Capture, kind: Kind, event: &CGEvent) -> bool {
    let key = event.get_integer_value_field(EventField::KEYBOARD_EVENT_KEYCODE);
    let Some(code) = u16::try_from(key).ok().and_then(encode) else {
        return false;
    };
    if matches!(kind, Kind::KeyDown) {
        let flags = event.get_flags();
        capture.refresh_modifiers(|code| flags.contains(modifier(code)));
    }
    let down = match kind {
        Kind::KeyDown => true,
        Kind::KeyUp => false,
        // Caps Lock reports latch transitions, not down/up pairs.
        Kind::FlagsChanged if code == codes::CAPS_LOCK => {
            capture.key(code, true);
            return capture.key(code, false);
        }
        Kind::FlagsChanged => {
            let mask = modifier(code);
            if mask.is_empty() {
                return false;
            }
            // Both Shift keys can be held at once. The aggregate flag
            // stays set after the first one is released.
            event.get_flags().contains(mask) && capture.pressed[usize::from(code)].is_none()
        }
        _ => return false,
    };
    capture.key(code, down)
}

// App Nap throttles and delays a menu bar app that has no window. While this
// lives, the pointer keeps moving on time. The Mac and its display can sleep.
struct Awake(Retained<ProtocolObject<dyn NSObjectProtocol>>);

impl Awake {
    fn new() -> Self {
        Self(
            NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                NSActivityOptions::UserInitiatedAllowingIdleSystemSleep
                    | NSActivityOptions::LatencyCritical,
                &NSString::from_str("Receiving keyboard and mouse input"),
            ),
        )
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        // SAFETY: The token comes from beginActivity and is ended only here.
        unsafe { NSProcessInfo::processInfo().endActivity(&self.0) };
    }
}

// Quartz marks the keypad, arrows, navigation and function keys by position.
// System shortcuts such as Ctrl+Left match only with these flags. Never read
// them from a new event: it can also carry flags of keys posted earlier from its
// source, and one arrow key would then turn every later E into Fn+E.
fn position_flags(code: u16) -> Flags {
    match code {
        103 | 105 | 106 | 108 => Flags::CGEventFlagNumericPad | Flags::CGEventFlagSecondaryFn,
        55 | 71..=83 | 96 | 98 | 117 => Flags::CGEventFlagNumericPad,
        59..=69 | 87 | 88 | 102 | 104 | 107 | 109..=111 | 183..=189 => {
            Flags::CGEventFlagSecondaryFn
        }
        _ => Flags::empty(),
    }
}

struct Click {
    code: u16,
    position: CGPoint,
    when: Instant,
    count: i64,
}

// Quartz takes absolute global points even for drags. Keep the result on the
// union of displays, including those above and to the left of the primary.
fn on_desktop(point: CGPoint, screens: impl Iterator<Item = CGRect>) -> Option<CGPoint> {
    let nearest = |r: CGRect| {
        CGPoint::new(
            point.x.clamp(r.origin.x, r.origin.x + r.size.width - 1.0),
            point.y.clamp(r.origin.y, r.origin.y + r.size.height - 1.0),
        )
    };
    let distance = |p: &CGPoint| (p.x - point.x).powi(2) + (p.y - point.y).powi(2);
    screens
        .filter(|r| r.size.width >= 1.0 && r.size.height >= 1.0)
        .map(nearest)
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
}

pub struct Platform {
    run_loop: CFRunLoop,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    lock: Arc<CursorLock>,
    share_mouse: bool,
    source: CGEventSource,
    flags: Flags,
    posted: Option<(CGPoint, Instant)>,
    click: Option<Click>,
    scroll_remainder: (i32, i32),
    awake: Option<Awake>,
    caps_lock: Option<CapsLock>,
}

impl Platform {
    pub fn start(capture: Capture) -> Result<Self, String> {
        let share_mouse = capture.options.mouse;
        let options = capture.options.clone();
        // Before the tap exists, so that no loss after it goes unnoticed.
        let initially = diagnostics(&options);
        let source = CGEventSource::new(CGEventSourceStateID::Private).map_err(|_| PERMISSIONS)?;
        let lock = Arc::new(CursorLock::default());
        let worker_lock = lock.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let quitting = stop.clone();
        let worker = thread::Builder::new()
            .name("input".into())
            .spawn(move || {
                let capture = Arc::new(Mutex::new(capture));
                let media_capture = capture.clone();
                let lost_capture = capture.clone();
                let tap_lock = worker_lock.clone();
                let disabled = Arc::new(AtomicBool::new(false));
                let interrupted = disabled.clone();
                let tap = CGEventTap::new(
                    CGEventTapLocation::Session,
                    CGEventTapPlacement::HeadInsertEventTap,
                    CGEventTapOptions::Default,
                    vec![
                        Kind::KeyDown,
                        Kind::KeyUp,
                        Kind::FlagsChanged,
                        Kind::MouseMoved,
                        Kind::LeftMouseDragged,
                        Kind::RightMouseDragged,
                        Kind::OtherMouseDragged,
                        Kind::LeftMouseDown,
                        Kind::LeftMouseUp,
                        Kind::RightMouseDown,
                        Kind::RightMouseUp,
                        Kind::OtherMouseDown,
                        Kind::OtherMouseUp,
                        Kind::ScrollWheel,
                    ],
                    move |_, kind, event| {
                        let mut capture = capture.lock().unwrap();
                        if matches!(
                            kind,
                            Kind::TapDisabledByTimeout | Kind::TapDisabledByUserInput
                        ) {
                            capture.interrupt();
                            tap_lock.release();
                            interrupted.store(true, SeqCst);
                            return CallbackResult::Keep;
                        }
                        let remote = capture.route.generation.load(SeqCst) & 1 != 0;
                        let consumed = consume(&mut capture, &tap_lock, kind, event);
                        // Home and queue overflow must release the cursor even
                        // if the application thread is unresponsive.
                        if remote && capture.route.generation.load(SeqCst) & 1 == 0 {
                            tap_lock.release();
                        }
                        if consumed {
                            CallbackResult::Drop
                        } else {
                            CallbackResult::Keep
                        }
                    },
                );
                let Ok(tap) = tap else {
                    let _ = tx.send(Err(PERMISSIONS.to_string()));
                    return;
                };
                let Ok(source) = tap.mach_port().create_runloop_source(0) else {
                    let _ = tx.send(Err("Unable to create the input event source.".into()));
                    return;
                };
                let run_loop = CFRunLoop::get_current();
                // SAFETY: Core Foundation owns this immutable process-wide constant.
                let mode = unsafe { kCFRunLoopDefaultMode };
                run_loop.add_source(&source, mode);
                tap.enable();
                let interrupted = disabled.clone();
                let media = media::Tap::new(MARKER, move |input| match input {
                    media::Input::Disabled => {
                        interrupted.store(true, SeqCst);
                        false
                    }
                    media::Input::Key { code, down } => {
                        media_capture.lock().unwrap().key(code, down)
                    }
                });
                let lost = Arc::new(AtomicBool::new(false));
                let (alive, watched) = mpsc::channel();
                // The check can take several milliseconds, too long for the
                // thread that every click and key waits for.
                let watcher = thread::Builder::new().name("access".into()).spawn({
                    let (lost, run_loop) = (lost.clone(), run_loop.clone());
                    move || {
                        watch_access(
                            &watched,
                            ACCESS_INTERVAL,
                            &initially,
                            || diagnostics(&options),
                            || {
                                lost.store(true, SeqCst);
                                run_loop.stop();
                            },
                        );
                    }
                });
                if let Err(error) = watcher {
                    let _ = tx.send(Err(error.to_string()));
                    return;
                }
                if tx.send(Ok(run_loop.clone())).is_ok() {
                    while !quitting.load(SeqCst) && !lost.load(SeqCst) {
                        let status = CFRunLoop::run_in_mode(mode, Duration::from_secs(1), true);
                        if status == CFRunLoopRunResult::Finished {
                            break;
                        }
                        if disabled.swap(false, SeqCst) {
                            tap.enable();
                            if let Some(media) = &media {
                                media.enable();
                            }
                        }
                    }
                }
                drop(alive);
                worker_lock.release();
                run_loop.remove_source(&source, mode);
                // Give this Mac its input back before anything else.
                drop(media);
                drop(tap);
                if lost.load(SeqCst) {
                    lost_capture.lock().unwrap().fail(PERMISSIONS);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            run_loop: rx.recv().map_err(|e| e.to_string())??,
            stop,
            worker: Some(worker),
            lock,
            share_mouse,
            source,
            flags: Flags::empty(),
            posted: None,
            click: None,
            scroll_remainder: (0, 0),
            awake: None,
            caps_lock: CapsLock::open(),
        })
    }

    pub fn set_remote(&mut self, enabled: bool) -> Result<(), String> {
        self.posted = None;
        self.click = None;
        self.scroll_remainder = (0, 0);
        if enabled && self.share_mouse {
            self.lock.engage()?;
        } else {
            self.lock.release();
        }
        Ok(())
    }

    pub fn set_receiving(&mut self, receiving: bool) {
        if receiving != self.awake.is_some() {
            self.awake = receiving.then(Awake::new);
        }
    }

    fn post(&self, event: CGEvent) {
        self.post_with(event, self.flags);
    }

    fn post_with(&self, event: CGEvent, flags: Flags) {
        event.set_flags(flags);
        event.set_integer_value_field(EventField::EVENT_SOURCE_USER_DATA, MARKER);
        event.post(CGEventTapLocation::HID);
    }

    fn position(&self) -> Result<CGPoint, String> {
        // CGEventPost is asynchronous. A button or drag in the same batch
        // must use the just-posted point, even before WindowServer catches up.
        if let Some((point, when)) = self.posted
            && when.elapsed() < Duration::from_millis(20)
        {
            return Ok(point);
        }
        cursor()
    }

    fn mouse(&self, kind: Kind, point: CGPoint, code: u16) -> Result<CGEvent, String> {
        let button = match code {
            codes::LEFT => CGMouseButton::Left,
            codes::RIGHT => CGMouseButton::Right,
            _ => CGMouseButton::Center,
        };
        let event = CGEvent::new_mouse_event(self.source.clone(), kind, point, button)
            .map_err(|_| PERMISSIONS)?;
        // CGMouseButton names only three buttons. Quartz numbers the next
        // two 3 and 4, in the same order as BTN_SIDE and BTN_EXTRA.
        event.set_integer_value_field(
            EventField::MOUSE_EVENT_BUTTON_NUMBER,
            i64::from(code - codes::LEFT),
        );
        Ok(event)
    }

    fn button(&mut self, code: u16, down: bool) -> Result<(), String> {
        let kind = match (code, down) {
            (codes::LEFT, true) => Kind::LeftMouseDown,
            (codes::LEFT, false) => Kind::LeftMouseUp,
            (codes::RIGHT, true) => Kind::RightMouseDown,
            (codes::RIGHT, false) => Kind::RightMouseUp,
            (_, true) => Kind::OtherMouseDown,
            (_, false) => Kind::OtherMouseUp,
        };
        let position = self.position()?;
        let event = self.mouse(kind, position, code)?;
        if down {
            let count = self
                .click
                .as_ref()
                .filter(|prev| {
                    prev.code == code
                        && prev.when.elapsed().as_secs_f64() <= NSEvent::doubleClickInterval()
                        && (prev.position.x - position.x).abs() <= 4.0
                        && (prev.position.y - position.y).abs() <= 4.0
                })
                .map_or(1, |prev| prev.count + 1);
            self.click = Some(Click {
                code,
                position,
                when: Instant::now(),
                count,
            });
        }
        let count = self
            .click
            .as_ref()
            .filter(|c| c.code == code)
            .map_or(1, |c| c.count);
        event.set_integer_value_field(EventField::MOUSE_EVENT_CLICK_STATE, count);
        self.post(event);
        Ok(())
    }

    pub fn motion(&mut self, dx: i32, dy: i32, held: &BTreeSet<u16>) -> Result<(), String> {
        let start = self.position()?;
        let mut point = CGPoint::new(start.x + f64::from(dx), start.y + f64::from(dy));
        if CGDisplay::display_count_with_point(point).unwrap_or(0) == 0 {
            let displays =
                CGDisplay::active_displays().map_err(|_| "Can't find active displays.")?;
            point = on_desktop(
                point,
                displays.into_iter().map(|id| CGDisplay::new(id).bounds()),
            )
            .ok_or("No active displays.")?;
        }
        let (kind, button) = match held.iter().copied().find(|&c| codes::button(c)) {
            Some(codes::LEFT) => (Kind::LeftMouseDragged, codes::LEFT),
            Some(codes::RIGHT) => (Kind::RightMouseDragged, codes::RIGHT),
            Some(code) => (Kind::OtherMouseDragged, code),
            None => (Kind::MouseMoved, codes::LEFT),
        };
        let event = self.mouse(kind, point, button)?;
        event.set_integer_value_field(EventField::MOUSE_EVENT_DELTA_X, i64::from(dx));
        event.set_integer_value_field(EventField::MOUSE_EVENT_DELTA_Y, i64::from(dy));
        self.post(event);
        self.posted = Some((point, Instant::now()));
        Ok(())
    }

    pub fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), String> {
        let x = dx.saturating_add(self.scroll_remainder.0);
        let y = dy.saturating_add(self.scroll_remainder.1);
        self.scroll_remainder = (x % UNITS_PER_POINT, y % UNITS_PER_POINT);
        let (x, y) = (-(x / UNITS_PER_POINT), y / UNITS_PER_POINT);
        if x != 0 || y != 0 {
            let event =
                CGEvent::new_scroll_event(self.source.clone(), ScrollEventUnit::PIXEL, 2, y, x, 0)
                    .map_err(|_| PERMISSIONS)?;
            event.set_location(self.position()?);
            self.post(event);
        }
        Ok(())
    }

    pub fn inject(&mut self, code: u16, down: bool, held: &BTreeSet<u16>) -> Result<(), String> {
        if codes::button(code) {
            return self.button(code, down);
        }
        // Each press flips the latch once. Its repeats and release do nothing,
        // and neither would a synthetic key press if macOS refuses the change.
        if code == codes::CAPS_LOCK {
            if down && !held.contains(&code) {
                let _ = self.caps_lock.as_ref().map(CapsLock::toggle);
            }
            return Ok(());
        }
        if codes::MEDIA.contains(&code) {
            media::post(code, down, held, self.flags.bits(), MARKER);
            return Ok(());
        }
        let Some(key) = decode(code) else {
            return Ok(());
        };
        let is_modifier = !modifier(code).is_empty();
        // Windows and Linux repeat a held modifier. A Mac keyboard reports only
        // its transitions.
        if is_modifier && down && held.contains(&code) {
            return Ok(());
        }
        let event =
            CGEvent::new_keyboard_event(self.source.clone(), key, down).map_err(|_| PERMISSIONS)?;
        if is_modifier {
            event.set_type(Kind::FlagsChanged);
        }
        self.flags = flags_after(code, down, held);
        // The user can also press Caps Lock on this computer's own keyboard.
        if self.caps_lock.as_ref().and_then(CapsLock::is_on) == Some(true) {
            self.flags |= Flags::CGEventFlagAlphaShift;
        }
        if down && held.contains(&code) {
            event.set_integer_value_field(EventField::KEYBOARD_EVENT_AUTOREPEAT, 1);
        }
        self.post_with(event, self.flags | position_flags(code));
        Ok(())
    }
}

impl Drop for Platform {
    fn drop(&mut self) {
        self.lock.release();
        self.stop.store(true, SeqCst);
        self.run_loop.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, channel};
    use core_graphics::display::CGSize;

    #[test]
    fn global_points_include_displays_left_and_above_and_clip_empty_space() {
        let screens = [
            CGRect::new(&CGPoint::new(0., 0.), &CGSize::new(1920., 1080.)),
            CGRect::new(&CGPoint::new(-1280., -100.), &CGSize::new(1280., 960.)),
            CGRect::new(&CGPoint::new(0., -900.), &CGSize::new(1440., 900.)),
        ];
        let clip = |x, y| {
            let p = on_desktop(CGPoint::new(x, y), screens.into_iter()).unwrap();
            (p.x, p.y)
        };
        assert_eq!(clip(-5., -50.), (-5., -50.));
        assert_eq!(clip(20., -750.), (20., -750.));
        assert_eq!(clip(-1300., 50.), (-1280., 50.));
        assert_eq!(clip(1600., -10.), (1600., 0.));
        assert_eq!(clip(-100., 890.), (-100., 859.));
    }

    #[test]
    fn only_a_permission_lost_while_running_is_reported() {
        let watch = |initially: &[&str], answers: &[&[&str]]| {
            let (alive, watched) = mpsc::channel();
            let alive = std::cell::RefCell::new(Some(alive));
            let answers = std::cell::RefCell::new(answers.iter());
            let mut lost = false;
            let owned = |issues: &[&str]| issues.iter().map(|i| i.to_string()).collect::<Vec<_>>();
            watch_access(
                &watched,
                Duration::from_millis(1),
                &owned(initially),
                || {
                    let mut answers = answers.borrow_mut();
                    let answer = answers.next().unwrap();
                    if answers.len() == 0 {
                        alive.take();
                    }
                    owned(answer)
                },
                || lost = true,
            );
            lost
        };
        assert!(watch(&[], &[&[], &[ACCESSIBILITY]]));
        assert!(watch(
            &[INPUT_MONITORING],
            &[&[INPUT_MONITORING, ACCESSIBILITY]]
        ));
        assert!(!watch(&[], &[&[], &[]]));
        assert!(!watch(&[INPUT_MONITORING], &[&[INPUT_MONITORING], &[]]));
    }

    #[test]
    fn injected_modifiers_name_their_side_and_last_until_both_are_released() {
        const ONE: u16 = 2;
        let shift = Flags::CGEventFlagShift.bits();
        let bits = |code, down, held: &[u16]| {
            flags_after(code, down, &held.iter().copied().collect()).bits()
        };
        assert_eq!(bits(42, true, &[]), shift | 2);
        assert_eq!(bits(54, true, &[42]), shift | 6);
        assert_eq!(bits(ONE, true, &[54]), shift | 4);
        assert_eq!(bits(42, false, &[42, 54]), shift | 4);
        assert_eq!(bits(54, false, &[54]), 0);
    }

    #[test]
    fn keys_have_the_flags_quartz_gives_their_position() {
        let mask = Flags::CGEventFlagNumericPad | Flags::CGEventFlagSecondaryFn;
        for code in 0..=codes::MAX {
            let Some(key) = decode(code) else { continue };
            // A new source has no earlier flags to pass on.
            let source = CGEventSource::new(CGEventSourceStateID::Private).unwrap();
            let event = CGEvent::new_keyboard_event(source, key, true).unwrap();
            assert_eq!(position_flags(code), event.get_flags() & mask, "{code}");
        }
        assert_eq!(position_flags(105), mask); // Left
        assert_eq!(position_flags(18), Flags::empty()); // E
    }

    #[test]
    fn drags_relay_relative_deltas_and_keep_the_source_cursor_in_place() {
        let (mut capture, mut events) = channel();
        let field = |key| match key {
            EventField::MOUSE_EVENT_BUTTON_NUMBER => 4,
            EventField::MOUSE_EVENT_DELTA_X => -5,
            EventField::MOUSE_EVENT_DELTA_Y => 9,
            _ => unreachable!(),
        };
        assert!(!consume_mouse(
            &mut capture,
            Kind::MouseMoved,
            field,
            || unreachable!()
        ));
        capture.route.switch(true);
        let mut held = false;
        assert!(consume_mouse(
            &mut capture,
            Kind::OtherMouseDown,
            field,
            || unreachable!()
        ));
        assert!(consume_mouse(
            &mut capture,
            Kind::OtherMouseDragged,
            field,
            || held = true
        ));
        assert!(held);
        assert!(consume_mouse(
            &mut capture,
            Kind::OtherMouseUp,
            field,
            || unreachable!()
        ));
        assert_eq!(
            events.next(),
            Some(Event::Key {
                code: codes::FORWARD,
                down: true
            })
        );
        assert_eq!(events.next(), Some(Event::Motion { dx: -5, dy: 9 }));
        assert_eq!(
            events.next(),
            Some(Event::Key {
                code: codes::FORWARD,
                down: false
            })
        );
        assert!(events.next().is_none());
    }

    #[test]
    fn wheels_and_continuous_scrolling_share_axes_and_units() {
        let (mut capture, mut events) = channel();
        capture.route.switch(true);
        for continuous in [0, 1] {
            let field = |key| match key {
                EventField::SCROLL_WHEEL_EVENT_IS_CONTINUOUS => continuous,
                EventField::SCROLL_WHEEL_EVENT_DELTA_AXIS_1 => 2,
                EventField::SCROLL_WHEEL_EVENT_DELTA_AXIS_2 => -1,
                EventField::SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS_1 => 80,
                EventField::SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS_2 => -40,
                _ => unreachable!(),
            };
            assert!(consume_mouse(
                &mut capture,
                Kind::ScrollWheel,
                field,
                || unreachable!()
            ));
            assert_eq!(events.next(), Some(Event::Scroll { dx: 120, dy: 240 }));
        }
    }
}
