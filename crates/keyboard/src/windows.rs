use std::{
    cell::RefCell,
    collections::BTreeSet,
    io,
    ptr::{null, null_mut},
    sync::{atomic::Ordering::SeqCst, mpsc},
    thread::{self, JoinHandle},
};
use windows_sys::Win32::{
    Foundation::{LPARAM, LRESULT, POINT, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
            KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MAPVK_VK_TO_CHAR,
            MAPVK_VSC_TO_VK, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
            MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
            MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT,
            MapVirtualKeyW, SendInput, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_PAUSE,
            VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN,
        },
        Input::{GetRawInputDeviceList, RAWINPUTDEVICELIST, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE},
        WindowsAndMessaging::{
            CallNextHookEx, DispatchMessageW, GetMessageW, GetPhysicalCursorPos, KBDLLHOOKSTRUCT,
            KillTimer, LLKHF_EXTENDED, LLKHF_INJECTED, LLKHF_UP, LLMHF_INJECTED, MSG,
            MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetTimer,
            SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_LBUTTONDOWN,
            WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
            WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_TIMER, WM_XBUTTONDOWN,
            WM_XBUTTONUP, XBUTTON1, XBUTTON2,
        },
    },
};

use super::{
    Capture, Modifiers,
    codes::{
        self,
        windows::{decode, encode, media},
    },
};

/// Tells the media keys we inject from those of a keyboard.
const MARKER: usize = 0x6b65_7977; // keyw

// Both low-level hooks run on the installing thread via its message queue.
// No global mutable pointer or application thread lock needed.
thread_local! {
    static CAPTURE: RefCell<Option<Capture>> = const { RefCell::new(None) };
}

/// Windows has no persistent grants to request. Hook installation reports
/// its own failure, and SendInput reports blocked elevated destinations.
pub fn diagnostics(_: &super::Options) -> Vec<String> {
    Vec::new()
}

// Low-level hooks get no key-up if a keyboard disappears mid-chord. Track
// only device handles, never raw events, without taking the process-wide
// raw input registration from another window.
fn input_devices() -> Option<BTreeSet<usize>> {
    let size = size_of::<RAWINPUTDEVICELIST>() as u32;
    let mut count = 0;
    // SAFETY: A null buffer requests only the count. The second call has
    // room for count entries and fails if a new device arrived in between.
    unsafe {
        if GetRawInputDeviceList(null_mut(), &mut count, size) == u32::MAX {
            return None;
        }
        let mut devices = vec![RAWINPUTDEVICELIST::default(); count as usize];
        let written = GetRawInputDeviceList(devices.as_mut_ptr(), &mut count, size);
        if written == u32::MAX {
            return None;
        }
        Some(
            devices[..written as usize]
                .iter()
                .filter(|device| matches!(device.dwType, RIM_TYPEKEYBOARD | RIM_TYPEMOUSE))
                .map(|device| device.hDevice as usize)
                .collect(),
        )
    }
}

unsafe extern "system" fn keyboard_hook(action: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if action == 0 {
        // SAFETY: lParam is a borrowed KBDLLHOOKSTRUCT for HC_ACTION only.
        let event = unsafe { &*(l as *const KBDLLHOOKSTRUCT) };
        let media = u16::try_from(event.vkCode).ok().and_then(media);
        // Windows injects the media keys of some keyboards itself.
        let physical = if media.is_some() {
            event.dwExtraInfo != MARKER
        } else {
            event.flags & LLKHF_INJECTED == 0
        };
        if physical
            && let Ok(scan) = u16::try_from(event.scanCode)
            && let Some(code) = media.or_else(|| encode(scan, event.flags & LLKHF_EXTENDED != 0))
            && let Some(menu) = CAPTURE.with_borrow_mut(|driver| {
                let capture = driver.as_mut()?;
                let down = event.flags & LLKHF_UP == 0;
                if down && !Modifiers::is_key(code) {
                    capture.refresh_modifiers(is_down);
                }
                let consumed = capture.key(code, down);
                consumed.then(|| down && capture.local.opens_menu())
            })
        {
            if menu {
                hide_menu();
            }
            return 1;
        }
    }
    // SAFETY: forward the unmodified callback parameters to the next hook.
    unsafe { CallNextHookEx(null_mut(), action, w, l) }
}

unsafe extern "system" fn mouse_hook(action: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if action == 0 {
        // SAFETY: lParam is a borrowed MSLLHOOKSTRUCT for HC_ACTION only.
        let event = unsafe { &*(l as *const MSLLHOOKSTRUCT) };
        if event.flags & LLMHF_INJECTED == 0
            && CAPTURE.with_borrow_mut(|driver| {
                driver
                    .as_mut()
                    .is_some_and(|capture| capture_mouse(capture, w as u32, event, physical_cursor))
            })
        {
            return 1;
        }
    }
    // SAFETY: forward the unmodified callback parameters to the next hook.
    unsafe { CallNextHookEx(null_mut(), action, w, l) }
}

