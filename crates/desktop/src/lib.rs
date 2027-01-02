//! The resident process owns the OS menu and desktop overlays. Update and
//! received clipboard notifications accept clicks. The panel runs separately.
use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tray_icon::{
    MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent, menu::MenuEvent,
};

mod artwork;
mod fonts;
mod i18n;
mod menu;
mod monochrome;
mod picker;
mod popup;
mod preview;
#[cfg(test)]
mod showcase;
mod system;
mod wave;
#[cfg(windows)]
mod windows_menu;
pub use artwork::{Badge, OsLogo, bright};
pub use fonts::fonts;
pub use i18n::{Language, connected_count, language, set_language, tr, tr_with};
pub use menu::{Availability, Device, Status, UpdateStatus};
use picker::LivePicker;
pub use picker::Picker;
pub use popup::{fit::text_width, flight::Glow, listener::SoundWave, switch::Highlight};
pub use preview::{Preview, PreviewFrame, PreviewScene};
pub use system::{default_monochrome_tray, system_light, taskbar_light};
use wave::{Effect, LiveWave, Moves};
#[cfg(target_os = "linux")]
#[path = "wayland.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Tick,
    Open,
    Settings,
    Computers,
    Sound(bool),
    ShowFocus(bool),
    Next,
    Home,
    Select([u8; 32]),
    CheckUpdate,
    UpdateStatus,
    DismissUpdatePopup(String),
    Pause,
    Retry,
    Preview,
    ClipboardFolder,
    Quit,
}

#[derive(Debug, Clone)]
pub struct State {
    pub status: Status,
    pub exit: bool,
    pub flash: Option<Flash>,
    /// The list on screen, if any.
    pub picker: Option<Picker>,
    pub notices: Vec<Notice>,
}

impl State {
    /// Combine with a newer state without losing one-time feedback.
    pub fn then(self, mut next: Self) -> Self {
        next.flash = next.flash.or(self.flash);
        let newer = std::mem::replace(&mut next.notices, self.notices);
        next.notices.extend(newer);
        next
    }
}

/// A short message beside the tray icon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    /// Saved filename for received clipboards, otherwise translated when shown.
    pub text: String,
    pub badge: Badge,
}

#[derive(Debug, Clone)]
pub struct Flash {
    pub name: String,
    pub accent: [u8; 3],
    pub light: bool,
    pub duration_ms: u32,
    /// The sound that plays with this popup, if any.
    pub sound: Option<relay_keyboard::Sound>,
    /// The sounds to draw when none plays.
    pub vibe: relay_keyboard::Vibe,
    pub look: Look,
    /// Only for the Keywave look.
    pub highlight: Highlight,
    /// In percent.
    pub size: u32,
    pub row: Row,
}

/// How the switch popup looks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Look {
    /// The cut metal cards of the app.
    #[default]
    Keywave,
    /// The round neon cards of the website.
    Glow,
    /// Only the name of the computer in use, over the wave of the sound.
    Legacy,
}

/// The computers on the switch popup, and the switch between them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    /// Names and operating systems, such as `macos`.
    pub computers: Vec<(String, Option<String>)>,
    /// The column and the row of each. They are side by side without this.
    pub cells: Vec<[i32; 2]>,
    /// Points between two of them, before the size of the popup.
    pub margin: u8,
    pub from: usize,
    pub to: usize,
}

const TICK: Duration = Duration::from_millis(16);
const SPLASH_DURATION: Duration = Duration::from_secs(2);
const NOTIFICATION_DURATION: Duration = Duration::from_secs(3);
/// Seconds for the switch popup to appear and to disappear.
const POPUP_RISE: f32 = 0.25;
const POPUP_FALL: f32 = 0.4;

/// Open the next window of this process in the middle of the screen where the
/// Keywave icon was clicked.
#[cfg(target_os = "macos")]
pub fn center_next_window(fixed_width: bool) {
    platform::center_next_window(fixed_width);
}

#[cfg(windows)]
pub use platform::fix_panel_width;

