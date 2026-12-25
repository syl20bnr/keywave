//! Media keys of a Mac. They reach applications as system events and not as
//! key presses, in both directions.

use std::{collections::BTreeSet, ffi::c_void, ptr::NonNull};

use objc2::rc::{Retained, autoreleasepool};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
use objc2_core_foundation::{CFMachPort, CFRetained, CFRunLoop, kCFRunLoopDefaultMode};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventTapLocation, CGEventTapOptions,
    CGEventTapPlacement, CGEventTapProxy, CGEventType,
};
use objc2_foundation::NSPoint;

use super::codes;

const SYSTEM_DEFINED: CGEventType = CGEventType(14); // NX_SYSDEFINED
const AUX_BUTTONS: i16 = 8; // NX_SUBTYPE_AUX_CONTROL_BUTTONS
const DOWN: isize = 0xa; // NX_KEYDOWN
const UP: isize = 0xb; // NX_KEYUP

// NX_KEYTYPE_* in ev_keymap.h. A Mac has no Stop key.
const KEYS: &[(isize, u16)] = &[
    (0, codes::VOLUME_UP),
    (1, codes::VOLUME_DOWN),
    (7, codes::MUTE),
    (16, codes::PLAY_PAUSE),
    (17, codes::NEXT_TRACK),
    (18, codes::PREVIOUS_TRACK),
    // Apple keyboards name the same two keys Fast and Rewind.
    (19, codes::NEXT_TRACK),
    (20, codes::PREVIOUS_TRACK),
];

fn parse(event: &NSEvent) -> Option<(u16, bool)> {
    if event.r#type() != NSEventType::SystemDefined || event.subtype().0 != AUX_BUTTONS {
        return None;
    }
    let data = event.data1();
    let (_, code) = KEYS.iter().find(|(key, _)| *key == data >> 16)?;
    match data >> 8 & 0xff {
        DOWN => Some((*code, true)),
        UP => Some((*code, false)),
        _ => None,
    }
}

fn event(code: u16, down: bool, repeat: bool) -> Option<Retained<NSEvent>> {
    let (key, _) = KEYS.iter().find(|(_, c)| *c == code)?;
    let state = if down { DOWN } else { UP };
    NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
        NSEventType::SystemDefined,
        NSPoint::ZERO,
        NSEventModifierFlags((state << 8) as usize),
        0.,
        0,
        None,
        AUX_BUTTONS,
        key << 16 | state << 8 | isize::from(repeat),
        -1,
    )
}

/// Press or release a media key on this Mac.
pub fn post(code: u16, down: bool, held: &BTreeSet<u16>, flags: u64, marker: i64) {
    autoreleasepool(|_| {
        let event = event(code, down, down && held.contains(&code)).and_then(|e| e.CGEvent());
        if let Some(event) = event.as_deref() {
            let own = CGEvent::flags(Some(event));
            CGEvent::set_flags(Some(event), own | CGEventFlags(flags));
            CGEvent::set_integer_value_field(
                Some(event),
                CGEventField::EventSourceUserData,
                marker,
            );
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(event));
        }
    });
}

pub enum Input {
    /// macOS turned the tap off. Call [`Tap::enable`] outside the callback.
    Disabled,
    Key {
        code: u16,
        down: bool,
    },
}

type Handler = Box<dyn Fn(Input) -> bool>;

struct Listener {
    handler: Handler,
    marker: i64,
}

/// Listens to media keys on the run loop of the thread that creates it.
pub struct Tap {
    port: CFRetained<CFMachPort>,
    // The callback borrows it until the port is invalidated.
    _listener: Box<Listener>,
}

impl Tap {
    /// The handler returns true to keep a key from this Mac. Events that carry
    /// the marker are ours.
    pub fn new(marker: i64, handler: impl Fn(Input) -> bool + 'static) -> Option<Self> {
        let listener = Box::new(Listener {
            handler: Box::new(handler),
            marker,
        });
        // SAFETY: The callback matches the expected signature. The listener
        // has a stable address and outlives the port, which drop invalidates.
        let port = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::Default,
                1 << SYSTEM_DEFINED.0,
                Some(callback),
                (&raw const *listener).cast_mut().cast(),
            )
        }?;
        let source = CFMachPort::new_run_loop_source(None, Some(&port), 0)?;
        // SAFETY: Core Foundation owns this immutable process-wide constant.
        CFRunLoop::current()?.add_source(Some(&source), unsafe { kCFRunLoopDefaultMode });
        CGEvent::tap_enable(&port, true);
        Some(Self {
            port,
            _listener: listener,
        })
    }

    pub fn enable(&self) {
        CGEvent::tap_enable(&self.port, true);
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        // Also removes its source from the run loop.
        self.port.invalidate();
    }
}

unsafe extern "C-unwind" fn callback(
    _: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    listener: *mut c_void,
) -> *mut CGEvent {
    // SAFETY: Tap keeps the listener alive while callbacks can arrive.
    let listener = unsafe { &*listener.cast::<Listener>() };
    if matches!(
        kind,
        CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
    ) {
        (listener.handler)(Input::Disabled);
        return event.as_ptr();
    }
    // SAFETY: Quartz lends a valid event for the duration of the callback.
    let borrowed = unsafe { event.as_ref() };
    let ours = CGEvent::integer_value_field(Some(borrowed), CGEventField::EventSourceUserData)
        == listener.marker;
    let key = autoreleasepool(|_| {
        (kind == SYSTEM_DEFINED && !ours)
            .then(|| NSEvent::eventWithCGEvent(borrowed))
            .flatten()
            .and_then(|event| parse(&event))
    });
    match key {
        Some((code, down)) if (listener.handler)(Input::Key { code, down }) => std::ptr::null_mut(),
        _ => event.as_ptr(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_keys_survive_the_trip_through_quartz() {
        for code in codes::MEDIA {
            for (down, repeat) in [(true, false), (true, true), (false, false)] {
                let Some(event) = event(code, down, repeat) else {
                    assert_eq!(code, codes::STOP);
                    continue;
                };
                let quartz = event.CGEvent().unwrap();
                assert_eq!(CGEvent::r#type(Some(&quartz)), SYSTEM_DEFINED);
                let event = NSEvent::eventWithCGEvent(&quartz).unwrap();
                assert_eq!(parse(&event), Some((code, down)));
                assert_eq!(event.data1() & 1 != 0, repeat);
            }
        }
    }

    #[test]
    fn other_system_events_stay_on_this_mac() {
        const BRIGHTNESS_UP: isize = 2;
        let event = |subtype, data| {
            NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
                NSEventType::SystemDefined, NSPoint::ZERO, NSEventModifierFlags(0), 0., 0, None, subtype, data, -1,
            )
            .unwrap()
        };
        assert_eq!(
            parse(&event(AUX_BUTTONS, DOWN << 8)),
            Some((codes::VOLUME_UP, true))
        );
        assert_eq!(parse(&event(7, DOWN << 8)), None);
        assert_eq!(
            parse(&event(AUX_BUTTONS, BRIGHTNESS_UP << 16 | DOWN << 8)),
            None
        );
    }
}