/// Whether Windows sees a modifier key as held.
fn is_down(code: u16) -> bool {
    let key = match code {
        29 => VK_LCONTROL,
        97 => VK_RCONTROL,
        56 => VK_LMENU,
        100 => VK_RMENU,
        42 => VK_LSHIFT,
        54 => VK_RSHIFT,
        125 => VK_LWIN,
        _ => VK_RWIN,
    };
    // SAFETY: reads the state of a valid virtual key.
    unsafe { GetAsyncKeyState(i32::from(key)) < 0 }
}

/// Press a key without any meaning. Windows opens the Start menu or the menu
/// of a window if the Windows key or Alt goes up with no key in between.
pub fn hide_menu() {
    const NO_KEY: u16 = 0xe8;
    for flags in [0, KEYEVENTF_KEYUP] {
        let _ = send(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: NO_KEY,
                    dwFlags: flags,
                    dwExtraInfo: MARKER,
                    ..Default::default()
                },
            },
        });
    }
}

/// The character of a key on the current layout.
pub fn character(code: u16) -> Option<char> {
    // The high bit marks a dead key.
    const DEAD: u32 = 1 << 31;
    let (scan, _) = decode(code)?;
    // SAFETY: both calls only translate numbers.
    let value = unsafe {
        let key = MapVirtualKeyW(u32::from(scan), MAPVK_VSC_TO_VK);
        MapVirtualKeyW(key, MAPVK_VK_TO_CHAR)
    };
    char::from_u32(value & !DEAD).filter(|c| !c.is_control() && !c.is_whitespace())
}

fn physical_cursor() -> Option<POINT> {
    let mut cursor = POINT::default();
    // SAFETY: cursor points to a writable POINT.
    (unsafe { GetPhysicalCursorPos(&mut cursor) } != 0).then_some(cursor)
}

fn capture_mouse(
    capture: &mut Capture,
    message: u32,
    event: &MSLLHOOKSTRUCT,
    cursor: impl FnOnce() -> Option<POINT>,
) -> bool {
    let data = (event.mouseData >> 16) as u16;
    match message {
        WM_MOUSEMOVE => {
            if !capture.options.mouse || capture.route.generation.load(SeqCst) & 1 == 0 {
                return false;
            }
            // The hook supplies the proposed point, before Windows moves the
            // cursor. Suppressing it leaves the real cursor at the same anchor
            // for the next sample. Both points use physical desktop pixels,
            // including negative coordinates on secondary displays.
            let Some(cursor) = cursor() else {
                return true;
            };
            capture.motion(
                event.pt.x.saturating_sub(cursor.x),
                event.pt.y.saturating_sub(cursor.y),
            )
        }
        WM_MOUSEWHEEL => capture.scroll(0, i32::from(data as i16)),
        WM_MOUSEHWHEEL => capture.scroll(i32::from(data as i16), 0),
        WM_LBUTTONDOWN | WM_LBUTTONUP => capture.key(codes::LEFT, message == WM_LBUTTONDOWN),
        WM_RBUTTONDOWN | WM_RBUTTONUP => capture.key(codes::RIGHT, message == WM_RBUTTONDOWN),
        WM_MBUTTONDOWN | WM_MBUTTONUP => capture.key(codes::MIDDLE, message == WM_MBUTTONDOWN),
        WM_XBUTTONDOWN | WM_XBUTTONUP => {
            let code = match data {
                XBUTTON1 => codes::BACK,
                XBUTTON2 => codes::FORWARD,
                _ => return false,
            };
            capture.key(code, message == WM_XBUTTONDOWN)
        }
        _ => false,
    }
}

pub struct Platform {
    thread_id: u32,
    worker: Option<JoinHandle<()>>,
}

