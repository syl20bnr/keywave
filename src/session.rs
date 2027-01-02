use crate::share::{Outcome, Share};
use crate::{
    config::Store,
    demo::{Content, Demo, Network},
    panel::{Page, Window},
    routing::{Effect, Router},
    smoothing::Smoother,
};
use keywave::{Command, Computer, DiscoveryKey, DiscoveryReply, Id, Layout, Preferences, Snapshot};
use keywave::{
    UpdateStatus,
    update::{self, Restart},
};
use relay_desktop::{
    Action, Availability, Badge, Device, Flash, Notice, Picker, Row, State, Status, tr,
};
use relay_keyboard::{Event as Input, HeldSound, Keyboard, Modifiers, Pick, Shortcut, hold_sound};
use relay_links::{Event, Mesh};
use std::{
    collections::{BTreeSet, HashSet},
    sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError},
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

const UPDATE_INTERVAL: Duration = Duration::from_secs(4 * 60 * 60);
/// Keywave asks for support after this time.
const WEEK: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Let the light of the switch popup arrive first.
const APPLAUSE: Duration = Duration::from_secs(1);

pub fn run(
    store: Store,
    tray: Receiver<Action>,
    display: Sender<State>,
    restored: bool,
    demo: Option<usize>,
) -> Option<Restart> {
    relay_links::prioritize_thread();
    // One pending wake covers both queues. Producers never wait for the worker.
    let (wake, ready) = mpsc::sync_channel(1);
    let mut app = Session::new(store, wake);
    app.demo = demo;
    app.remember_first_use(SystemTime::now());
    app.connect();
    if app.store.profile.first_run || app.demo.is_some() {
        app.open();
    } else {
        app.sync_startup();
    }
    if restored {
        // Leave the rollback explanation in place instead of offering the
        // same broken release again as soon as the tray starts.
        app.last_scheduled_check = Some(SystemTime::now());
        app.router.state.runtime.update = UpdateStatus::Failed(
            "The new version could not start. Your previous version is running.".into(),
        );
        app.router.state.runtime.check_id += 1;
        app.open();
    }
    let interfaces = watch_interfaces();
    let themes = watch_theme();
    let mut addresses = None;
    let mut last_tick = SystemTime::now();
    loop {
        // Wall time advances even if the monotonic clock stops in sleep.
        // Drop pre-sleep input before taking anything from the queues.
        let now = SystemTime::now();
        if now
            .duration_since(last_tick)
            .is_ok_and(|gap| gap > Duration::from_secs(3))
            && app.mesh.is_some()
        {
            app.connect();
        }
        last_tick = now;
        if app.retry_network.is_some_and(|deadline| now >= deadline) {
            app.connect();
        }
        if let Ok(current) = interfaces.try_recv()
            && addresses.as_ref() != Some(&current)
        {
            if addresses.is_some() && app.mesh.is_some() {
                app.connect();
            }
            addresses = Some(current);
            app.dirty = true;
        }
        if let Ok((light, taskbar)) = themes.try_recv() {
            app.router.state.runtime.system_light = light;
            app.taskbar_light = taskbar;
            app.dirty = true;
        }
        // Bound each queue's turn so a busy peer cannot starve the escape key.
        const BUDGET: usize = 128;
        let mut busy = false;
        for index in 1..=BUDGET {
            let Some(input) = app.keyboard.as_mut().and_then(Keyboard::try_recv) else {
                break;
            };
            busy |= index == BUDGET;
            let actions = match input {
                Input::Direct(key) => {
                    let Some((target, _)) = app
                        .router
                        .state
                        .preferences
                        .controls
                        .rules
                        .iter()
                        .find(|(_, r)| r.shortcut == Some(key))
                    else {
                        continue;
                    };
                    app.router.select(*target)
                }
                Input::Share => {
                    app.share();
                    continue;
                }
                Input::Pick(pick) => {
                    app.pick(pick);
                    continue;
                }
                Input::Recorded(shortcut) => {
                    app.recorded(Some(shortcut));
                    continue;
                }
                Input::Home => app.router.home(),
                Input::Next => app.router.next(),
                Input::Key { code, down } => app.router.key(code, down),
                Input::Motion { dx, dy } => app.router.motion(dx, dy),
                Input::Scroll { dx, dy } => app.router.scroll(dx, dy),
                Input::Error(e) => {
                    app.stop(e);
                    break;
                }
            };
            app.apply(actions);
        }
        for index in 1..=BUDGET {
            let Some(event) = app.mesh.as_ref().and_then(Network::try_recv) else {
                break;
            };
            busy |= index == BUDGET;
            app.network(event);
        }
        app.move_pointer();
        while let Some(outcome) = app.outbox.outcome() {
            app.shared(outcome);
        }
        app.clean();
        if (app.choice.as_ref()).is_some_and(|choice| choice.opened.elapsed() > PICKER_TIMEOUT) {
            app.close_picker();
        }
        if (app.recording).is_some_and(|(_, since)| since.elapsed() > RECORD_TIMEOUT) {
            app.recorded(None);
        }
        if let Some(mesh) = app.mesh.as_ref().and_then(Network::mesh) {
            app.clipboard.poll(mesh);
        }
        while let Some(command) = app.window.as_ref().and_then(Window::command) {
            app.command(command);
        }
        if app.window.as_mut().is_some_and(Window::exited) {
            app.window = None;
            app.router.state.runtime.support = false;
            app.recorded(None);
            if !matches!(app.router.state.runtime.update, UpdateStatus::Installing) {
                app.router.state.runtime.check_id = 0;
            }
        }
        if app.invitation.is_some_and(|at| Instant::now() >= at) {
            app.invitation = None;
            app.router.state.runtime.support = true;
            app.open();
        }
        app.schedule_update_check(now, update::check);
        if app.check.as_ref().is_some_and(JoinHandle::is_finished) {
            app.collect_check();
        }
        if app.install.as_ref().is_some_and(JoinHandle::is_finished) {
            match app.install.take().unwrap().join() {
                Ok(Ok(restart)) => {
                    let _ = display.send(State {
                        status: app.status(),
                        flash: None,
                        picker: None,
                        notices: vec![],
                        exit: true,
                    });
                    return Some(restart);
                }
                Ok(Err(error)) => app.router.state.runtime.update = UpdateStatus::Failed(error),
                Err(_) => {
                    app.router.state.runtime.update =
                        UpdateStatus::Failed("Update worker stopped.".into())
                }
            }
            app.dirty = true;
        }
        if app.dirty {
            let runtime = &mut app.router.state.runtime;
            runtime.lan = addresses
                .as_ref()
                .map(|ips| !ips.is_empty() || app.demo.is_some());
            runtime.private = !app.store.profile.discovery_key.is_open();
            runtime.setup = app.store.profile.first_run;
            runtime
                .dismissed_update
                .clone_from(&app.store.profile.dismissed_update);
            runtime
                .last_connected
                .clone_from(&app.store.profile.last_connected);
            if let Some(window) = &mut app.window {
                window.update(&app.router.state);
            }
            let state = State {
                exit: false,
                status: app.status(),
                flash: app.flash.take(),
                picker: app.picker(),
                notices: std::mem::take(&mut app.notices),
            };
            if display.send(state).is_err() {
                break;
            }
            app.dirty = false;
        }
        match tray.try_recv() {
            Ok(Action::UpdateStatus) => {
                app.router.state.runtime.check_id += 1;
                app.open();
            }
            Ok(Action::CheckUpdate) => {
                app.open();
                app.command(Command::CheckUpdate);
            }
            Ok(Action::DismissUpdatePopup(version)) => app.dismiss_update(version, true),
            Ok(Action::Pause) => app.command(Command::Pause),
            Ok(Action::Open) => app.open(),
            Ok(Action::Settings) => app.open_at(Page::Settings),
            Ok(Action::Computers) => app.open_at(Page::Computers),
            Ok(Action::Sound(on)) => app.set_feedback(|p| p.sound = on),
            Ok(Action::ShowFocus(on)) => app.set_feedback(|p| p.show_focus = on),
            Ok(Action::Preview) => {
                let target = app.router.state.target;
                app.preview(target, &app.router.state.preferences.clone());
            }
            Ok(Action::ClipboardFolder) => {
                let folder = app.router.state.preferences.clipboard_folder();
                app.outbox.open(folder);
            }
            Ok(Action::Retry) if app.store.profile.first_run => app.open(),
            Ok(Action::Retry) if app.mesh.is_none() => app.command(Command::Retry),
            Ok(Action::Retry) => {}
            Ok(Action::Next | Action::Home | Action::Select(_)) if app.mesh.is_none() => {}
            Ok(Action::Next) => {
                let actions = app.router.next();
                app.apply(actions);
            }
            Ok(Action::Home) => {
                let actions = app.router.home();
                app.apply(actions);
            }
            Ok(Action::Select(id)) => {
                let actions = app.router.select(id);
                app.apply(actions);
            }
            Ok(Action::Tick) => {}
            Ok(Action::Quit) | Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) if busy => continue,
            Err(TryRecvError::Empty) => {
                // Input wakes the loop. Polling only paces a pointer in motion,
                // and picks up tray, panel and peer state changes.
                let wait = if app.pointer.is_moving() { 3 } else { 20 };
                let _ = ready.recv_timeout(Duration::from_millis(wait));
            }
        }
    }
    // Never exit halfway through a replacement if Quit was clicked during download.
    app.disarm();
    app.install?.join().ok()?.ok()
}

