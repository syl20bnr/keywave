#[cfg(target_os = "macos")]
pub(crate) use super::platform::menu::build;
use relay_keyboard::Shortcut;

use super::{artwork::Direction, connected_count, tr};
#[cfg(not(target_os = "macos"))]
use tray_icon::menu::{IconMenuItem, Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub accent: [u8; 3],
    pub light: bool,
    /// Whether the taskbar that holds the tray icon is light.
    pub tray_light: bool,
    pub language: crate::Language,
    pub update_status: Option<UpdateStatus>,
    /// The version whose desktop notification has not been dismissed yet.
    pub update_notice: Option<String>,
    pub local: String,
    pub target: String,
    pub sending: Option<[u8; 32]>,
    pub paused: bool,
    #[cfg(target_os = "macos")]
    pub setup: bool,
    #[cfg(target_os = "macos")]
    pub input_blocked: bool,
    #[cfg(target_os = "macos")]
    pub sound: bool,
    pub receiving: Option<String>,
    pub show_focus: bool,
    pub next: Shortcut,
    pub home: Shortcut,
    pub open_discovery: bool,
    pub devices: Vec<Device>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    Checking,
    Installing,
    Available,
    Failed,
}

impl UpdateStatus {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Checking => "Checking for updates…",
            Self::Installing => "Updating Keywave…",
            Self::Available => "Update available",
            Self::Failed => "Update failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: [u8; 32],
    pub name: String,
    pub os: Option<String>,
    pub availability: Availability,
    pub shortcut: Option<Shortcut>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    Connected,
    ReceiveOnly,
    Nearby,
    Waiting,
    Offline,
}

impl Status {
    pub(crate) fn connected_devices(&self) -> impl Iterator<Item = &Device> {
        self.devices.iter().filter(|d| {
            matches!(
                d.availability,
                Availability::Connected | Availability::ReceiveOnly
            )
        })
    }

    pub(crate) fn connected(&self) -> usize {
        self.connected_devices().count()
    }

    pub(crate) fn update_available(&self) -> bool {
        self.update_status == Some(UpdateStatus::Available)
    }

    fn summary(&self) -> String {
        if self.paused {
            return tr("Sharing paused").into();
        }
        let mode = if self.open_discovery {
            "Open discovery"
        } else {
            "Discovery Key enabled"
        };
        format!("{}   ·   {}", connected_count(self.connected()), tr(mode))
    }

    pub(crate) fn icon(&self) -> (Direction, [u8; 3]) {
        if self.paused {
            return (Direction::Local, [140, 149, 162]);
        }
        let direction = if self.show_focus && self.receiving.is_some() {
            Direction::Receiving
        } else if self.show_focus && self.sending.is_some() {
            Direction::Sending
        } else {
            Direction::Local
        };
        (direction, self.accent)
    }

    pub fn tooltip(&self) -> String {
        let summary = if self.update_available() {
            format!(
                "{}\n{}",
                tr(UpdateStatus::Available.label()),
                self.summary()
            )
        } else {
            self.summary()
        };
        if !self.show_focus || self.paused {
            return format!("Keywave\n{summary}");
        }
        if let Some(source) = &self.receiving {
            return format!("Keywave   ←   {source}\n{summary}");
        }
        let destination = if self.sending.is_some() {
            &self.target
        } else {
            &self.local
        };
        format!("Keywave   →   {destination}\n{summary}")
    }
}

pub(crate) fn label(name: &str) -> String {
    name.replace('&', "&&")
}

/// The text of a row with its shortcut at the end.
#[cfg(not(target_os = "macos"))]
fn with_hint(text: String, shortcut: Option<Shortcut>) -> String {
    let gap = if cfg!(windows) { "\t" } else { "     " };
    match shortcut {
        Some(shortcut) => format!("{text}{gap}{shortcut}"),
        None => text,
    }
}

