//! Physical positions, independent of the current text layout.
//! Only the five standard mouse buttons and shareable keys go on the wire.
#[cfg(test)]
pub const NEXT: u16 = 66; // KEY_F8
#[cfg(test)]
pub const HOME: u16 = 67; // KEY_F9
pub const CAPS_LOCK: u16 = 58;
pub const MUTE: u16 = 113;
pub const VOLUME_DOWN: u16 = 114;
pub const VOLUME_UP: u16 = 115;
pub const PAUSE: u16 = 119;
pub const NEXT_TRACK: u16 = 163;
pub const PLAY_PAUSE: u16 = 164;
pub const PREVIOUS_TRACK: u16 = 165;
pub const STOP: u16 = 166;
pub const LEFT: u16 = 272;
pub const RIGHT: u16 = 273;
pub const MIDDLE: u16 = 274;
pub const BACK: u16 = 275;
pub const FORWARD: u16 = 276;
pub const MAX: u16 = FORWARD;

/// Keys that control sound and playback.
#[cfg_attr(windows, allow(dead_code))]
pub const MEDIA: [u16; 7] = [
    MUTE,
    VOLUME_DOWN,
    VOLUME_UP,
    NEXT_TRACK,
    PLAY_PAUSE,
    PREVIOUS_TRACK,
    STOP,
];

pub fn button(code: u16) -> bool {
    matches!(code, LEFT | RIGHT | MIDDLE | BACK | FORWARD)
}

pub fn known(code: u16) -> bool {
    matches!(code, 1..=83 | 86..=88 | 96..=100 | 102..=111 | MUTE..=VOLUME_UP | 117 | PAUSE | 125..=127 | NEXT_TRACK..=STOP | 183..=194)
        || button(code)
}

/// Printed on the key in the same way for every layout.
pub fn name(code: u16) -> Option<&'static str> {
    Some(match code {
        1 => "Esc",
        14 => "Backspace",
        15 => "Tab",
        28 => "Enter",
        55 => "Num *",
        57 => "Space",
        59 => "F1",
        60 => "F2",
        61 => "F3",
        62 => "F4",
        63 => "F5",
        64 => "F6",
        65 => "F7",
        66 => "F8",
        67 => "F9",
        68 => "F10",
        69 => "Num Lock",
        70 => "Scroll Lock",
        71 => "Num 7",
        72 => "Num 8",
        73 => "Num 9",
        74 => "Num -",
        75 => "Num 4",
        76 => "Num 5",
        77 => "Num 6",
        78 => "Num +",
        79 => "Num 1",
        80 => "Num 2",
        81 => "Num 3",
        82 => "Num 0",
        83 => "Num .",
        87 => "F11",
        88 => "F12",
        96 => "Num Enter",
        98 => "Num /",
        99 => "Print Screen",
        102 => "Home",
        103 => "Up",
        104 => "Page Up",
        105 => "Left",
        106 => "Right",
        107 => "End",
        108 => "Down",
        109 => "Page Down",
        110 => "Insert",
        111 => "Delete",
        MUTE => "Mute",
        VOLUME_DOWN => "Volume Down",
        VOLUME_UP => "Volume Up",
        117 => "Num =",
        PAUSE => "Pause",
        127 => "Menu",
        NEXT_TRACK => "Next Track",
        PLAY_PAUSE => "Play",
        PREVIOUS_TRACK => "Previous Track",
        STOP => "Stop",
        183 => "F13",
        184 => "F14",
        185 => "F15",
        186 => "F16",
        187 => "F17",
        188 => "F18",
        189 => "F19",
        190 => "F20",
        191 => "F21",
        192 => "F22",
        193 => "F23",
        194 => "F24",
        _ => return None,
    })
}

/// The character of a key on an American keyboard.
pub fn american(code: u16) -> Option<char> {
    let (first, row) = match code {
        2..=13 => (2, "1234567890-="),
        16..=27 => (16, "QWERTYUIOP[]"),
        30..=41 => (30, "ASDFGHJKL;'`"),
        43..=53 => (43, "\\ZXCVBNM,./"),
        // The key next to the left Shift on European keyboards.
        86 => (86, "<"),
        _ => return None,
    };
    row.chars().nth(usize::from(code - first))
}

#[cfg(any(windows, test))]
pub mod windows {
    use super::{
        MUTE, NEXT_TRACK, PAUSE, PLAY_PAUSE, PREVIOUS_TRACK, STOP, VOLUME_DOWN, VOLUME_UP,
    };

    // Set 1 and evdev agree for the main block. The E0 prefix distinguishes
    // right modifiers, cursor keys, and navigation from the numeric keypad.
    const EXTENDED: &[(u16, u16)] = &[
        (0x1c, 96),
        (0x1d, 97),
        (0x35, 98),
        (0x37, 99),
        (0x45, NUM_LOCK),
        (0x46, PAUSE), // Ctrl+Pause
        (0x38, 100),
        (0x47, 102),
        (0x48, 103),
        (0x49, 104),
        (0x4b, 105),
        (0x4d, 106),
        (0x4f, 107),
        (0x50, 108),
        (0x51, 109),
        (0x52, 110),
        (0x53, 111),
        (0x10, PREVIOUS_TRACK),
        (0x19, NEXT_TRACK),
        (0x20, MUTE),
        (0x22, PLAY_PAUSE),
        (0x24, STOP),
        (0x2e, VOLUME_DOWN),
        (0x30, VOLUME_UP),
        (0x5b, 125),
        (0x5c, 126),
        (0x5d, 127),
    ];