/// Interface enumeration can block on some desktops. Only wake the input loop on changes.
fn watch_interfaces() -> Receiver<Vec<std::net::Ipv4Addr>> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut last = None;
        loop {
            if let Ok(interfaces) = if_addrs::get_if_addrs() {
                let mut ips: Vec<_> = interfaces
                    .iter()
                    .filter_map(|i| match i.ip() {
                        std::net::IpAddr::V4(ip) if ip.is_private() || ip.is_link_local() => {
                            Some(ip)
                        }
                        _ => None,
                    })
                    .collect();
                ips.sort_unstable();
                if last.as_ref() != Some(&ips) {
                    if tx.send(ips.clone()).is_err() {
                        break;
                    }
                    last = Some(ips);
                }
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    });
    rx
}

/// The desktop portal can take its time. Only wake the input loop on changes.
/// Tells whether windows and the taskbar are light.
fn watch_theme() -> Receiver<(bool, bool)> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut last = None;
        loop {
            let light = (
                relay_desktop::system_light(),
                relay_desktop::taskbar_light(),
            );
            if last.replace(light) != Some(light) && tx.send(light).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    rx
}

type CheckResult = Result<Option<update::Release>, String>;

/// A list nobody answers must not hold the keyboard.
const PICKER_TIMEOUT: Duration = Duration::from_secs(15);

/// How often to look for received clipboards that are too old.
const CLEANING: Duration = Duration::from_secs(30);

/// A forgotten prompt must not swallow a key much later.
const RECORD_TIMEOUT: Duration = Duration::from_secs(10);

/// The list of computers that can get the clipboard.
struct Choice {
    peers: Vec<Id>,
    /// Peer names in the same order, followed by "All computers" for multiple peers.
    items: Vec<String>,
    selected: usize,
    opened: Instant,
    /// Goes on while the list is open. The last phrase then plays to its end.
    sound: Option<HeldSound>,
}

/// A clipboard on its way to several computers, which get one notification.
struct Group {
    count: usize,
    waiting: HashSet<Id>,
    /// Names of those that took it.
    took: Vec<String>,
    /// Names of the others.
    missed: Vec<String>,
}

struct Session {
    outbox: Share,
    /// When old clipboards were last looked for.
    cleaned: Option<Instant>,
    /// Connected computers that take a clipboard.
    takers: HashSet<Id>,
    /// Computers that a clipboard is on its way to.
    sending: HashSet<Id>,
    /// The clipboards that went to more than one of them.
    groups: Vec<Group>,
    choice: Option<Choice>,
    /// Keys that a remote keyboard pressed for the list on screen.
    picked: BTreeSet<u16>,
    /// Modifiers held on a remote keyboard.
    held: Modifiers,
    /// The prompt for a shortcut in the settings window.
    recording: Option<(u64, Instant)>,
    notices: Vec<Notice>,
    clipboard: crate::clipboard::Clipboard,
    clipboard_peers: std::collections::HashSet<Id>,
    retry_network: Option<SystemTime>,
    last_scheduled_check: Option<SystemTime>,
    check: Option<JoinHandle<CheckResult>>,
    install: Option<JoinHandle<Result<Restart, String>>>,
    wake: SyncSender<()>,
    store: Store,
    router: Router,
    /// How many computers are made up. Nothing outside of Keywave changes then.
    demo: Option<usize>,
    mesh: Option<Network>,
    keyboard: Option<Keyboard>,
    pointer: Smoother,
    window: Option<Window>,
    taskbar_light: bool,
    dirty: bool,
    flash: Option<Flash>,
    /// The computer that the last popup showed.
    shown: Id,
    /// When to show the invitation to sponsor Keywave.
    invitation: Option<Instant>,
}

impl Session {
    fn status(&self) -> Status {
        use relay_desktop::UpdateStatus as TrayUpdate;

        let state = &self.router.state;
        Status {
            accent: state.preferences.accent_rgb(),
            light: state.is_light(),
            tray_light: if state.preferences.monochrome_tray {
                self.taskbar_light
            } else {
                state.preferences.is_light(self.taskbar_light)
            },
            monochrome_tray: state.preferences.monochrome_tray,
            language: state.preferences.language(),
            update_status: match state.runtime.update {
                UpdateStatus::Idle | UpdateStatus::Current => None,
                UpdateStatus::Checking => Some(TrayUpdate::Checking),
                UpdateStatus::Installing => Some(TrayUpdate::Installing),
                UpdateStatus::Available(_) => Some(TrayUpdate::Available),
                UpdateStatus::Failed(_) => Some(TrayUpdate::Failed),
            },
            update_notice: match &state.runtime.update {
                UpdateStatus::Available(release)
                    if self.store.profile.dismissed_update_popup.as_ref()
                        != Some(&release.version) =>
                {
                    Some(release.version.clone())
                }
                _ => None,
            },
            local: state.preferences.name.clone(),
            target: state.target_name().to_owned(),
            sending: self.router.sending().then_some(state.target),
            paused: self.mesh.is_none(),
            setup: self.store.profile.first_run,
            input_blocked: state.runtime.input_blocked,
            sound: state.preferences.sound,
            receiving: state
                .peers
                .iter()
                .find(|p| Some(p.id) == state.runtime.receiving)
                .map(|p| p.name.clone()),
            show_focus: state.preferences.show_focus,
            next: state.preferences.controls.next,
            home: state.preferences.controls.home,
            open_discovery: self.store.profile.discovery_key.is_open(),
            devices: state
                .peers
                .iter()
                .map(|p| Device {
                    id: p.id,
                    name: p.name.clone(),
                    os: p.os.clone(),
                    shortcut: state.preferences.controls.rule(p.id).shortcut,
                    availability: if p.ready && !state.can_send(p.id) {
                        Availability::ReceiveOnly
                    } else if p.ready {
                        Availability::Connected
                    } else if !p.online {
                        Availability::Offline
                    } else if p.trusted {
                        Availability::Waiting
                    } else {
                        Availability::Nearby
                    },
                })
                .collect(),
        }
    }

    fn new(store: Store, wake: SyncSender<()>) -> Self {
        let router = Router::new(Snapshot {
            preferences: store.profile.preferences.clone(),
            local: [0; 32],
            target: [0; 32],
            announced_name: String::new(),
            peers: store.profile.offline_peers(),
            layout: store.profile.layout.clone(),
            runtime: Default::default(),
            notice: None,
        });
        Self {
            outbox: Share::start(wake.clone(), store.dir()),
            cleaned: None,
            takers: HashSet::new(),
            sending: HashSet::new(),
            groups: vec![],
            choice: None,
            picked: BTreeSet::new(),
            held: Modifiers::default(),
            recording: None,
            notices: vec![],
            clipboard: Default::default(),
            clipboard_peers: Default::default(),
            retry_network: None,
            last_scheduled_check: None,
            check: None,
            install: None,
            wake,
            store,
            router,
            demo: None,
            mesh: None,
            keyboard: None,
            pointer: Default::default(),
            window: None,
            taskbar_light: false,
            dirty: true,
            flash: None,
            shown: [0; 32],
            invitation: None,
        }
    }

    fn remember_first_use(&mut self, now: SystemTime) {
        if self.store.profile.first_used.is_none() {
            let mut profile = self.store.profile.clone();
            profile.first_used = Some(seconds(now));
            // Without it the week starts next time.
            let _ = self.store.commit(profile);
        }
    }

    /// Ask for support once, on the first switch from here after a week.
    fn invite(&mut self, now: SystemTime) {
        let profile = &self.store.profile;
        let week = |start| seconds(now).saturating_sub(start) >= WEEK.as_secs();
        if profile.invited || !profile.first_used.is_some_and(week) || !self.router.sending() {
            return;
        }
        let mut profile = profile.clone();
        profile.invited = true;
        // Never ask without a note of it, or the next switch would ask again.
        if self.store.commit(profile).is_ok() {
            let popup = self.router.state.preferences.duration_ms;
            let popup = Duration::from_millis(popup.into());
            self.invitation = Some(Instant::now() + popup + APPLAUSE);
        }
    }

    fn connect(&mut self) {
        let retrying = self.retry_network.is_some();
        // Disarm before retiring the old mesh. No key, focus or discovery
        // events from the previous group can survive this transition.
        self.retry_network = None;
        self.clipboard.route(None);
        self.clipboard_peers.clear();
        self.forget_transfers();
        self.keyboard = None;
        self.pointer = Default::default();
        self.mesh = None;
        self.flash = None;
        self.dirty = true;
        let profile = &self.store.profile;
        self.router.state.runtime.permissions =
            relay_keyboard::diagnostics(&profile.preferences.controls.options());
        if profile.first_run || profile.paused {
            self.disarm();
            return;
        }
        let controls = &profile.preferences.controls;
        let keyboard = match Keyboard::start_with(controls.options()) {
            Ok(k) => k,
            Err(e) => return self.stop(e),
        };
        let ids = profile.trusted.iter().map(|(id, _)| *id).collect();
        let mesh = if let Some(count) = self.demo {
            Ok(Network::Demo(Demo::start(count, profile)))
        } else {
            Mesh::start_with(
                profile.secret,
                profile.preferences.name.clone(),
                ids,
                &profile.discovery_key,
                controls
                    .rules
                    .iter()
                    .filter(|(_, r)| !r.receive)
                    .map(|(id, _)| *id)
                    .collect(),
                controls
                    .rules
                    .iter()
                    .filter(|(_, r)| r.clipboard)
                    .map(|(id, _)| *id)
                    .collect(),
                controls
                    .rules
                    .iter()
                    .filter(|(_, r)| r.clipboard_files && r.clipboard)
                    .map(|(id, _)| *id)
                    .collect(),
            )
            .map(Network::Mesh)
        };
        let mesh = match mesh {
            Ok(m) => m,
            Err(e) => {
                self.disarm();
                self.router.state.notice = Some(format!("Sharing paused. {e}"));
                self.retry_network = Some(SystemTime::now() + Duration::from_secs(15));
                if self.window.is_none() && !retrying {
                    self.open();
                }
                return;
            }
        };
        let previous = &mut self.router.state.runtime;
        let runtime = keywave::Runtime {
            update: std::mem::take(&mut previous.update),
            check_id: previous.check_id,
            permissions: std::mem::take(&mut previous.permissions),
            system_light: previous.system_light,
            ..Default::default()
        };
        self.router = Router::new(Snapshot {
            preferences: profile.preferences.clone(),
            local: mesh.id(),
            target: mesh.id(),
            announced_name: String::new(),
            runtime,
            notice: None,
            peers: profile.offline_peers(),
            layout: profile.layout.clone(),
        });
        keyboard.wake_on_input(self.wake.clone());
        if let Some(mesh) = mesh.mesh() {
            mesh.wake_on_input(self.wake.clone());
        }
        self.mesh = Some(mesh);
        self.keyboard = Some(keyboard);
    }

