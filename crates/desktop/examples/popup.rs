//! Shows the switch popup on each monitor and plays its sound:
//! `cargo run --release -p relay-desktop --example popup`
use std::time::{Duration, Instant};

use relay_desktop::{
    Action, Availability, Device, Flash, Highlight, Language, Look, Row, State, Status, run,
};
use relay_keyboard::{Shortcut, Vibe, play_sound};

const COMPUTERS: [(&str, &str); 3] = [
    ("Windows 11", "windows"),
    ("M4 Pro", "macos"),
    ("Orion", "linux"),
];

/// Seconds after the start, look, highlight, from, to, volume and size. Some
/// switches cut the one before short, and the last ones are silent.
const SWITCHES: [(f32, Look, Highlight, usize, usize, u8, u32); 7] = [
    (6., Look::Keywave, Highlight::Beacon, 0, 1, 15, 130),
    (9., Look::Keywave, Highlight::Heartbeat, 1, 2, 15, 130),
    (9.45, Look::Keywave, Highlight::Heartbeat, 2, 0, 15, 130),
    (12.5, Look::Keywave, Highlight::Spotlight, 0, 1, 15, 200),
    (15.5, Look::Glow, Highlight::Beacon, 1, 2, 15, 130),
    (18.5, Look::Keywave, Highlight::Beacon, 2, 1, 0, 80),
    (21.5, Look::Legacy, Highlight::Beacon, 1, 0, 0, 130),
];
const END: Duration = Duration::from_secs(25);

fn main() -> Result<(), String> {
    let start = Instant::now();
    let mut switches = SWITCHES.into_iter().peekable();
    let cache = std::env::temp_dir().join("keywave-popup-example");
    run(cache, move |action| {
        if action == Action::Quit {
            return None;
        }
        if start.elapsed() > END {
            return Some(state(None, true));
        }
        let (_, look, highlight, from, to, volume, size) =
            switches.next_if(|switch| start.elapsed().as_secs_f32() > switch.0)?;
        eprintln!("{look:?} {highlight:?} at {:?}", start.elapsed());
        let computers = COMPUTERS.map(|(name, os)| (name.into(), Some(os.into())));
        let flash = Flash {
            name: COMPUTERS[to].0.into(),
            accent: [226, 37, 56],
            light: false,
            duration_ms: 1350,
            sound: play_sound(Vibe::default(), volume),
            vibe: Vibe::default(),
            look,
            highlight,
            size,
            row: Row {
                computers: computers.into(),
                from,
                to,
            },
        };
        Some(state(Some(flash), false))
    })
}

fn state(flash: Option<Flash>, exit: bool) -> State {
    State {
        status: Status {
            accent: [226, 37, 56],
            light: false,
            tray_light: false,
            language: Language::default(),
            update_status: None,
            update_notice: None,
            local: COMPUTERS[0].0.into(),
            target: COMPUTERS[0].0.into(),
            sending: None,
            paused: false,
            #[cfg(target_os = "macos")]
            setup: false,
            #[cfg(target_os = "macos")]
            input_blocked: false,
            #[cfg(target_os = "macos")]
            sound: true,
            receiving: None,
            show_focus: true,
            next: Shortcut::function(8).unwrap(),
            home: Shortcut::function(9).unwrap(),
            open_discovery: true,
            devices: vec![Device {
                id: [1; 32],
                name: COMPUTERS[1].0.into(),
                os: Some(COMPUTERS[1].1.into()),
                availability: Availability::Offline,
                shortcut: None,
            }],
        },
        exit,
        flash,
        picker: None,
        notices: vec![],
    }
}