/// Height in points that a window can take on the screen it opens on, or on the lowest
/// one where the system doesn't tell which one that is. None if unknown.
pub fn room() -> Option<f32> {
    platform::room()
}

/// Call from the main thread. Keep the callback nonblocking. Native menus can
/// run nested event loops, so input and network work belong on a worker.
pub fn run(tick: impl FnMut(Action) -> Option<State> + 'static) -> Result<(), String> {
    // AppKit requires the status item to be created after the run loop starts.
    let mut shell = None;
    let tick = Rc::new(RefCell::new(tick));
    let on_exit = tick.clone();
    let result = platform::run(move || {
        if shell.is_none() {
            shell = Some(Shell::new()?);
        }
        let shell = shell.as_mut().unwrap();
        let action = shell.action();
        if action == Action::Quit {
            return Ok(false);
        }
        let update = tick.borrow_mut()(action);
        if update.as_ref().is_some_and(|state| state.exit) {
            return Ok(false);
        }
        if let Err(error) = shell.update(update) {
            // Losing an output during hotplug should never remove the tray or
            // the user's ability to bring their keyboard back home.
            shell.flash = None;
            shell
                .overlay_status
                .set_text(tr("Overlay unavailable · Try preview again"));
            eprintln!("Cannot show Keywave overlay: {error}");
        }
        Ok(true)
    });
    on_exit.borrow_mut()(Action::Quit);
    result
}

struct Shell {
    icon: TrayIcon,
    #[cfg(windows)]
    menu_look: Option<windows_menu::MenuLook>,
    status: Option<Status>,
    destinations: Vec<(tray_icon::menu::MenuId, [u8; 32])>,
    overlay_status: menu::PreviewItem,
    renderer: artwork::Renderer,
    flash: Option<TimedOverlay>,
    /// Shows switches once it is ready. `flash` shows them until then.
    popup: popup::Popup,
    wave: Option<LiveWave>,
    /// The last effect, which the next popup does not repeat.
    effect: Option<Effect>,
    notifications: Notifications,
    picker: Option<LivePicker>,
}

impl Shell {
    fn new() -> Result<Self, String> {
        let overlay_status = menu::preview_item();
        let menu = menu::build(None, &overlay_status, &mut vec![]).map_err(|e| e.to_string())?;
        let builder = TrayIconBuilder::new()
            .with_id("keywave")
            .with_tooltip("Keywave")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(cfg!(target_os = "macos"));
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(platform::icon::icon(None));
        #[cfg(not(target_os = "macos"))]
        let builder = builder.with_icon(artwork::icon(None));
        let icon = builder.build().map_err(|e| e.to_string())?;
        let renderer = artwork::Renderer::new();
        // Share the switch overlay's timer so input feedback can take priority.
        let flash = match renderer
            .splash()
            .and_then(|image| platform::Overlay::show(image, 2.))
        {
            Ok(overlay) => Some(TimedOverlay::new(overlay, SPLASH_DURATION, Fade::QUICK)),
            Err(error) => {
                eprintln!("Cannot show Keywave splash: {error}");
                None
            }
        };
        Ok(Self {
            icon,
            #[cfg(windows)]
            menu_look: None,
            status: None,
            destinations: vec![],
            overlay_status,
            renderer,
            flash,
            popup: popup::Popup::new(),
            wave: None,
            effect: None,
            notifications: Notifications::default(),
            picker: None,
        })
    }