    fn disarm(&mut self) {
        self.retry_network = None;
        self.clipboard.route(None);
        self.clipboard_peers.clear();
        self.forget_transfers();
        self.keyboard = None;
        self.pointer = Default::default();
        self.mesh = None;
        let state = &mut self.router.state;
        state.target = state.local;
        state.runtime.paused = true;
        state.runtime.input_blocked = false;
        state.runtime.receiving = None;
        state.notice = None;
        self.dirty = true;
        state.peers.retain(|p| p.trusted);
        for p in &mut state.peers {
            p.ready = false;
            p.online = false;
        }
        self.flash = None;
    }

    fn stop(&mut self, reason: String) {
        self.disarm();
        #[cfg(target_os = "macos")]
        if reason == relay_keyboard::PERMISSIONS {
            self.router.state.runtime.input_blocked = true;
            self.command(Command::CheckAccess);
            self.open();
            return;
        }
        self.router.state.notice = Some(format!("Sharing paused. {reason}"));
        self.open();
    }

    fn open(&mut self) {
        self.open_at(Page::Current);
    }

    fn open_at(&mut self, page: Page) {
        self.dirty = true;
        if self.window.as_mut().is_none_or(Window::exited) {
            match Window::open(page) {
                Ok(window) => self.window = Some(window),
                Err(error) => self.router.state.notice = Some(error.to_string()),
            }
        } else if let Some(window) = &mut self.window {
            window.show(page);
        }
    }

    fn set_feedback(&mut self, change: impl FnOnce(&mut Preferences)) {
        // Only the welcome screen can complete setup. Menu changes must also
        // leave the current input route and login registration alone.
        if self.store.profile.first_run {
            return;
        }
        let mut profile = self.store.profile.clone();
        change(&mut profile.preferences);
        if profile.preferences == self.store.profile.preferences {
            return;
        }
        if self.save(profile) {
            self.router.state.preferences = self.store.profile.preferences.clone();
        } else {
            self.open();
        }
    }

    fn sync_startup(&mut self) {
        if self.demo.is_some() {
            return;
        }
        if let Err(error) = crate::startup::sync(self.store.profile.preferences.start_at_login) {
            let notice = self.router.state.notice.get_or_insert_default();
            if !notice.is_empty() {
                notice.push(' ');
            }
            notice.push_str(&format!("Could not update login startup. {error}"));
            self.dirty = true;
        }
    }

    fn schedule_update_check(&mut self, now: SystemTime, check: fn() -> CheckResult) {
        if self.demo.is_some() {
            return;
        }
        // Count sleep toward the interval. A long sleep or a clock correction
        // can trigger one check, never a burst of overdue requests.
        if let Some(last) = self.last_scheduled_check
            && now
                .duration_since(last)
                .is_ok_and(|elapsed| elapsed < UPDATE_INTERVAL)
        {
            return;
        }
        self.last_scheduled_check = Some(now);
        if self.install.is_none() && self.check.is_none() {
            self.check = thread::Builder::new().spawn(check).ok();
        }
    }

    fn collect_check(&mut self) {
        let result = self
            .check
            .take()
            .unwrap()
            .join()
            .unwrap_or_else(|_| Err("Update worker stopped.".into()));
        self.finish_check(result);
    }

    fn finish_check(&mut self, result: CheckResult) {
        // Only an explicit request sets Checking and opens the update page.
        // A failed refresh must not discard a previously discovered release.
        let status = &mut self.router.state.runtime.update;
        let manual = matches!(status, UpdateStatus::Checking);
        let next = match result {
            Ok(Some(release)) => UpdateStatus::Available(release),
            Ok(None) if !matches!(status, UpdateStatus::Idle) => UpdateStatus::Current,
            Err(error) if manual => UpdateStatus::Failed(error),
            _ => return,
        };
        if *status != next {
            *status = next;
            self.dirty = true;
        }
    }