#[cfg(not(target_os = "macos"))]
pub fn build(
    status: Option<&Status>,
    preview: &MenuItem,
    destinations: &mut Vec<(MenuId, [u8; 32])>,
) -> Result<Menu, tray_icon::menu::Error> {
    let menu = Menu::new();
    let remote = status.is_some_and(|s| s.sending.is_some());
    let (direction, accent) =
        status.map_or((Direction::Local, super::artwork::SIGNAL), Status::icon);
    menu.append(&IconMenuItem::with_id(
        "open",
        tr("Open Keywave"),
        true,
        Some(super::artwork::menu_icon(
            direction,
            accent,
            status.is_some_and(|s| s.light),
        )),
        None,
    ))?;
    if let Some(s) = status {
        menu.append(&MenuItem::new(s.summary(), false, None))?;
        menu.append(&PredefinedMenuItem::separator())?;
        if s.paused {
            menu.append(&MenuItem::with_id(
                "retry",
                tr("Resume sharing"),
                true,
                None,
            ))?;
        } else {
            if let Some(source) = &s.receiving {
                menu.append(&MenuItem::new(
                    format!("{} {}", tr("Receiving from"), label(source)),
                    false,
                    None,
                ))?;
            }
            let here = if remote { tr("Return to") } else { "✓" };
            let computer_icon =
                |os, active| Some(super::artwork::computer_icon(os, s.light, active, s.accent));
            menu.append(&IconMenuItem::with_id(
                "home",
                with_hint(
                    format!("{here} {}   ·   {}", label(&s.local), tr("This computer")),
                    Some(s.home),
                ),
                true,
                computer_icon(Some(std::env::consts::OS), !remote),
                None,
            ))?;
            for d in s
                .devices
                .iter()
                .filter(|d| d.availability == Availability::Connected)
            {
                let active = s.sending == Some(d.id);
                let prefix = if active { "✓" } else { "→" };
                let item = IconMenuItem::new(
                    with_hint(format!("{prefix}  {}", label(&d.name)), d.shortcut),
                    !active,
                    computer_icon(d.os.as_deref(), active),
                    None,
                );
                destinations.push((item.id().clone(), d.id));
                menu.append(&item)?;
            }
            if !destinations.is_empty() {
                menu.append(&MenuItem::with_id(
                    "next",
                    with_hint(tr("Next computer").into(), Some(s.next)),
                    true,
                    None,
                ))?;
            }
            let others = s.devices.len() - destinations.len();
            if others > 0 {
                let more = Submenu::new(format!("{}   ·   {others}", tr("Other computers")), true);
                for d in &s.devices {
                    let detail = match d.availability {
                        Availability::Connected => continue,
                        Availability::ReceiveOnly => "Receive only",
                        Availability::Nearby => "Nearby",
                        Availability::Waiting => "Waiting for approval",
                        Availability::Offline => "Offline",
                    };
                    more.append(&IconMenuItem::new(
                        format!("{}   ·   {}", label(&d.name), tr(detail)),
                        false,
                        computer_icon(d.os.as_deref(), false),
                        None,
                    ))?;
                }
                more.append(&PredefinedMenuItem::separator())?;
                more.append(&MenuItem::with_id(
                    "open",
                    tr("Manage computers…"),
                    true,
                    None,
                ))?;
                menu.append(&more)?;
            }
        }
        menu.append(&PredefinedMenuItem::separator())?;
        if !s.paused {
            menu.append(&MenuItem::with_id("pause", tr("Pause sharing"), true, None))?;
        }
        menu.append(preview)?;
        menu.append(&MenuItem::with_id(
            "clipboard-folder",
            tr("Open clipboard folder"),
            true,
            None,
        ))?;
    }
    menu.append(&PredefinedMenuItem::separator())?;
    if let Some(update) = status.and_then(|s| s.update_status) {
        menu.append(&IconMenuItem::with_id(
            "update-status",
            tr(update.label()),
            true,
            (update == UpdateStatus::Available).then(super::artwork::update_menu_icon),
            None,
        ))?;
    }
    menu.append(&MenuItem::with_id(
        "update",
        tr("Check for update…"),
        true,
        None,
    ))?;
    menu.append(&MenuItem::with_id("quit", tr("Quit Keywave"), true, None))?;
    Ok(menu)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn sample() -> Status {
        Status {
            accent: [100, 200, 255],
            light: true,
            tray_light: false,
            language: Default::default(),
            update_status: None,
            update_notice: None,
            local: "Desk".into(),
            target: "Studio".into(),
            sending: None,
            paused: false,
            #[cfg(target_os = "macos")]
            setup: false,
            #[cfg(target_os = "macos")]
            input_blocked: false,
            #[cfg(target_os = "macos")]
            sound: false,
            receiving: None,
            show_focus: true,
            next: Shortcut::function(8).unwrap(),
            home: Shortcut::function(9).unwrap(),
            open_discovery: false,
            devices: [
                (Availability::Nearby, None),
                (Availability::Connected, Some("macos")),
                (Availability::Waiting, None),
                (Availability::Offline, Some("linux")),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (availability, os))| Device {
                id: [i as u8; 32],
                name: "A & B".into(),
                os: os.map(str::to_owned),
                shortcut: None,
                availability,
            })
            .collect(),
        }
    }

    #[test]
    fn icon_and_tooltip_follow_local_routing_and_visibility() {
        let mut status = sample();
        // Another computer announced Studio, but our input is still local.
        assert!(status.tooltip().contains("→   Desk"));
        assert_eq!(status.summary(), "1 connected   ·   Discovery Key enabled");
        assert_eq!(status.icon().0, Direction::Local);
        status.sending = Some([1; 32]);
        assert_eq!(status.icon().0, Direction::Sending);
        assert!(status.tooltip().contains("→   Studio"));
        status.sending = None;
        status.receiving = Some("Office".into());
        status.devices[0].availability = Availability::ReceiveOnly;
        assert_eq!(status.connected(), 2);
        assert_eq!(status.icon().0, Direction::Receiving);
        assert!(status.tooltip().contains("←   Office"));
        status.show_focus = false;
        assert_eq!(status.icon().0, Direction::Local);
        assert!(!status.tooltip().contains("Office"));
        status.show_focus = true;
        status.paused = true;
        assert_eq!(status.icon().0, Direction::Local);
        assert_eq!(status.tooltip(), "Keywave\nSharing paused");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_row_ends_with_its_shortcut_as_it_is_called() {
        let gap = if cfg!(windows) { "\t" } else { "     " };
        let home = with_hint("Desk".into(), Shortcut::function(9));
        assert_eq!(home, format!("Desk{gap}F9"));
        assert_eq!(with_hint("Desk".into(), None), "Desk");
    }

    #[cfg(windows)]
    #[test]
    fn available_update_is_actionable_even_when_sharing_is_paused() {
        let mut status = sample();
        status.paused = true;
        status.update_status = Some(UpdateStatus::Available);
        assert_eq!(
            status.tooltip(),
            "Keywave\nUpdate available\nSharing paused"
        );
        let preview = MenuItem::new("Preview overlay", true, None);
        let menu = build(Some(&status), &preview, &mut vec![]).unwrap();
        let items = menu.items();
        let row = items
            .iter()
            .find(|item| item.id().as_ref() == "update-status")
            .unwrap()
            .as_icon_menuitem()
            .unwrap();
        assert_eq!(row.text(), "Update available");
        assert!(row.is_enabled());
    }

    #[cfg(windows)]
    #[test]
    fn only_connected_computers_get_switch_actions() {
        let mut status = sample();
        let preview = MenuItem::new("Preview overlay", true, None);
        let mut destinations = vec![];
        let menu = build(Some(&status), &preview, &mut destinations).unwrap();
        assert_eq!(destinations.len(), 1);
        assert_eq!(destinations[0].1, [1; 32]);
        assert!(menu.items().iter().any(|item| item.id().as_ref() == "next"));
        let items = menu.items();
        let row = |id: &str| items.iter().find(|item| item.id().as_ref() == id).unwrap();
        assert!(row("clipboard-folder").as_menuitem().unwrap().is_enabled());
        let others = items.iter().find_map(|item| item.as_submenu()).unwrap();
        let others = others.items();
        let devices: Vec<_> = others
            .iter()
            .filter_map(|item| item.as_icon_menuitem())
            .collect();
        assert_eq!(devices.len(), 3);
        assert!(devices.iter().all(|item| !item.is_enabled()));
        status.paused = true;
        let mut paused = vec![];
        let menu = build(Some(&status), &preview, &mut paused).unwrap();
        assert!(paused.is_empty());
        assert!(
            menu.items()
                .iter()
                .any(|item| item.id().as_ref() == "retry")
        );
        assert!(!menu.items().iter().any(|item| item.id().as_ref() == "next"));
    }
}