    fn action(&mut self) -> Action {
        if let Some(action) = self.notifications.take_action() {
            return action;
        }
        if let Ok(event) = MenuEvent::receiver().try_recv() {
            return match event.id.as_ref() {
                "open" => Action::Open,
                "quit" => Action::Quit,
                "next" => Action::Next,
                "home" => Action::Home,
                "preview" => Action::Preview,
                "clipboard-folder" => Action::ClipboardFolder,
                "update" => Action::CheckUpdate,
                "update-status" => Action::UpdateStatus,
                "pause" => Action::Pause,
                "retry" => Action::Retry,
                "settings" => Action::Settings,
                "computers" => Action::Computers,
                "sound-on" | "sound-off" => Action::Sound(event.id.as_ref() == "sound-on"),
                "focus-on" | "focus-off" => Action::ShowFocus(event.id.as_ref() == "focus-on"),
                _ => self
                    .destinations
                    .iter()
                    .find(|(id, _)| id == &event.id)
                    .map_or(Action::Tick, |(_, peer)| Action::Select(*peer)),
            };
        }
        // Drain move/enter/leave events too, even on menu-only platforms.
        for event in TrayIconEvent::receiver().try_iter() {
            if !cfg!(target_os = "macos")
                && matches!(
                    event,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    }
                )
            {
                return Action::Open;
            }
        }
        Action::Tick
    }

    fn update(&mut self, state: Option<State>) -> Result<(), String> {
        if let Some(update) = state {
            if self.status.as_ref() != Some(&update.status) {
                let mut destinations = vec![];
                let status = update.status;
                if self
                    .status
                    .as_ref()
                    .is_none_or(|old| old.language != status.language)
                {
                    set_language(status.language);
                    self.overlay_status.set_text(tr("Preview overlay"));
                }
                match menu::build(Some(&status), &self.overlay_status, &mut destinations) {
                    Ok(menu) => {
                        #[cfg(windows)]
                        let look = windows_menu::style(&self.icon, &menu, &status);
                        #[cfg(target_os = "macos")]
                        platform::appearance(status.light);
                        self.icon.set_menu(Some(Box::new(menu)));
                        #[cfg(windows)]
                        {
                            self.menu_look = look;
                        }
                        self.destinations = destinations;
                        let _ = self.icon.set_tooltip(Some(status.tooltip()));
                        if self.status.as_ref().is_none_or(|old| {
                            old.icon() != status.icon()
                                || old.tray_light != status.tray_light
                                || old.monochrome_tray != status.monochrome_tray
                                || old.paused != status.paused
                                || old.update_available() != status.update_available()
                        }) {
                            #[cfg(target_os = "macos")]
                            let _ = if status.monochrome_tray {
                                self.icon
                                    .set_icon_templated(Some(platform::icon::icon(Some(&status))))
                            } else {
                                self.icon.set_icon(Some(artwork::icon(Some(&status))))
                            };
                            #[cfg(not(target_os = "macos"))]
                            let _ = self.icon.set_icon(Some(artwork::icon(Some(&status))));
                        }
                        self.notifications.observe(self.status.as_ref(), &status);
                        self.status = Some(status);
                    }
                    Err(error) => eprintln!("Cannot update Keywave menu: {error}"),
                }
            }
            self.notifications.announce(update.notices);
            if let Some(picker) = update.picker {
                let listed = self.picker.as_ref().is_some_and(LivePicker::is_open);
                let shown = self.picker.as_mut();
                if !listed && self.popup.pick(&picker) {
                    self.flash = None;
                    self.wave = None;
                    self.picker = None;
                } else if !shown.is_some_and(|live| live.show(&mut self.renderer, &picker)) {
                    self.flash = None;
                    self.wave = None;
                    self.popup.hide();
                    self.picker = Some(LivePicker::new(&mut self.renderer, picker)?);
                }
            } else {
                self.popup.close();
                if let Some(live) = &mut self.picker {
                    live.close();
                }
            }
            let mut flash = update.flash;
            let effect = Effect::random(self.effect);
            if flash.is_some() {
                self.effect = Some(effect);
            }
            if flash
                .take_if(|flash| self.popup.show(flash, effect))
                .is_some()
            {
                self.overlay_status.set_text(tr("Preview overlay"));
                self.flash = None;
                self.wave = None;
            }
            if let Some(flash) = flash {
                self.popup.hide();
                self.overlay_status.set_text(tr("Preview overlay"));
                let duration = Duration::from_millis(flash.duration_ms.into());
                let wave = {
                    let Flash {
                        name,
                        accent,
                        light,
                        ..
                    } = &flash;
                    let popup = self.renderer.popup(name, *accent, *light, effect, None);
                    LiveWave::new(popup, flash.sound)
                };
                let overlay =
                    platform::Overlay::show(wave.frame().clone(), 200. / flash.size as f32)?;
                // A popup that replaces another one takes over its opacity.
                let previous = self.flash.as_ref().filter(|_| self.wave.is_some());
                let from = previous.map_or(0., TimedOverlay::progress);
                let fade = Fade {
                    from,
                    rise: POPUP_RISE,
                    fall: POPUP_FALL,
                };
                // Fade out after the chosen duration, not during it.
                let duration = duration + Duration::from_secs_f32(POPUP_FALL);
                let mut flash = TimedOverlay::new(overlay, duration, fade);
                flash.animate()?;
                self.flash = Some(flash);
                self.wave = Some(wave);
            }
        }
        if let Err(error) = self.popup.tick() {
            self.popup.hide();
            return Err(error);
        }
        if let Some(status) = &self.status
            && let Err(error) = self
                .notifications
                .tick(&self.icon, &mut self.renderer, status)
        {
            self.notifications.visible = None;
            eprintln!("Cannot show Keywave notification: {error}");
        }
        if let Some(picker) = &mut self.picker {
            match picker.animate() {
                Ok(true) => {}
                Ok(false) => self.picker = None,
                Err(error) => {
                    self.picker = None;
                    return Err(error);
                }
            }
        }
        if let Some(flash) = &mut self.flash {
            if let Some(frame) = self.wave.as_mut().and_then(LiveWave::advance) {
                flash.overlay.draw(frame)?;
            }
            if !flash.animate()? {
                self.flash = None;
                self.wave = None;
            }
        }
        Ok(())
    }
}