    fn dismiss_update(&mut self, version: String, popup_only: bool) {
        // A click on an old notification must not silence a new release.
        let UpdateStatus::Available(release) = &self.router.state.runtime.update else {
            return;
        };
        if release.version != version {
            return;
        }
        let mut profile = self.store.profile.clone();
        if !popup_only {
            profile.dismissed_update = Some(version.clone());
        }
        profile.dismissed_update_popup = Some(version);
        self.save(profile);
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::CheckUpdate => {
                self.dirty = true;
                let runtime = &mut self.router.state.runtime;
                runtime.check_id += 1;
                if self.demo.is_some() {
                    runtime.update = UpdateStatus::Current;
                } else if self.install.is_none() {
                    // Promote a check already in progress instead of sending
                    // a second request to GitHub.
                    runtime.update = UpdateStatus::Checking;
                    self.check
                        .get_or_insert_with(|| thread::spawn(update::check));
                }
            }
            Command::DismissUpdate(version) => self.dismiss_update(version, false),
            Command::InstallUpdate(version) => {
                let runtime = &mut self.router.state.runtime;
                if let UpdateStatus::Available(release) = &runtime.update
                    && release.version == version
                    && release.obstacle.is_none()
                    && self.install.is_none()
                {
                    let release = release.clone();
                    // Ignore any in-flight refresh. Installation independently
                    // revalidates the exact version the user approved.
                    self.check = None;
                    runtime.update = UpdateStatus::Installing;
                    self.install = Some(thread::spawn(move || update::install(&release)));
                    self.dirty = true;
                }
            }
            Command::Pause => {
                self.disarm();
                let mut profile = self.store.profile.clone();
                profile.paused = true;
                if !self.save(profile) {
                    // A disk error must never let a key change silently undo Pause.
                    self.store.profile.paused = true;
                }
            }
            Command::CheckAccess => {
                self.router.state.runtime.permissions =
                    relay_keyboard::diagnostics(&self.store.profile.preferences.controls.options());
                self.dirty = true;
            }
            Command::Retry => {
                if self.store.profile.paused {
                    let mut profile = self.store.profile.clone();
                    profile.paused = false;
                    if !self.save(profile) {
                        return;
                    }
                }
                self.connect();
                if self.router.state.runtime.input_blocked {
                    self.router.state.notice = Some("Sharing is still paused. Quit and reopen Keywave after enabling both permissions.".into());
                }
                self.sync_startup();
            }
            Command::RequestDiscoveryKey => {
                self.reply(DiscoveryReply::Current(
                    self.store.profile.discovery_key.clone(),
                ));
            }
            Command::SetDiscoveryKey(key) => self.change_key(key),
            Command::RegenerateDiscoveryKey => {
                match DiscoveryKey::generate() {
                    Ok(key) => self.change_key(key),
                    Err(error) => self.reply(DiscoveryReply::Error(error)),
                };
            }
            Command::Record(number) => self.record(number),
            Command::StopRecording => self.recorded(None),
            Command::Preview(p) => {
                if p.validate().is_ok() {
                    self.preview(self.router.state.local, &p);
                }
            }
            Command::Save(mut p) => {
                p.name = p.name.trim().to_string();
                if p.validate().is_err() {
                    return;
                }
                let mut profile = self.store.profile.clone();
                let setup = profile.first_run;
                profile.first_run = false;
                profile.preferences = p.clone();
                if self.save(profile) {
                    let reconnect = self.router.state.preferences.controls != p.controls;
                    self.router.state.preferences = p.clone();
                    if setup || (reconnect && self.mesh.is_some()) {
                        self.connect();
                    } else if let Some(mesh) = &self.mesh {
                        mesh.rename(p.name);
                    }
                    self.sync_startup();
                }
            }
            Command::Arrange(id, beside, side) => {
                // Without the network this computer does not know its own id.
                if self.mesh.is_some()
                    && let Some(layout) = self.router.state.arranged(id, beside, side)
                {
                    self.arrange(layout, None);
                }
            }
            Command::Space(margin) => {
                if self.mesh.is_some()
                    && let Some(layout) = self.router.state.spaced(margin)
                {
                    self.arrange(layout, None);
                }
            }
            Command::Trust(id, trust) => self.trust(id, trust, true),
            Command::PairOutbound(id) => self.trust(id, true, false),
        }
    }

    /// Take over a layout and pass it on, but not back to its sender.
    fn arrange(&mut self, layout: Layout, sender: Option<Id>) {
        let mut profile = self.store.profile.clone();
        profile.layout = layout.clone();
        if !self.save(profile) {
            return;
        }
        if let Some(mesh) = &self.mesh {
            let peers = self.router.state.peers.iter();
            for peer in peers.filter(|p| p.ready && Some(p.id) != sender) {
                mesh.arrange(peer.id, &layout);
            }
        }
        self.router.state.layout = layout;
    }

    fn reply(&self, reply: DiscoveryReply) {
        if let Some(window) = &self.window {
            window.discovery(reply);
        }
    }

    fn change_key(&mut self, key: DiscoveryKey) {
        if self.store.profile.discovery_key != key {
            let mut profile = self.store.profile.clone();
            profile.discovery_key = key.clone();
            if self.store.commit(profile).is_err() {
                return self.reply(DiscoveryReply::Error(
                    "Could not save the Discovery Key. The previous key is still active.".into(),
                ));
            }
            self.connect();
        }
        self.reply(DiscoveryReply::Changed(key));
    }

    fn save(&mut self, profile: crate::config::Profile) -> bool {
        self.dirty = true;
        if let Err(error) = self.store.commit(profile) {
            self.router.state.notice = Some(format!("Changes were not saved. {error}"));
            return false;
        }
        if self.mesh.is_some() {
            self.router.state.notice = None;
        }
        true
    }

    fn trust(&mut self, id: Id, trust: bool, receive: bool) {
        let Some(peer) = self.router.state.peers.iter().find(|p| p.id == id) else {
            return;
        };
        if peer.trusted == trust || (trust && !peer.online) {
            return;
        }
        let mut profile = self.store.profile.clone();
        let controls = &mut profile.preferences.controls;
        controls.set_rule(
            id,
            keywave::Rule {
                receive,
                ..Default::default()
            },
        );
        controls.order.retain(|peer| *peer != id);
        profile.trusted.retain(|(key, _)| *key != id);
        profile.last_connected.retain(|(key, _)| *key != id);
        profile.peer_os.retain(|(key, _)| *key != id);
        if trust {
            profile.trusted.push((id, peer.name.clone()));
        }
        if !self.save(profile) {
            return;
        }
        if let Some(mesh) = &self.mesh {
            mesh.approve(id, trust, receive);
        }
        let reset = self
            .router
            .state
            .preferences
            .controls
            .rule(id)
            .shortcut
            .is_some();
        self.router.state.preferences = self.store.profile.preferences.clone();
        if reset && self.mesh.is_some() {
            return self.connect();
        }
        if !trust {
            self.forget_clipboard_peer(id);
            self.router.state.peers.retain(|p| p.id != id);
            let actions = self.router.lost(id);
            self.apply(actions);
        }
    }

    fn forget_clipboard_peer(&mut self, id: Id) {
        self.clipboard_peers.remove(&id);
        if self
            .router
            .clipboard_route()
            .is_some_and(|(peer, ..)| peer == id)
        {
            self.clipboard.route(None);
        }
    }

    fn network(&mut self, event: Event) {
        let actions = match event {
            Event::Received(sender, relay_links::Packet::Clipboard { counter, chunk }) => {
                self.clipboard.receive(sender, counter, chunk);
                return;
            }
            Event::Handoff(sender, counter, content) => {
                if let Some(token) = self.clipboard.accept(sender, counter) {
                    match content {
                        Content::Text(text) => self.clipboard.write(text),
                        other => self.outbox.save(
                            self.peer_name(sender),
                            other,
                            self.router.state.preferences.clipboard_folder(),
                            Some(token),
                        ),
                    }
                }
                return;
            }
            Event::Transfer(sender, content) => {
                let from = self.peer_name(sender);
                let folder = self.router.state.preferences.clipboard_folder();
                self.outbox.save(from, content, folder, None);
                return;
            }
            Event::Sent(id, accepted) => {
                self.sending.remove(&id);
                self.sent(id, accepted);
                return;
            }
            Event::Layout(sender, layout) => {
                if layout.newer_than(&self.router.state.layout) {
                    self.arrange(layout, Some(sender));
                }
                return;
            }
            Event::Received(sender, packet) => self.router.receive(sender, packet),
            Event::Discovery(issue) => {
                self.router.state.runtime.discovery_issue = issue;
                self.dirty = true;
                return;
            }
            Event::Incompatible => {
                self.router.state.runtime.incompatible = true;
                self.dirty = true;
                return;
            }
            Event::Error(e) => {
                self.stop(e);
                self.retry_network = Some(SystemTime::now() + Duration::from_secs(5));
                return;
            }
            Event::Gone(id) => {
                self.forget_clipboard_peer(id);
                self.leave(id);
                self.dirty = true;
                self.router.state.peers.retain_mut(|p| {
                    if p.id == id {
                        p.online = false;
                        p.trusted
                    } else {
                        true
                    }
                });
                self.router.lost(id)
            }
            Event::Peer {
                id,
                name,
                os,
                trusted,
                ready,
                receive_only,
                clipboard,
                transfer,
            } => {
                if transfer {
                    self.takers.insert(id);
                } else {
                    self.leave(id);
                }
                if clipboard && ready {
                    self.clipboard_peers.insert(id);
                } else {
                    self.forget_clipboard_peer(id);
                }
                self.router
                    .state
                    .runtime
                    .receive_only
                    .retain(|who| *who != id);
                if ready && receive_only {
                    self.router.state.runtime.receive_only.push(id);
                }
                self.dirty = true;
                let peers = &mut self.router.state.peers;
                let previously_ready = peers.iter().any(|p| p.id == id && p.ready);
                peers.retain(|p| p.id != id);
                peers.push(Computer {
                    id,
                    name,
                    os,
                    trusted,
                    ready,
                    online: true,
                });
                peers.sort_by_cached_key(|p| (!p.ready, !p.online, p.name.to_lowercase(), p.id));
                if ready && !previously_ready {
                    let mut profile = self.store.profile.clone();
                    if let Some((_, saved)) = profile.trusted.iter_mut().find(|(who, _)| *who == id)
                    {
                        let peer = peers.iter().find(|p| p.id == id).unwrap();
                        saved.clone_from(&peer.name);
                        profile.peer_os.retain(|(who, _)| *who != id);
                        if let Some(os) = &peer.os {
                            profile.peer_os.push((id, os.clone()));
                        }
                        let time = seconds(SystemTime::now());
                        profile.last_connected.retain(|(who, _)| *who != id);
                        profile.last_connected.push((id, time));
                        if let Err(error) = self.store.commit(profile) {
                            self.router.state.notice =
                                Some(format!("Could not remember connection time. {error}"));
                        }
                    }
                    // The older layout of the two gives way.
                    if let Some(mesh) = &self.mesh {
                        mesh.arrange(id, &self.router.state.layout);
                    }
                    self.router.joined(id)
                } else if !ready && previously_ready {
                    self.router.lost(id)
                } else {
                    vec![]
                }
            }
        };
        self.apply(actions);
    }

    fn peer_name(&self, id: Id) -> String {
        let peer = self.router.state.peers.iter().find(|p| p.id == id);
        peer.map(|p| p.name.clone()).unwrap_or_default()
    }

    fn notify(&mut self, title: String, text: &str, badge: Badge) {
        self.dirty = true;
        self.notices.push(Notice {
            title,
            text: text.into(),
            badge,
        });
    }

    /// Delete received clipboards that are too old, if the user wants to.
    fn clean(&mut self) {
        if let Some(expiry) = self.router.state.preferences.clipboard_expiry
            && self.cleaned.is_none_or(|at| at.elapsed() > CLEANING)
        {
            self.cleaned = Some(Instant::now());
            self.outbox.clean(expiry.duration());
        }
    }

    fn not_sent(&mut self, reason: &str) {
        self.notify(tr("Clipboard not sent").into(), reason, Badge::Failed);
    }

    fn sent(&mut self, id: Id, accepted: bool) {
        let name = self.peer_name(id);
        let mut groups = self.groups.iter();
        let Some(at) = groups.position(|group| group.waiting.contains(&id)) else {
            return self.tell_sent(name, accepted);
        };
        let group = &mut self.groups[at];
        group.waiting.remove(&id);
        if accepted {
            group.took.push(name);
        } else {
            group.missed.push(name);
        }
        if !group.waiting.is_empty() {
            return;
        }
        let group = self.groups.remove(at);
        for (names, accepted) in [(group.took, true), (group.missed, false)] {
            if names.len() == group.count {
                self.tell_sent(tr("All computers").into(), accepted);
            } else if !names.is_empty() {
                self.tell_sent(names.join(", "), accepted);
            }
        }
    }

    fn tell_sent(&mut self, who: String, accepted: bool) {
        if accepted {
            self.notify(who, "Clipboard sent", Badge::Sent);
        } else {
            self.notify(who, "Clipboard not sent", Badge::Failed);
        }
    }

    /// This computer can't take a clipboard any more.
    fn leave(&mut self, id: Id) {
        self.takers.remove(&id);
        if self.sending.remove(&id) {
            self.sent(id, false);
        }
        if self.choice.as_ref().is_some_and(|c| c.peers.contains(&id)) {
            self.close_picker();
        }
    }

    fn forget_transfers(&mut self) {
        self.close_picker();
        self.picked.clear();
        self.held = Modifiers::default();
        self.takers.clear();
        for id in std::mem::take(&mut self.sending) {
            self.sent(id, false);
        }
    }

    /// Ask who gets the clipboard. With the list already open, move on to
    /// the next computer.
    fn share(&mut self) {
        if self.choice.is_some() {
            return self.pick(Pick::Next);
        }
        let state = &self.router.state;
        let controls = &state.preferences.controls;
        let mut peers: Vec<_> = (state.peers.iter())
            .filter(|p| p.ready && self.takers.contains(&p.id) && controls.sends_to(p.id))
            .map(|p| (p.id, p.name.clone()))
            .collect();
        if peers.is_empty() {
            return self.not_sent("No computer can receive it now.");
        }
        if let Some(keyboard) = &mut self.keyboard
            && let Err(error) = keyboard.set_picking(true)
        {
            return self.not_sent(&error);
        }
        peers.sort_by_cached_key(|(id, name)| (name.to_lowercase(), *id));
        let (peers, mut items): (Vec<_>, Vec<_>) = peers.into_iter().unzip();
        if peers.len() > 1 {
            items.push(tr("All computers").into());
        }
        self.dirty = true;
        let p = &state.preferences;
        let sound = p.sound.then(|| hold_sound(p.vibe, p.volume)).flatten();
        self.choice = Some(Choice {
            sound,
            selected: items.len() - 1,
            items,
            peers,
            opened: Instant::now(),
        });
    }

    fn send(&mut self, peers: Vec<Id>) {
        if self.demo.is_some() {
            // The real clipboard is nobody's business here.
            let content = Content::Text(String::new().into());
            self.shared(Outcome::Read(peers, Ok(content)));
        } else {
            self.outbox.read(peers);
        }
    }

    fn picker(&self) -> Option<Picker> {
        let choice = self.choice.as_ref()?;
        let state = &self.router.state;
        let p = &state.preferences;
        let systems = choice.peers.iter().map(|id| {
            let peer = state.peers.iter().find(|peer| peer.id == *id);
            peer.and_then(|peer| peer.os.clone())
        });
        Some(Picker {
            systems: systems.collect(),
            here: (p.name.clone(), Some(std::env::consts::OS.into())),
            look: p.look,
            highlight: p.highlight,
            title: tr("Send clipboard to").into(),
            items: choice.items.clone(),
            selected: choice.selected,
            accent: p.accent_rgb(),
            light: state.is_light(),
            size: p.overlay_size,
            sound: choice.sound.as_ref().map(|held| held.sound().clone()),
        })
    }

    fn pick(&mut self, pick: Pick) {
        let Some(choice) = &mut self.choice else {
            return;
        };
        let count = choice.items.len();
        self.dirty = true;
        match pick {
            Pick::Next => choice.selected = (choice.selected + 1) % count,
            Pick::Previous => choice.selected = (choice.selected + count - 1) % count,
            Pick::Item(item) if usize::from(item) >= count => return,
            Pick::Item(item) => choice.selected = item.into(),
            Pick::Confirm => {}
            Pick::Cancel => return self.close_picker(),
        }
        choice.opened = Instant::now();
        if matches!(pick, Pick::Confirm | Pick::Item(_)) {
            let peers = match choice.peers.get(choice.selected) {
                Some(id) => vec![*id],
                None => choice.peers.clone(),
            };
            self.close_picker();
            self.send(peers);
        }
    }

    fn close_picker(&mut self) {
        if self.choice.take().is_some() {
            self.dirty = true;
            if let Some(keyboard) = &mut self.keyboard {
                let _ = keyboard.set_picking(false);
            }
        }
    }

    /// Wait for a shortcut from this keyboard or the one in control.
    fn record(&mut self, number: u64) {
        self.recorded(None);
        self.close_picker();
        self.recording = Some((number, Instant::now()));
        match &mut self.keyboard {
            Some(keyboard) => keyboard.set_recording(true),
            None => self.recorded(None),
        }
    }

    /// Answer the prompt for a shortcut, if it is still open.
    fn recorded(&mut self, shortcut: Option<Shortcut>) {
        if let Some((number, _)) = self.recording.take() {
            if let Some(keyboard) = &mut self.keyboard {
                keyboard.set_recording(false);
            }
            let shortcut = shortcut.filter(|shortcut| !shortcut.is_escape());
            self.router.state.runtime.recorded = Some((number, shortcut));
            self.dirty = true;
        }
    }

    /// Whether a key from the computer in control is for Keywave. The computer
    /// in use sends its own clipboard, wherever its keyboard is.
    fn take_remote_key(&mut self, code: u16, down: bool) -> bool {
        self.held.key(code, down);
        if !down {
            return self.picked.remove(&code);
        }
        if self.picked.contains(&code) {
            return true;
        }
        let options = self.router.state.preferences.controls.options();
        if self.recording.is_some()
            && let Some(shortcut) = Shortcut::new(code, self.held)
        {
            self.recorded(Some(shortcut));
        } else if self.choice.is_some()
            && let Some(pick) = options.pick(code, self.held)
        {
            self.pick(pick);
        } else if options.is_share(code, self.held) {
            self.share();
        } else if self.choice.is_none() {
            return false;
        } else {
            // Clicks and movement leave the list alone. A modifier can start
            // the shortcut again.
            if !relay_keyboard::is_button(code) && !Modifiers::is_key(code) {
                self.close_picker();
            }
            return false;
        }
        if !self.held.is_empty()
            && let Some(keyboard) = &self.keyboard
        {
            keyboard.hide_menu();
        }
        self.picked.insert(code);
        true
    }

    fn shared(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Read(peers, Ok(content)) => {
                let count = peers.len();
                let (busy, free): (Vec<_>, Vec<_>) =
                    (peers.into_iter()).partition(|id| self.sending.contains(id));
                if !busy.is_empty() {
                    self.not_sent("The previous one is still on its way.");
                }
                if free.len() > 1 {
                    self.groups.push(Group {
                        count,
                        waiting: free.iter().copied().collect(),
                        took: vec![],
                        missed: vec![],
                    });
                }
                for id in free {
                    if (self.mesh.as_ref()).is_some_and(|mesh| mesh.transfer(id, &content)) {
                        self.sending.insert(id);
                    } else {
                        self.sent(id, false);
                    }
                }
            }
            Outcome::Read(_, Err(reason)) => self.not_sent(reason),
            Outcome::Saved { from, result } => match result {
                Ok(paths) => {
                    let mut name = paths
                        .first()
                        .and_then(|path| path.file_name())
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    if paths.len() > 1 {
                        name.push_str(&format!(" (+{})", paths.len() - 1));
                    }
                    self.notify(from, &name, Badge::Received);
                }
                Err(_) => self.notify(from, "Could not save the clipboard", Badge::Failed),
            },
            Outcome::Unopened(folder) => {
                let title = tr("Could not open the folder.").into();
                self.notify(title, &folder.to_string_lossy(), Badge::Failed);
            }
        }
    }

    fn sync_clipboard(&mut self) {
        self.clipboard.route(
            self.router
                .clipboard_route()
                .filter(|(peer, _, _)| self.clipboard_peers.contains(peer)),
        );
    }

    /// Show a switch to `target` from the computer before it.
    fn preview(&mut self, target: Id, p: &Preferences) {
        let ids = self.router.state.sharing();
        let at = ids.iter().position(|&id| id == target).unwrap_or(0);
        self.shown = ids[(at + ids.len() - 1) % ids.len()];
        self.feedback(target, p, false);
    }

    /// Show `target` among the other computers, or `alone` with the wave inside
    /// its tile.
    fn feedback(&mut self, target: Id, p: &Preferences, alone: bool) {
        self.dirty = true;
        let state = &self.router.state;
        // This one was the last on screen too, such as after a restart. The
        // control still comes from the computer with the keyboard.
        let from = match state.runtime.receiving {
            Some(sender) if self.shown == target => sender,
            _ => self.shown,
        };
        let mut row = row(state, from, target);
        self.shown = target;
        if target == self.router.state.local {
            // A preview may have another name than the saved one.
            row.computers[row.to].0.clone_from(&p.name);
        }
        if alone {
            row = Row {
                computers: vec![row.computers.swap_remove(row.to)],
                cells: vec![row.cells[row.to]],
                from: 0,
                to: 0,
                ..row
            };
        }
        let name = row.computers[row.to].0.clone();
        let sound = (p.sound)
            .then(|| relay_keyboard::play_sound(p.vibe, p.volume))
            .flatten();
        self.flash = Some(Flash {
            name,
            accent: p.accent_rgb(),
            light: p.is_light(self.router.state.runtime.system_light),
            duration_ms: p.duration_ms,
            sound,
            vibe: p.vibe,
            look: p.look,
            highlight: p.highlight,
            size: p.overlay_size,
            row,
        });
    }

    fn inject(&mut self, send: impl FnOnce(&mut Keyboard) -> Result<(), String>) {
        if let Some(keyboard) = &mut self.keyboard
            && let Err(e) = send(keyboard)
        {
            self.stop(e);
        }
    }

    /// Complete remote movement before anything that depends on its end point.
    fn settle_pointer(&mut self) {
        if let Some((dx, dy)) = self.pointer.flush() {
            self.inject(|k| k.motion(dx, dy));
        }
    }

    fn move_pointer(&mut self) {
        if let Some((dx, dy)) = self.pointer.step(Instant::now()) {
            self.inject(|k| k.motion(dx, dy));
        }
    }

    fn apply(&mut self, actions: Vec<Effect>) {
        for action in actions {
            match action {
                Effect::Route(redirect) => {
                    self.dirty = true;
                    self.close_picker();
                    self.picked.clear();
                    self.held = Modifiers::default();
                    self.sync_clipboard();
                    self.settle_pointer();
                    let Some(keyboard) = &mut self.keyboard else {
                        return;
                    };
                    keyboard.release_all();
                    keyboard.set_receiving(self.router.state.runtime.receiving.is_some());
                    // In a demo the keyboard and the mouse stay here.
                    if self.demo.is_none()
                        && let Err(e) = keyboard.set_remote(redirect)
                    {
                        return self.stop(e);
                    }
                }
                Effect::Inject(code, down) if self.take_remote_key(code, down) => {}
                Effect::Inject(code, down) => {
                    self.settle_pointer();
                    self.inject(|k| k.inject(code, down));
                }
                Effect::Motion(dx, dy) => self.pointer.push(Instant::now(), dx, dy),
                Effect::Scroll(dx, dy) => {
                    self.settle_pointer();
                    self.inject(|k| k.scroll(dx, dy));
                }
                Effect::Send(id, packet) => {
                    if let Some(mesh) = &self.mesh
                        && !mesh.send(id, packet)
                        && id == self.router.state.target
                    {
                        let cleanup = self.router.lost(id);
                        self.apply(cleanup);
                        return;
                    }
                }
                Effect::Feedback | Effect::Home => {
                    let alone = action == Effect::Home;
                    let target = self.router.state.target;
                    self.feedback(target, &self.router.state.preferences.clone(), alone);
                    self.invite(SystemTime::now());
                }
            }
        }
    }
}