impl Platform {
    pub fn start(capture: Capture) -> Result<Self, String> {
        let (tx, rx) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("keyboard".into())
            .spawn(move || {
                CAPTURE.set(Some(capture));
                // SAFETY: both hooks live on this thread. Their callbacks
                // remain linked until the hooks are removed before thread exit.
                unsafe {
                    let mut msg = MSG::default();
                    PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
                    let module = GetModuleHandleW(null());
                    let keyboard =
                        SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), module, 0);
                    if keyboard.is_null() {
                        let _ = tx.send(Err(format!(
                            "Keyboard hook failed. {}",
                            io::Error::last_os_error()
                        )));
                        return;
                    }
                    let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), module, 0);
                    if mouse.is_null() {
                        let error = io::Error::last_os_error();
                        UnhookWindowsHookEx(keyboard);
                        let _ = tx.send(Err(format!("Mouse hook failed. {error}")));
                        return;
                    }
                    if tx.send(Ok(GetCurrentThreadId())).is_ok() {
                        let mut devices = input_devices();
                        let timer = SetTimer(null_mut(), 0, 1000, None);
                        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                            if timer != 0 && msg.message == WM_TIMER && msg.wParam == timer {
                                if let Some(current) = input_devices() {
                                    if devices
                                        .as_ref()
                                        .is_some_and(|previous| !previous.is_subset(&current))
                                    {
                                        CAPTURE.with_borrow_mut(|driver| {
                                            if let Some(capture) = driver {
                                                capture.interrupt();
                                            }
                                        });
                                    }
                                    devices = Some(current);
                                }
                                continue;
                            }
                            DispatchMessageW(&msg);
                        }
                        if timer != 0 {
                            KillTimer(null_mut(), timer);
                        }
                    }
                    UnhookWindowsHookEx(mouse);
                    UnhookWindowsHookEx(keyboard);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            thread_id: rx.recv().map_err(|e| e.to_string())??,
            worker: Some(worker),
        })
    }

    pub fn inject(&mut self, code: u16, down: bool, _: &BTreeSet<u16>) -> Result<(), String> {
        if let Some((flags, data)) = mouse_button(code, down) {
            return send_mouse(flags, 0, 0, data);
        }
        let (key, scan, mut flags) = match decode(code) {
            Some((scan, true)) => (0, scan, KEYEVENTF_SCANCODE | KEYEVENTF_EXTENDEDKEY),
            Some((scan, false)) => (0, scan, KEYEVENTF_SCANCODE),
            None if code == codes::PAUSE => (VK_PAUSE, 0, 0),
            None => return Ok(()),
        };
        if !down {
            flags |= KEYEVENTF_KEYUP;
        }
        send(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: key,
                    wScan: scan,
                    dwFlags: flags,
                    dwExtraInfo: MARKER,
                    ..Default::default()
                },
            },
        })
    }

    pub fn motion(&mut self, dx: i32, dy: i32, _: &BTreeSet<u16>) -> Result<(), String> {
        // Relative motion follows the receiver's own monitor arrangement.
        send_mouse(MOUSEEVENTF_MOVE, dx, dy, 0)
    }

    pub fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), String> {
        for (flags, delta) in [(MOUSEEVENTF_HWHEEL, dx), (MOUSEEVENTF_WHEEL, dy)] {
            if delta != 0 {
                send_mouse(flags, 0, 0, delta as u32)?;
            }
        }
        Ok(())
    }
}

fn mouse_button(code: u16, down: bool) -> Option<(u32, u32)> {
    let (press, release, data) = match code {
        codes::LEFT => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
        codes::RIGHT => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
        codes::MIDDLE => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
        codes::BACK => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, XBUTTON1),
        codes::FORWARD => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, XBUTTON2),
        _ => return None,
    };
    Some((if down { press } else { release }, u32::from(data)))
}

fn send_mouse(flags: u32, dx: i32, dy: i32, data: u32) -> Result<(), String> {
    send(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
                dwFlags: flags,
                ..Default::default()
            },
        },
    })
}

fn send(input: INPUT) -> Result<(), String> {
    // SAFETY: callers initialize the union member corresponding to r#type.
    if unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) } == 1 {
        Ok(())
    } else {
        Err("Windows blocked input. Check whether the focused app is elevated.".into())
    }
}

impl Drop for Platform {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            // SAFETY: the worker initializes its message queue before sending
            // its ID. Avoid posting to an ID recycled after an unexpected exit.
            if !worker.is_finished()
                && unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) } != 0
            {
                let _ = worker.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, channel};

    #[test]
    fn suppressed_moves_are_relative_to_the_stationary_cursor_on_any_monitor() {
        let (mut capture, mut events) = channel();
        let event = MSLLHOOKSTRUCT {
            pt: POINT { x: -1927, y: -750 },
            ..Default::default()
        };
        assert!(!capture_mouse(
            &mut capture,
            WM_MOUSEMOVE,
            &event,
            || unreachable!()
        ));
        capture.route.switch(true);
        for _ in 0..2 {
            assert!(capture_mouse(&mut capture, WM_MOUSEMOVE, &event, || {
                Some(POINT { x: -1920, y: -755 })
            }));
            assert_eq!(events.next(), Some(Event::Motion { dx: -7, dy: 5 }));
        }
    }

    #[test]
    fn signed_wheel_deltas_and_side_buttons_use_the_high_word() {
        let (mut capture, mut events) = channel();
        capture.route.switch(true);
        let mut event = MSLLHOOKSTRUCT {
            mouseData: (-30i32 as u32) << 16,
            ..Default::default()
        };
        assert!(capture_mouse(&mut capture, WM_MOUSEHWHEEL, &event, || None));
        assert_eq!(events.next(), Some(Event::Scroll { dx: -30, dy: 0 }));
        event.mouseData = 120 << 16;
        assert!(capture_mouse(&mut capture, WM_MOUSEWHEEL, &event, || None));
        assert_eq!(events.next(), Some(Event::Scroll { dx: 0, dy: 120 }));
        for (button, expected) in [(XBUTTON1, codes::BACK), (XBUTTON2, codes::FORWARD)] {
            event.mouseData = u32::from(button) << 16;
            for (message, press, flag) in [
                (WM_XBUTTONDOWN, true, MOUSEEVENTF_XDOWN),
                (WM_XBUTTONUP, false, MOUSEEVENTF_XUP),
            ] {
                assert!(capture_mouse(&mut capture, message, &event, || None));
                assert_eq!(
                    events.next(),
                    Some(Event::Key {
                        code: expected,
                        down: press
                    })
                );
                assert_eq!(
                    mouse_button(expected, press),
                    Some((flag, u32::from(button)))
                );
            }
        }
    }
}