struct TimedOverlay {
    overlay: platform::Overlay,
    start: Instant,
    duration: Duration,
    fade: Fade,
}

impl TimedOverlay {
    fn new(overlay: platform::Overlay, duration: Duration, fade: Fade) -> Self {
        Self {
            overlay,
            start: Instant::now(),
            duration,
            fade,
        }
    }

    fn progress(&self) -> f32 {
        self.fade.progress(self.start.elapsed(), self.duration)
    }

    /// False once the overlay has faded out.
    fn animate(&mut self) -> Result<bool, String> {
        if self.start.elapsed() >= self.duration {
            return Ok(false);
        }
        self.overlay.update(opacity(self.progress()))?;
        Ok(true)
    }
}

/// How an overlay appears and disappears.
struct Fade {
    /// Progress at the start, from 0 to 1.
    from: f32,
    /// Seconds from hidden to visible, and back.
    rise: f32,
    fall: f32,
}

impl Fade {
    const QUICK: Self = Self {
        from: 0.25,
        rise: 0.1,
        fall: 0.18,
    };

    fn progress(&self, elapsed: Duration, duration: Duration) -> f32 {
        let remaining = duration.saturating_sub(elapsed);
        (self.from + elapsed.as_secs_f32() / self.rise)
            .min(remaining.as_secs_f32() / self.fall)
            .min(1.)
    }
}

struct Change {
    /// The computer that came or went. None for any other notice.
    id: Option<[u8; 32]>,
    notice: Notice,
}

#[derive(Default)]
struct Notifications {
    pending: VecDeque<Change>,
    visible: Option<(Option<[u8; 32]>, TimedOverlay)>,
    update_version: Option<String>,
    update_popup: Option<platform::Overlay>,
}

impl Notifications {
    fn observe(&mut self, previous: Option<&Status>, current: &Status) {
        if previous.is_none_or(|old| old.update_notice != current.update_notice) {
            self.update_version.clone_from(&current.update_notice);
            self.update_popup = None;
        } else if previous.is_some_and(|old| {
            (old.light, old.accent, old.language)
                != (current.light, current.accent, current.language)
        }) {
            self.update_popup = None;
        }
        if current.paused {
            // Pausing locally disconnects everyone at once.
            self.pending.clear();
            self.visible = None;
            return;
        }
        let before = || previous.into_iter().flat_map(Status::connected_devices);
        for device in before() {
            if !current.connected_devices().any(|d| d.id == device.id) {
                self.enqueue(device, false);
            }
        }
        for device in current.connected_devices() {
            if !before().any(|d| d.id == device.id) {
                self.enqueue(device, true);
            }
        }
    }