/// Since 1970.
fn seconds(time: SystemTime) -> u64 {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// The computers for the switch popup, in the order of their places. The one
/// with the keyboard is there even if this one can't switch to it.
fn row(state: &Snapshot, from: Id, target: Id) -> Row {
    let mut ids = state.sharing();
    if !ids.contains(&target) {
        ids.push(target);
    }
    let places = state.places();
    let cells = ids.iter().map(|who| {
        let place = places.iter().find(|(id, _)| id == who);
        // One that this computer doesn't trust has no place yet.
        place.map_or([places.len() as i32, 0], |(_, cell)| *cell)
    });
    let cells = cells.collect();
    let to = ids.iter().position(|&id| id == target).unwrap();
    // The computer that the light leaves may be gone.
    let from = [from, state.local].map(|who| ids.iter().position(|&id| id == who));
    let from = from[0].or(from[1]).unwrap_or(0);
    let computers = ids.into_iter().map(|id| {
        let peer = state.peers.iter().find(|peer| peer.id == id);
        if id == state.local {
            (
                state.preferences.name.clone(),
                Some(std::env::consts::OS.into()),
            )
        } else if id == state.target {
            (
                state.target_name().to_owned(),
                peer.and_then(|peer| peer.os.clone()),
            )
        } else {
            peer.map_or_else(Default::default, |peer| {
                (peer.name.clone(), peer.os.clone())
            })
        }
    });
    Row {
        computers: computers.collect(),
        cells,
        margin: state.layout.margin,
        from,
        to,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use keywave::Rule;
    use relay_links::Packet;

    fn fixture() -> (tempfile::TempDir, Session) {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        store.profile.first_run = false;
        let (wake, _) = mpsc::sync_channel(1);
        (dir, Session::new(store, wake))
    }

    #[test]
    fn popup_row_follows_the_shortcut_and_keeps_a_target_out_of_reach() {
        let (_dir, mut app) = fixture();
        let (local, near, far, gone) = ([5; 32], [1; 32], [2; 32], [9; 32]);
        let state = &mut app.router.state;
        state.local = local;
        state.target = local;
        state.preferences.name = "Desk".into();
        for (id, name) in [(near, "Studio"), (far, "Zenith")] {
            state.peers.push(Computer {
                id,
                name: name.into(),
                os: Some("macos".into()),
                trusted: true,
                online: true,
                ready: true,
            });
        }
        let names = |row: &Row| -> Vec<String> {
            row.computers.iter().map(|(name, _)| name.clone()).collect()
        };
        let ids = state.cycle();
        let shown = row(state, ids[1], ids[2]);
        assert_eq!((shown.from, shown.to), (1, 2));
        assert_eq!(names(&shown), ["Desk", "Studio", "Zenith"]);
        assert_eq!(shown.computers[1].1.as_deref(), Some("macos"));
        // The light comes from here if its last computer left.
        assert_eq!(row(state, gone, near).from, 0);
        // Another computer can switch to one that this one cannot see.
        state.target = gone;
        state.announced_name = "Orion".into();
        let shown = row(state, near, gone);
        assert_eq!((shown.from, shown.to), (1, 3));
        assert_eq!(shown.computers[3], ("Orion".to_owned(), None));
    }

    #[test]
    fn popup_shows_the_computer_that_takes_or_gives_control() {
        let (_dir, mut app) = fixture();
        let (local, pc) = ([5; 32], [1; 32]);
        let state = &mut app.router.state;
        (state.local, state.target) = (local, local);
        state.preferences.name = "MacBook".into();
        state.peers.push(Computer {
            id: pc,
            name: "Tower".into(),
            os: Some("windows".into()),
            trusted: true,
            online: true,
            ready: true,
        });
        // It controls this one, and accepts no input itself.
        state.runtime.receive_only.push(pc);
        app.shown = local;
        app.router = Router::new(app.router.state.clone());
        assert_eq!(app.router.state.cycle(), [local]);
        let mut switch = |counter, target, name: &str| {
            let name = name.into();
            let packet = Packet::Focus {
                counter,
                target,
                name,
                home: false,
            };
            let actions = app.router.receive(pc, packet);
            assert!(actions.iter().any(|a| matches!(a, Effect::Feedback)));
            app.feedback(target, &app.router.state.preferences.clone(), false);
            let row = app.flash.take().unwrap().row;
            assert_eq!(row.computers[0].0, "MacBook");
            let tower = ("Tower".to_owned(), Some("windows".to_owned()));
            assert_eq!(row.computers[1..], [tower]);
            (row.from, row.to)
        };
        // The first switch after a start, then back and again.
        assert_eq!(switch(1, local, "MacBook"), (1, 0));
        assert_eq!(switch(2, pc, "Tower"), (0, 1));
        assert_eq!(switch(3, local, "MacBook"), (1, 0));
        // A return home shows only that computer.
        let home = Packet::Focus {
            counter: 4,
            target: pc,
            name: "Tower".into(),
            home: true,
        };
        let actions = app.router.receive(pc, home);
        assert!(actions.contains(&Effect::Home));
        app.feedback(pc, &app.router.state.preferences.clone(), true);
        let row = app.flash.take().unwrap().row;
        let tower = ("Tower".to_owned(), Some("windows".to_owned()));
        assert_eq!((row.computers, row.from, row.to), (vec![tower], 0, 0));
        assert_eq!(row.cells.len(), 1);
        // Neither one controls the other.
        let state = &mut app.router.state;
        let rule = keywave::Rule {
            receive: false,
            ..Default::default()
        };
        state.preferences.controls.set_rule(pc, rule);
        assert_eq!(state.sharing(), [local]);
    }

    #[test]
    fn the_latest_layout_wins_and_sorts_the_popup() {
        let (dir, mut app) = fixture();
        let (local, studio, orion) = ([5; 32], [2; 32], [3; 32]);
        let state = &mut app.router.state;
        (state.local, state.target) = (local, local);
        state.preferences.name = "Desk".into();
        app.network(taker(studio, "Studio", true));
        app.network(taker(orion, "Orion", true));
        let names = |app: &Session| {
            let row = row(&app.router.state, local, studio);
            let names = row.computers.iter().map(|(name, _)| name.clone());
            (names.collect::<Vec<_>>().join(" "), row.from, row.to)
        };
        assert_eq!(names(&app), ("Desk Orion Studio".into(), 0, 2));
        let layout = |count, cells: [[i8; 2]; 3]| Layout {
            version: (count, 1),
            places: [local, studio, orion].into_iter().zip(cells).collect(),
            ..Layout::default()
        };
        let latest = layout(2, [[1, 0], [0, 0], [1, -1]]);
        app.network(Event::Layout(studio, latest.clone()));
        assert_eq!(names(&app), ("Studio Orion Desk".into(), 2, 0));
        let shown = row(&app.router.state, local, studio);
        assert_eq!(shown.cells, [[0, 1], [1, 0], [1, 1]], "as arranged");
        // The shortcut still starts here, and goes on in the same order.
        assert_eq!(app.router.state.cycle(), [local, studio, orion]);
        // The light comes from here if its last computer left.
        assert_eq!(row(&app.router.state, [9; 32], studio).from, 2);

        app.network(Event::Layout(orion, layout(1, [[0, 0], [1, 0], [2, 0]])));
        assert_eq!(app.router.state.layout, latest);
        drop(app);
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.profile.layout, latest);
    }

    #[test]
    fn asks_for_support_once_on_a_switch_after_a_week() {
        let (dir, mut app) = fixture();
        let id = [7; 32];
        app.router.state.local = [5; 32];
        app.router.state.target = [5; 32];
        app.router.state.peers.push(Computer {
            id,
            name: "Desk".into(),
            os: None,
            trusted: true,
            ready: true,
            online: true,
        });
        let start = SystemTime::now();
        app.invite(start);
        app.remember_first_use(start);
        app.remember_first_use(start + WEEK);
        assert_eq!(app.store.profile.first_used, Some(seconds(start)));
        // At home, too early and with a clock that went back.
        app.invite(start + WEEK);
        app.router.select(id);
        app.invite(start + WEEK - Duration::from_secs(2));
        app.invite(start - WEEK);
        assert!(app.invitation.is_none());
        app.invite(start + WEEK);
        assert!(app.invitation.take().is_some());
        app.invite(start + 2 * WEEK);
        assert!(app.invitation.is_none());
        drop(app);
        assert!(Store::open(dir.path()).unwrap().profile.invited);
    }

    #[test]
    fn menu_feedback_changes_persist_without_resuming_or_completing_setup() {
        let (dir, mut app) = fixture();
        app.store.profile.first_run = true;
        app.set_feedback(|p| p.sound = true);
        assert!(app.status().setup);
        assert!(!app.status().sound);

        app.store.profile.first_run = false;
        app.command(Command::Pause);
        app.router.state.runtime.input_blocked = true;
        app.set_feedback(|p| p.sound = true);
        app.set_feedback(|p| p.show_focus = false);
        let status = app.status();
        assert!(status.paused && status.input_blocked);
        assert!(status.sound && !status.show_focus);
        drop(app);
        let saved = Store::open(dir.path()).unwrap().profile;
        assert!(saved.paused && !saved.first_run);
        assert!(saved.preferences.sound && !saved.preferences.show_focus);
    }

    #[test]
    fn pause_disarms_both_directions_and_cancels_pending_reconnects() {
        let (dir, mut app) = fixture();
        let id = [7; 32];
        app.router.state.peers.push(Computer {
            id,
            name: "Desk".into(),
            os: None,
            trusted: true,
            ready: true,
            online: true,
        });
        app.router.select(id);
        app.retry_network = Some(SystemTime::now());
        app.command(Command::Pause);
        assert!(!app.router.sending());
        assert!(app.retry_network.is_none());
        assert!(app.router.state.runtime.paused);
        assert!(app.router.select(id).is_empty());
        assert!(
            app.router
                .receive(
                    id,
                    Packet::Focus {
                        counter: 10,
                        target: app.router.state.local,
                        name: "Home".into(),
                        home: false,
                    }
                )
                .is_empty()
        );
        drop(app);
        assert!(Store::open(dir.path()).unwrap().profile.paused);
    }

    #[test]
    fn menu_remembers_paired_systems_by_id_when_offline() {
        let (dir, mut app) = fixture();
        for (id, os) in [([1; 32], Some("macos")), ([2; 32], None)] {
            let peer = |ready| Event::Peer {
                id,
                name: "Desk".into(),
                os: os.map(str::to_owned),
                trusted: ready,
                ready,
                receive_only: false,
                clipboard: false,
                transfer: false,
            };
            app.network(peer(false));
            app.command(Command::Trust(id, true));
            app.network(peer(true));
            let status = app.status();
            let device = status.devices.iter().find(|d| d.id == id).unwrap();
            assert_eq!(device.os.as_deref(), os);
            assert_eq!(device.availability, Availability::Connected);
        }
        drop(app);
        let (wake, _) = mpsc::sync_channel(1);
        let restored = Session::new(Store::open(dir.path()).unwrap(), wake).status();
        assert!(
            restored
                .devices
                .iter()
                .all(|d| d.availability == Availability::Offline)
        );
        assert_eq!(restored.devices[0].os.as_deref(), Some("macos"));
        assert_eq!(restored.devices[1].os, None);
    }

    fn taker(id: Id, name: &str, transfer: bool) -> Event {
        Event::Peer {
            id,
            name: name.into(),
            os: None,
            trusted: true,
            ready: true,
            receive_only: false,
            clipboard: false,
            transfer,
        }
    }

    #[test]
    fn the_clipboard_picker_only_offers_eligible_computers() {
        let (_dir, mut app) = fixture();
        let controls = &mut app.router.state.preferences.controls;
        controls.recipients = keywave::Recipients::All;
        app.share();
        assert_eq!(app.notices.pop().unwrap().badge, Badge::Failed);
        // An older version can't take a clipboard.
        app.network(taker([1; 32], "Old", false));
        app.network(taker([2; 32], "Studio", true));
        assert!(app.picker().is_none());
        app.share();
        let picker = app.picker().unwrap();
        assert_eq!(picker.items, ["Studio"]);
        assert_eq!(picker.selected, 0);
        assert_eq!(picker.systems.len(), 1);
        app.share();
        app.pick(Pick::Previous);
        app.pick(Pick::Item(1));
        assert_eq!(app.picker().unwrap().selected, 0);
        app.pick(Pick::Cancel);
        assert!(app.picker().is_none() && app.notices.is_empty());

        app.network(taker([3; 32], "Orion", true));
        app.share();
        let picker = app.picker().unwrap();
        assert_eq!(picker.items, ["Orion", "Studio", "All computers"]);
        assert_eq!(picker.selected, 2, "all of them first");
        assert_eq!(picker.systems.len(), 2);
        assert_eq!(picker.look, relay_desktop::Look::Keywave);
        for selected in [0, 1, 2, 0] {
            app.share();
            assert_eq!(app.picker().unwrap().selected, selected);
        }
        app.pick(Pick::Previous);
        assert_eq!(app.picker().unwrap().selected, 2);
        app.pick(Pick::Item(7));
        assert_eq!(app.picker().unwrap().selected, 2);
        app.pick(Pick::Cancel);
        assert!(app.picker().is_none());

        // The list can't offer a computer that has gone.
        app.share();
        app.network(Event::Gone([3; 32]));
        assert!(app.picker().is_none());
    }

    #[test]
    fn received_notice_uses_the_saved_name_and_counts_additional_files() {
        let (_dir, mut app) = fixture();
        app.shared(Outcome::Saved {
            from: "Studio".into(),
            result: Ok(vec![
                "folder/photo (2).png".into(),
                "folder/note.txt".into(),
            ]),
        });
        let notice = app.notices.pop().unwrap();
        assert_eq!(notice.badge, Badge::Received);
        assert_eq!(notice.title, "Studio");
        assert_eq!(notice.text, "photo (2).png (+1)");
    }

    #[test]
    fn a_clipboard_for_several_computers_has_one_notification_for_each_outcome() {
        let (_dir, mut app) = fixture();
        let ids = [[1; 32], [2; 32], [3; 32]];
        for (id, name) in ids.into_iter().zip(["Orion", "Studio", "Zenith"]) {
            app.network(taker(id, name, true));
        }
        for (failed, expected) in [
            (0, vec!["All computers"]),
            (1, vec!["Studio, Zenith", "Orion"]),
            (3, vec!["All computers"]),
        ] {
            app.groups.push(Group {
                count: 3,
                waiting: ids.into(),
                took: vec![],
                missed: vec![],
            });
            for (i, id) in ids.into_iter().enumerate() {
                assert!(app.notices.is_empty());
                app.sent(id, i >= failed);
            }
            let notices = std::mem::take(&mut app.notices);
            let titles: Vec<_> = notices.iter().map(|n| &*n.title).collect();
            assert_eq!(titles, expected);
            assert_eq!(notices.last().unwrap().badge == Badge::Failed, failed > 0);
            assert!(app.groups.is_empty());
        }
        app.sent(ids[0], true);
        assert_eq!(app.notices.pop().unwrap().title, "Orion");
    }

    fn demo_session(count: usize) -> (tempfile::TempDir, Session) {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::demo::store(dir.path(), count).unwrap();
        let (wake, _) = mpsc::sync_channel(1);
        let mut app = Session::new(store, wake);
        app.demo = Some(count);
        // Without the keyboard, which another application may use.
        let profile = &app.store.profile;
        app.mesh = Some(Network::Demo(Demo::start(count, profile)));
        app.router.state.local = app.mesh.as_ref().unwrap().id();
        app.router.state.target = app.router.state.local;
        answer(&mut app);
        (dir, app)
    }

    fn answer(app: &mut Session) {
        while let Some(event) = app.mesh.as_ref().and_then(Network::try_recv) {
            app.network(event);
        }
    }

    #[test]
    fn a_single_recipient_still_needs_confirmation() {
        const F7: u16 = 65;
        const ESC: u16 = 1;
        const ENTER: u16 = 28;
        let (_dir, mut app) = demo_session(1);
        let recipient = app.router.state.peers[0].id;
        app.share();
        assert!(app.picker().is_some() && app.sending.is_empty());
        assert!(app.take_remote_key(ESC, true) && app.take_remote_key(ESC, false));
        assert!(app.picker().is_none() && app.sending.is_empty());

        assert!(app.take_remote_key(F7, true) && app.take_remote_key(F7, false));
        assert!(app.picker().is_some() && app.sending.is_empty());
        assert!(app.take_remote_key(ENTER, true) && app.take_remote_key(ENTER, false));
        assert!(app.picker().is_none());
        assert_eq!(app.sending, HashSet::from([recipient]));
    }

    #[test]
    fn a_demo_switches_sends_and_pairs_without_a_network() {
        let (_dir, mut app) = demo_session(3);
        assert_eq!(app.router.state.cycle().len(), 4);

        let actions = app.router.next();
        app.apply(actions);
        assert!(app.router.sending());

        app.share();
        app.pick(Pick::Confirm);
        assert_eq!(app.sending.len(), 3);
        thread::sleep(Duration::from_millis(450));
        answer(&mut app);
        assert!(app.sending.is_empty());
        let [notice] = &app.notices[..] else {
            panic!("one for all of them");
        };
        assert_eq!(
            (&*notice.title, notice.badge),
            ("All computers", Badge::Sent)
        );

        // It stays around to pair again.
        let id = app.router.state.peers[0].id;
        for trust in [false, true] {
            app.trust(id, trust, true);
            thread::sleep(Duration::from_millis(450));
            answer(&mut app);
            let peer = app.router.state.peers.iter().find(|p| p.id == id).unwrap();
            assert_eq!(
                (peer.trusted, peer.ready, peer.online),
                (trust, trust, true)
            );
        }

        app.command(Command::CheckUpdate);
        app.schedule_update_check(SystemTime::now(), || panic!("no requests"));
        assert_eq!(app.router.state.runtime.update, UpdateStatus::Current);
        assert!(app.check.is_none());
    }

    #[test]
    fn the_computer_in_use_opens_its_own_list_from_a_remote_keyboard() {
        const CTRL: u16 = 29;
        const SHIFT: u16 = 42;
        const V: u16 = 47;
        const F7: u16 = 65;
        const DOWN: u16 = 108;
        const ESC: u16 = 1;
        const A: u16 = 30;
        let (_dir, mut app) = fixture();
        app.network(taker([2; 32], "Studio", true));
        app.network(taker([3; 32], "Orion", true));
        assert!(!app.take_remote_key(F7, true), "off by default");
        app.router.state.preferences.controls.recipients = keywave::Recipients::All;
        assert!(app.take_remote_key(F7, true));
        assert!(app.take_remote_key(F7, true), "repeats do nothing");
        assert!(app.take_remote_key(F7, false));
        assert_eq!(app.picker().unwrap().selected, 2);
        assert!(app.take_remote_key(DOWN, true) && app.take_remote_key(DOWN, false));
        assert_eq!(app.picker().unwrap().selected, 0);
        assert!(app.take_remote_key(F7, true) && app.take_remote_key(F7, false));
        assert_eq!(app.picker().unwrap().selected, 1);
        assert!(!app.take_remote_key(SHIFT, true));
        assert!(app.take_remote_key(F7, true) && app.take_remote_key(F7, false));
        assert_eq!(app.picker().unwrap().selected, 0, "Shift goes backward");
        assert!(!app.take_remote_key(SHIFT, false));
        assert!(
            !app.take_remote_key(272, true),
            "clicks leave the list alone"
        );
        assert!(app.take_remote_key(ESC, true));
        assert!(app.picker().is_none());
        assert!(app.take_remote_key(ESC, false));
        assert!(!app.take_remote_key(DOWN, true));
        app.share();
        assert!(!app.take_remote_key(CTRL, true));
        assert!(app.picker().is_some(), "a modifier can start the shortcut");
        assert!(!app.take_remote_key(A, true));
        assert!(app.picker().is_none());

        // A shortcut recorded from the remote keyboard works on it.
        app.recording = Some((1, Instant::now()));
        assert!(app.take_remote_key(V, true) && app.take_remote_key(V, false));
        let (1, Some(shortcut)) = app.router.state.runtime.recorded.unwrap() else {
            panic!("nothing recorded");
        };
        app.router.state.preferences.controls.share = shortcut;
        assert!(app.take_remote_key(V, true) && app.take_remote_key(V, false));
        assert!(app.picker().is_some());
        app.close_picker();
        assert!(!app.take_remote_key(CTRL, false));
        assert!(!app.take_remote_key(V, true));
        app.recording = Some((2, Instant::now()));
        assert!(app.take_remote_key(ESC, true));
        assert_eq!(app.router.state.runtime.recorded, Some((2, None)));
    }

    #[test]
    fn a_lost_link_reports_the_clipboard_it_carried() {
        let (_dir, mut app) = fixture();
        let id = [2; 32];
        app.network(taker(id, "Studio", true));
        app.sending.insert(id);
        app.network(Event::Sent(id, true));
        app.sending.insert(id);
        app.network(Event::Gone(id));
        app.network(Event::Gone(id));
        let badges: Vec<_> = app.notices.iter().map(|n| n.badge).collect();
        assert_eq!(badges, [Badge::Sent, Badge::Failed]);
    }

    #[test]
    fn pairing_can_deny_control_and_forgetting_clears_peer_settings() {
        let (_dir, mut app) = fixture();
        let id = [3; 32];
        let peer = |ready| Event::Peer {
            id,
            name: "Desk".into(),
            os: Some("linux".into()),
            trusted: ready,
            ready,
            receive_only: false,
            clipboard: false,
            transfer: false,
        };
        app.network(peer(false));
        app.command(Command::PairOutbound(id));
        app.network(peer(true));
        assert!(!app.router.state.preferences.controls.rule(id).receive);
        assert!(!app.store.profile.last_connected.is_empty());
        app.network(Event::Received(
            id,
            Packet::Focus {
                counter: 2,
                target: app.router.state.local,
                name: "Home".into(),
                home: false,
            },
        ));
        assert!(app.router.clipboard_route().is_none());
        app.command(Command::Trust(id, false));
        assert_eq!(
            app.store.profile.preferences.controls.rule(id),
            Rule::default()
        );
        assert!(app.store.profile.last_connected.is_empty());
        assert!(app.store.profile.peer_os.is_empty());
        assert!(app.store.profile.trusted.is_empty());
    }

    #[test]
    fn automatic_checks_run_at_startup_and_every_four_hours_without_opening_the_panel() {
        let (_dir, mut app) = fixture();
        let start = SystemTime::UNIX_EPOCH;
        let interval = Duration::from_secs(4 * 60 * 60);
        app.dirty = false;
        for now in [start, start + interval, start + 10 * interval] {
            app.schedule_update_check(now, || Ok(None));
            app.collect_check();
            app.schedule_update_check(now + interval - Duration::from_secs(1), || Ok(None));
            assert!(app.check.is_none());
        }
        assert!(!app.dirty);
        assert!(app.window.is_none());
        assert!(app.status().update_status.is_none());
        assert_eq!(app.router.state.runtime.check_id, 0);
    }

    fn release() -> update::Release {
        update::Release {
            version: "2.0.0".into(),
            changes: vec![],
            obstacle: None,
        }
    }

    #[test]
    fn background_errors_are_silent_and_only_a_successful_check_can_clear_an_offer() {
        let (_dir, mut app) = fixture();
        app.dirty = false;
        app.finish_check(Err("offline".into()));
        assert!(!app.dirty);
        assert!(app.status().update_status.is_none());
        app.finish_check(Ok(Some(release())));
        assert!(app.dirty);
        assert!(app.window.is_none() && app.install.is_none());
        assert_eq!(app.router.state.runtime.check_id, 0);
        app.dirty = false;
        app.finish_check(Err("offline".into()));
        app.finish_check(Ok(Some(release())));
        assert!(!app.dirty);
        assert_eq!(
            app.router.state.runtime.update,
            UpdateStatus::Available(release())
        );
        assert!(app.status().update_status.is_some());
        app.finish_check(Ok(None));
        assert!(app.dirty);
        assert!(app.status().update_status.is_none());
    }

    #[test]
    fn manual_check_reuses_a_background_request_and_reports_its_error() {
        let (_dir, mut app) = fixture();
        let now = SystemTime::now();
        app.schedule_update_check(now, || Err("offline".into()));
        let worker = app.check.as_ref().unwrap().thread().id();
        app.command(Command::CheckUpdate);
        assert_eq!(app.check.as_ref().unwrap().thread().id(), worker);
        assert_eq!(app.router.state.runtime.check_id, 1);
        assert_eq!(app.router.state.runtime.update, UpdateStatus::Checking);
        app.collect_check();
        assert_eq!(
            app.router.state.runtime.update,
            UpdateStatus::Failed("offline".into())
        );
        app.schedule_update_check(now + UPDATE_INTERVAL, || Ok(None));
        app.collect_check();
        assert!(app.status().update_status.is_none());
        assert_eq!(app.router.state.runtime.check_id, 1);
    }

    #[test]
    fn dismissing_a_release_survives_restart_and_keeps_the_tray_offer() {
        let (dir, mut app) = fixture();
        app.finish_check(Ok(Some(release())));
        app.command(Command::DismissUpdate("1.9.0".into()));
        assert_eq!(app.store.profile.dismissed_update, None);
        assert_eq!(app.status().update_notice, Some(release().version));
        app.dismiss_update(release().version, true);
        assert!(app.status().update_notice.is_none());
        assert!(app.store.profile.dismissed_update.is_none());
        app.command(Command::DismissUpdate(release().version));
        assert_eq!(
            app.status().update_status,
            Some(relay_desktop::UpdateStatus::Available)
        );
        assert!(app.install.is_none());
        drop(app);
        let (wake, _) = mpsc::sync_channel(1);
        let mut app = Session::new(Store::open(dir.path()).unwrap(), wake);
        app.finish_check(Ok(Some(release())));
        assert!(app.status().update_notice.is_none());
        assert_eq!(app.store.profile.dismissed_update, Some(release().version));
        app.finish_check(Ok(Some(update::Release {
            version: "2.0.1".into(),
            ..release()
        })));
        assert_eq!(app.status().update_notice.as_deref(), Some("2.0.1"));
    }

    #[test]
    fn installation_requires_the_same_version_the_tray_offered() {
        let (_dir, mut app) = fixture();
        app.command(Command::InstallUpdate("99.0.0".into()));
        assert!(app.install.is_none());
        app.router.state.runtime.update = UpdateStatus::Available(release());
        app.command(Command::InstallUpdate("1.1.0".into()));
        assert!(app.install.is_none());
        app.router.state.runtime.update = UpdateStatus::Available(update::Release {
            obstacle: Some("Missing package".into()),
            ..release()
        });
        app.command(Command::InstallUpdate(release().version));
        assert!(app.install.is_none());
    }
}