    const RIGHT_SHIFT: u16 = 0x36;
    const NUM_LOCK: u16 = 0x45;

    /// Reads a scan code from a low-level hook. Windows flags right Shift and
    /// Num Lock as extended there, although their scan codes have no E0 prefix.
    /// Without the flag, 0x45 is Pause.
    pub fn encode(scan: u16, extended: bool) -> Option<u16> {
        if extended {
            if scan == RIGHT_SHIFT {
                return Some(RIGHT_SHIFT);
            }
            return EXTENDED.iter().find(|(s, _)| *s == scan).map(|&(_, c)| c);
        }
        match scan {
            NUM_LOCK => Some(PAUSE),
            1..=83 | 86..=88 => Some(scan),
            0x59 => Some(117),
            0x64..=0x6e => Some(scan - 0x64 + 183),
            0x76 => Some(194),
            _ => None,
        }
    }

    /// Reads a media key by its virtual key. Many keyboards report no scan
    /// code for one.
    pub fn media(key: u16) -> Option<u16> {
        // From VK_VOLUME_MUTE to VK_MEDIA_PLAY_PAUSE.
        [
            MUTE,
            VOLUME_DOWN,
            VOLUME_UP,
            NEXT_TRACK,
            PREVIOUS_TRACK,
            STOP,
            PLAY_PAUSE,
        ]
        .get(usize::from(key.checked_sub(0xad)?))
        .copied()
    }

    /// The scan code to inject. Pause has none that SendInput accepts.
    pub fn decode(code: u16) -> Option<(u16, bool)> {
        match code {
            PAUSE => None,
            1..=83 | 86..=88 => Some((code, false)),
            117 => Some((0x59, false)),
            183..=193 => Some((code - 183 + 0x64, false)),
            194 => Some((0x76, false)),
            _ => EXTENDED
                .iter()
                .find(|(_, c)| *c == code)
                .map(|&(s, _)| (s, true)),
        }
    }
}

#[cfg(any(target_os = "macos", test))]
pub mod macos {
    // Indexed by Carbon virtual key code. Zero marks an unmapped position.
    #[rustfmt::skip]
    const KEYS: [u16; 128] = [
        30,  31,  32,  33,  35,  34,  44,  45,  46,  47,  86,  48,  16,  17,  18,  19,
        21,  20,   2,   3,   4,   5,   7,   6,  13,  10,   8,  12,   9,  11,  27,  24,
        22,  26,  23,  25,  28,  38,  36,  40,  37,  39,  43,  51,  53,  49,  50,  52,
        15,  57,  41,  14,   0,   1, 126, 125,  42,  58,  56,  29,  54, 100,  97,   0,
       187,  83,   0,  55,   0,  78,   0,  69, 115, 114, 113,  98,  96,   0,  74, 188,
       189, 117,  82,  79,  80,  81,  75,  76,  77,  71, 190,  72,  73,   0,   0,   0,
        63,  64,  65,  61,  66,  67,   0,  87,   0, 183, 186, 184,   0,  68,   0,  88,
         0, 185, 110, 102, 104, 111,  62, 107,  60, 109,  59, 105, 106, 108, 103,   0,
    ];

    pub fn encode(key: u16) -> Option<u16> {
        KEYS.get(usize::from(key)).copied().filter(|&c| c != 0)
    }

    pub fn decode(code: u16) -> Option<u16> {
        KEYS.iter()
            .position(|&c| c != 0 && c == code)
            .map(|i| i as u16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_maps_are_reversible_and_exclude_unknown_codes() {
        for code in 0..=MAX {
            if known(code) && !button(code) && code != PAUSE {
                let (scan, extended) = windows::decode(code).unwrap();
                // The hook reports Num Lock differently from its hardware code.
                assert_eq!(windows::encode(scan, extended || code == 69), Some(code));
            } else {
                assert!(windows::decode(code).is_none());
                assert!(macos::decode(code).is_none());
            }
        }
        for key in 0..=127 {
            if let Some(code) = macos::encode(key) {
                assert!(known(code));
                assert_eq!(macos::decode(code), Some(key));
            }
        }
        assert_eq!(macos::encode(0x3c), windows::encode(0x36, true)); // Right Shift
        assert_eq!(windows::encode(0x36, false), windows::encode(0x36, true));
        assert_eq!(macos::encode(0x47), windows::encode(0x45, true)); // Clear / Num Lock
        assert_eq!(windows::encode(0x45, false), Some(PAUSE));
        assert_eq!(windows::encode(0x46, true), Some(PAUSE));
        assert_eq!(windows::encode(0x46, false), Some(70)); // Scroll Lock
        assert_eq!(macos::encode(0x64), Some(NEXT));
        assert_eq!(macos::encode(0x65), Some(HOME));
        assert_eq!(macos::encode(0x37), windows::encode(0x5b, true)); // Cmd / Win
        assert_eq!(macos::encode(0x24), windows::encode(0x1c, false)); // Return
        assert_eq!(macos::encode(0x4c), windows::encode(0x1c, true)); // Numpad Enter
        assert_eq!(macos::encode(0x7b), windows::encode(0x4b, true)); // Left
        assert_eq!(windows::media(0xad), windows::encode(0x20, true)); // Mute
        assert_eq!(windows::media(0xb0), windows::encode(0x19, true)); // Next
        assert_eq!(windows::media(0xb3), windows::encode(0x22, true)); // Play
        assert_eq!(windows::media(0xac), None); // Browser Home
        assert_eq!(windows::media(0xb4), None); // Mail
        assert!(MEDIA.into_iter().all(known));
    }
}