    /// Answers to something the user just did come before anything else.
    fn announce(&mut self, notices: Vec<Notice>) {
        if !notices.is_empty() {
            self.visible = None;
        }
        for notice in notices.into_iter().rev() {
            self.pending.push_front(Change { id: None, notice });
        }
    }

    fn take_action(&mut self) -> Option<Action> {
        if let Some((_, overlay)) = &self.visible
            && overlay.overlay.notice_hit().is_some()
        {
            self.visible = None;
            return Some(Action::ClipboardFolder);
        }
        let hit = self.update_popup.as_ref()?.notice_hit()?;
        self.update_popup = None;
        let version = self.update_version.take()?;
        Some(match hit {
            artwork::NoticeHit::Body => Action::UpdateStatus,
            artwork::NoticeHit::Close => Action::DismissUpdatePopup(version),
        })
    }

    fn enqueue(&mut self, device: &Device, joined: bool) {
        // Opposite transitions cancel if neither has been shown yet.
        if let Some(index) = self.pending.iter().position(|c| c.id == Some(device.id)) {
            self.pending.remove(index);
            return;
        }
        if self
            .visible
            .as_ref()
            .is_some_and(|(id, _)| *id == Some(device.id))
        {
            self.visible = None;
        }
        self.pending.push_back(Change {
            id: Some(device.id),
            notice: Notice {
                title: device.name.clone(),
                text: if joined {
                    "Joined the Keywave network"
                } else {
                    "Left the Keywave network"
                }
                .into(),
                badge: if joined { Badge::Joined } else { Badge::Left },
            },
        });
    }

    fn tick(
        &mut self,
        icon: &TrayIcon,
        renderer: &mut artwork::Renderer,
        status: &Status,
    ) -> Result<(), String> {
        if self.visible.is_none()
            && let Some(change) = self.pending.pop_front()
        {
            // Both kinds of notification share the tray anchor. Give connection
            // changes their usual three seconds, then restore the update card.
            self.update_popup = None;
            let Notice { title, text, badge } = &change.notice;
            let (accent, light) = (status.accent, status.light);
            let overlay = if *badge == Badge::Received {
                let subtitle = format!("{} · {title}", tr("Clipboard received"));
                let image = renderer.notification(text, &subtitle, *badge, accent, light);
                platform::Overlay::clickable_notice(image, icon)?
            } else {
                let image = renderer.notification(title, tr(text), *badge, accent, light);
                platform::Overlay::notification(image, icon)?
            };
            let overlay = TimedOverlay::new(overlay, NOTIFICATION_DURATION, Fade::QUICK);
            self.visible = Some((change.id, overlay));
        }
        if let Some((_, overlay)) = &mut self.visible {
            if !overlay.animate()? {
                self.visible = None;
            }
        } else if let Err(error) = self.show_update(icon, renderer, status) {
            // Do not retry a failed native surface on every frame.
            self.update_version = None;
            self.update_popup = None;
            return Err(error);
        }
        Ok(())
    }

    fn show_update(
        &mut self,
        icon: &TrayIcon,
        renderer: &mut artwork::Renderer,
        status: &Status,
    ) -> Result<(), String> {
        if self.update_popup.is_none()
            && let Some(version) = &self.update_version
        {
            let image = renderer.update_notice(version, status.accent, status.light);
            self.update_popup = Some(platform::Overlay::clickable_notice(image, icon)?);
        }
        if let Some(popup) = &mut self.update_popup {
            popup.update(255)?;
        }
        Ok(())
    }
}

