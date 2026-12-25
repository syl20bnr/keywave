//! The characters of the current macOS keyboard layout.
use crate::codes;
use core_foundation::{
    base::{CFTypeRef, TCFType},
    data::{CFData, CFDataGetBytePtr, CFDataRef},
    string::CFStringRef,
};
use std::ffi::c_void;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: CFStringRef;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> CFTypeRef;
    fn TISGetInputSourceProperty(source: CFTypeRef, key: CFStringRef) -> CFDataRef;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const c_void,
        key: u16,
        action: u16,
        modifiers: u32,
        keyboard: u32,
        options: u32,
        dead: *mut u32,
        capacity: usize,
        length: *mut usize,
        text: *mut u16,
    ) -> i32;
}

unsafe extern "C" {
    fn pthread_main_np() -> i32;
}

/// What the key types, or `None` away from the main thread, where macOS does
/// not allow this question.
pub fn character(code: u16) -> Option<char> {
    const DISPLAY: u16 = 3;
    const NO_DEAD_KEYS: u32 = 1;
    let key = codes::macos::decode(code)?;
    let mut text = [0; 4];
    let (mut dead, mut length) = (0, 0);
    // SAFETY: on the main thread as Text Input Sources requires. The layout
    // stays alive with its source, and `text` holds `text.len()` units.
    let status = unsafe {
        if pthread_main_np() == 0 {
            return None;
        }
        let source = TISCopyCurrentKeyboardLayoutInputSource();
        if source.is_null() {
            return None;
        }
        let source = core_foundation::base::CFType::wrap_under_create_rule(source);
        let data =
            TISGetInputSourceProperty(source.as_CFTypeRef(), kTISPropertyUnicodeKeyLayoutData);
        if data.is_null() {
            return None;
        }
        let data = CFData::wrap_under_get_rule(data);
        UCKeyTranslate(
            CFDataGetBytePtr(data.as_concrete_TypeRef()).cast(),
            key,
            DISPLAY,
            0,
            LMGetKbdType().into(),
            NO_DEAD_KEYS,
            &mut dead,
            text.len(),
            &mut length,
            text.as_mut_ptr(),
        )
    };
    let text = String::from_utf16(text.get(..length)?).ok()?;
    let character = text.chars().next().filter(|_| status == 0)?;
    (!character.is_control() && !character.is_whitespace()).then_some(character)
}
