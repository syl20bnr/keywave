use app::{Computer, Panel, Preferences, Snapshot};
use ueye_iced_testkit::{Scene, SceneList};

fn sample() -> Snapshot {
    let mut preferences = Preferences::new("Studio".into());
    preferences.light = false;
    preferences.system_theme = false;
    // Look at a translation. The checks leave this alone.
    if let Ok(code) = std::env::var("KEYWAVE_LANGUAGE") {
        let language = app::Language::ALL.iter().find(|l| l.code() == code);
        preferences.set_language(*language.expect("a language code such as fr"));
    }
    Snapshot {
        layout: Default::default(),
        local: [1; 32],
        preferences,
        target: [2; 32],
        announced_name: String::new(),
        peers: vec![
            Computer {
                id: [2; 32],
                name: "Orion".into(),
                os: Some("linux".into()),
                trusted: true,
                online: true,
                ready: true,
            },
            Computer {
                id: [3; 32],
                name: "Zenith".into(),
                os: Some("macos".into()),
                trusted: true,
                online: true,
                ready: true,
            },
        ],
        runtime: Default::default(),
        notice: None,
    }
}

fn main() {
    let scenes = [
        #[cfg(target_os = "macos")]
        Scene::new("access", || {
            let mut state = sample();
            state.runtime.paused = true;
            state.runtime.input_blocked = true;
            state.runtime.permissions = vec!["Accessibility".into(), "Input Monitoring".into()];
            Panel::scene(state, false)
        }),
        #[cfg(target_os = "macos")]
        Scene::new("welcome-access", || {
            let mut state = sample();
            state.runtime.setup = true;
            state.preferences.set_language(app::Language::French);
            state.runtime.permissions = vec!["Input Monitoring".into()];
            Panel::scene(state, false)
        }),
        #[cfg(target_os = "macos")]
        Scene::new("access-ready", || {
            let mut state = sample();
            state.runtime.paused = true;
            state.runtime.input_blocked = true;
            Panel::scene(state, false)
        }),
        Scene::new("welcome", || {
            let mut state = sample();
            state.runtime.setup = true;
            Panel::scene(state, false)
        }),
        Scene::new("update-notice", || {
            let mut state = sample();
            state.runtime.update = app::UpdateStatus::Available(app::update::Release {
                version: "1.3.0".into(),
                obstacle: None,
                changes: vec![],
            });
            Panel::scene(state, false)
        }),
        Scene::new("update", || {
            use app::update::{Change, ChangeKind, Release};
            let mut state = sample();
            state.runtime.check_id = 1;
            state.runtime.update = app::UpdateStatus::Available(Release {
                version: "1.3.0".into(),
                obstacle: None,
                changes: vec![
                    Change {
                        kind: ChangeKind::Feature,
                        summary: "Jump to a computer with its own shortcut.".into(),
                    },
                    Change {
                        kind: ChangeKind::Fix,
                        summary: "Return home when a mouse disconnects.".into(),
                    },
                ],
            });
            Panel::scene(state, false)
        }),
        Scene::new("support", || {
            let mut state = sample();
            state.runtime.support = true;
            Panel::scene(state, false)
        }),
        Scene::new("main", || Panel::scene(sample(), false)),
        Scene::new("settings", || Panel::scene(sample(), true)),
        Scene::new("pair", || {
            let mut snapshot = sample();
            snapshot.peers.truncate(1);
            snapshot.peers[0].os = None;
            snapshot.peers[0].trusted = false;
            snapshot.peers[0].ready = false;
            snapshot.target = snapshot.local;
            Panel::scene(snapshot, false)
        }),
        Scene::new("solo", || {
            let mut snapshot = sample();
            snapshot.peers.clear();
            snapshot.target = snapshot.local;
            Panel::scene(snapshot, false)
        }),
    ];
    if let Err(error) = SceneList::from_slice(&scenes).run_cli() {
        eprintln!("{error:#}");
        std::process::exit(1);
    }
}
