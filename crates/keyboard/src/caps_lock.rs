//! macOS keeps the Caps Lock latch in the HID system. A synthetic key press
//! doesn't change it, and synthetic events must carry its flag themselves.

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    static mach_task_self_: u32;
    fn IOServiceMatching(name: *const std::ffi::c_char) -> *mut std::ffi::c_void;
    fn IOServiceGetMatchingService(port: u32, matching: *mut std::ffi::c_void) -> u32;
    fn IOServiceOpen(service: u32, task: u32, kind: u32, connection: *mut u32) -> i32;
    fn IOServiceClose(connection: u32) -> i32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IOHIDGetModifierLockState(connection: u32, selector: i32, state: *mut bool) -> i32;
    fn IOHIDSetModifierLockState(connection: u32, selector: i32, state: bool) -> i32;
}

const PARAMETERS: u32 = 1; // kIOHIDParamConnectType
const CAPS_LOCK: i32 = 1; // kIOHIDCapsLockState

pub struct CapsLock(u32);

impl CapsLock {
    pub fn open() -> Option<Self> {
        // SAFETY: IOServiceGetMatchingService consumes the matching dictionary.
        // The service is released once, after opening the connection.
        unsafe {
            let service =
                IOServiceGetMatchingService(0, IOServiceMatching(c"IOHIDSystem".as_ptr()));
            if service == 0 {
                return None;
            }
            let mut connection = 0;
            let status = IOServiceOpen(service, mach_task_self_, PARAMETERS, &mut connection);
            IOObjectRelease(service);
            (status == 0).then_some(Self(connection))
        }
    }

    pub fn is_on(&self) -> Option<bool> {
        let mut on = false;
        // SAFETY: The connection stays open until drop, and `on` is writable.
        let status = unsafe { IOHIDGetModifierLockState(self.0, CAPS_LOCK, &mut on) };
        (status == 0).then_some(on)
    }

    /// Returns false if macOS refused the change.
    pub fn toggle(&self) -> bool {
        self.is_on().is_some_and(|on| self.set(!on))
    }

    fn set(&self, on: bool) -> bool {
        // SAFETY: The connection stays open until drop.
        unsafe { IOHIDSetModifierLockState(self.0, CAPS_LOCK, on) == 0 }
    }
}

impl Drop for CapsLock {
    fn drop(&mut self) {
        // SAFETY: This value owns the connection and closes it only here.
        unsafe { IOServiceClose(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs a desktop session. Writes back the current state, so nothing changes"]
    fn the_latch_can_be_read_and_written() {
        let latch = CapsLock::open().unwrap();
        let on = latch.is_on().unwrap();
        assert!(latch.set(on));
        assert_eq!(latch.is_on(), Some(on));
    }
}