fn opacity(progress: f32) -> u8 {
    (255.0 * progress * progress * (3.0 - 2.0 * progress)).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_close_button_dismisses_an_update() {
        use artwork::NoticeHit;
        for width in [318., 400.] {
            assert_eq!(NoticeHit::at(width, width - 48., 56.), NoticeHit::Close);
            assert_eq!(NoticeHit::at(width, width - 48., 30.), NoticeHit::Body);
            assert_eq!(NoticeHit::at(width, 110., 56.), NoticeHit::Body);
        }
    }

    #[test]
    fn sticky_updates_survive_connection_changes_and_pause_until_dismissed() {
        let mut notifications = Notifications::default();
        let mut status = menu::tests::sample();
        status.update_status = Some(UpdateStatus::Available);
        status.update_notice = Some("2.0.0".into());
        notifications.observe(None, &status);
        assert!(!notifications.pending.is_empty());
        assert_eq!(notifications.update_version, status.update_notice);
        let previous = status.clone();
        status.paused = true;
        notifications.observe(Some(&previous), &status);
        assert!(notifications.pending.is_empty());
        assert_eq!(notifications.update_version, status.update_notice);
        let previous = status.clone();
        status.update_notice = None;
        notifications.observe(Some(&previous), &status);
        assert!(notifications.update_version.is_none());
        assert!(status.update_available());
    }

    #[test]
    fn notifications_follow_connections_by_id_including_receive_only() {
        let mut notifications = Notifications::default();
        let mut status = menu::tests::sample();
        notifications.observe(None, &status);
        let first = notifications.pending.pop_front().unwrap();
        assert_eq!(first.id, Some([1; 32]));
        assert_eq!(first.notice.badge, Badge::Joined);
        assert!(notifications.pending.is_empty());

        let previous = status.clone();
        status.devices[1].availability = Availability::ReceiveOnly;
        status.devices[1].name = "Mélodie".into();
        status.devices[0].availability = Availability::Waiting;
        status.devices.reverse();
        notifications.observe(Some(&previous), &status);
        assert!(notifications.pending.is_empty());

        let previous = status.clone();
        status.devices.remove(2);
        status.devices[0].availability = Availability::Connected;
        status.devices[1].availability = Availability::ReceiveOnly;
        notifications.observe(Some(&previous), &status);
        let left = notifications.pending.pop_front().unwrap();
        assert_eq!(left.notice.title, "Mélodie");
        assert_eq!(left.notice.badge, Badge::Left);
        assert_eq!(notifications.pending.len(), 2);

        let previous = status.clone();
        status.devices[0].availability = Availability::Offline;
        notifications.observe(Some(&previous), &status);
        assert_eq!(notifications.pending.len(), 1);
        assert_eq!(notifications.pending[0].id, Some([2; 32]));
        assert_eq!(notifications.pending[0].notice.badge, Badge::Joined);

        let previous = status.clone();
        status.paused = true;
        status.devices.clear();
        notifications.observe(Some(&previous), &status);
        assert!(notifications.pending.is_empty());
    }

    #[test]
    fn fade_holds_and_expires() {
        let duration = Duration::from_millis(1000);
        let alpha = |ms| opacity(Fade::QUICK.progress(Duration::from_millis(ms), duration));
        assert!(alpha(0) > 0 && alpha(0) < alpha(50));
        assert_eq!(alpha(80), 255);
        assert_eq!(alpha(820), 255);
        assert!(alpha(900) > alpha(950));
        assert_eq!(alpha(1000), 0);
    }

    #[test]
    fn popup_fades_in_from_nothing_or_from_the_popup_it_replaces() {
        let duration = Duration::from_millis(1750);
        let alpha = |from, ms| {
            let fade = Fade {
                from,
                rise: POPUP_RISE,
                fall: POPUP_FALL,
            };
            opacity(fade.progress(Duration::from_millis(ms), duration))
        };
        assert_eq!(alpha(0., 0), 0);
        assert!((100..155).contains(&alpha(0., 125)));
        assert_eq!([alpha(0., 250), alpha(0., 1350)], [255; 2]);
        assert!((100..155).contains(&alpha(0., 1550)));
        assert_eq!(alpha(0., 1750), 0);
        assert_eq!(alpha(1., 0), 255);
        assert_eq!(alpha(0.5, 0), alpha(0., 125));
    }
}
