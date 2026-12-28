#[cfg(target_os = "macos")]
pub(crate) use super::platform::menu::build;
use relay_keyboard::Shortcut;

#[cfg(not(target_os = "macos"))]
use super::artwork::{Picture, icon_bitmap, native_icon};
use super::{artwork::Direction, connected_count, tr};
#[cfg(not(target_os = "macos"))]
use tray_icon::menu::{
    CheckMenuItem, Error, IconMenuItem, IsMenuItem, Menu, MenuId, MenuItem, PredefinedMenuItem,
    Submenu,
};
#[cfg(not(target_os = "macos"))]
use ueye::core::semantic::Icon;

const PREVIEW: &str = "preview";

/// The row that previews the switch popup. It also tells when that fails.
#[cfg(not(target_os = "macos"))]
pub(crate) type PreviewItem = IconMenuItem;
#[cfg(target_os = "macos")]
pub(crate) type PreviewItem = tray_icon::menu::MenuItem;

pub(crate) fn preview_item() -> PreviewItem {
    #[cfg(not(target_os = "macos"))]
    return IconMenuItem::with_id(PREVIEW, tr("Preview overlay"), true, None, None);
    #[cfg(target_os = "macos")]
    tray_icon::menu::MenuItem::with_id(PREVIEW, tr("Preview overlay"), true, None)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub accent: [u8; 3],
    pub light: bool,
    /// Whether the taskbar that holds the tray icon is light.
    pub tray_light: bool,
    pub monochrome_tray: bool,
    pub language: crate::Language,
    pub update_status: Option<UpdateStatus>,
    /// The version whose desktop notification has not been dismissed yet.
    pub update_notice: Option<String>,
    pub local: String,
    pub target: String,
    pub sending: Option<[u8; 32]>,
    pub paused: bool,
    pub setup: bool,
    pub input_blocked: bool,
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

const HERE: &str = if cfg!(target_os = "macos") {
    "This Mac"
} else {
    "This computer"
};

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

    /// The state in a word, and what it is about.
    pub(crate) fn headline(&self) -> (&'static str, String) {
        if self.setup {
            let text = if cfg!(target_os = "macos") {
                "Set up this Mac to share input"
            } else {
                "Set up this computer to share input"
            };
            ("Setup", tr(text).into())
        } else if self.input_blocked {
            ("Paused", tr("Allow input sharing").into())
        } else if self.paused {
            ("Paused", format!("{} · {}", tr(HERE), self.local))
        } else if let Some(name) = &self.receiving {
            ("Active", format!("{} {name}", tr("Receiving from")))
        } else if self.sending.is_some() {
            ("Active", format!("{} {}", tr("Sending to"), self.target))
        } else {
            let mode = if self.open_discovery {
                "Open discovery"
            } else {
                "Private discovery"
            };
            (
                "Ready",
                format!("{} · {}", connected_count(self.connected()), tr(mode)),
            )
        }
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

/// Stands between the text of a row and its detail, unlike in any name.
#[cfg(not(target_os = "macos"))]
pub(crate) const DETAIL: &str = "   ·   ";

/// The menu that Windows and Linux show, with the rows of the macOS one.
#[cfg(not(target_os = "macos"))]
pub(crate) enum Row {
    Separator,
    Status,
    Item(Item),
    More(Item, Vec<Row>),
}

#[cfg(not(target_os = "macos"))]
pub(crate) struct Item {
    pub id: String,
    pub text: String,
    pub detail: Option<&'static str>,
    pub picture: Picture,
    pub checked: bool,
    /// A setting to turn on and off.
    switch: bool,
    shortcut: Option<Shortcut>,
}

#[cfg(not(target_os = "macos"))]
impl Item {
    fn new(id: &str, text: impl Into<String>, picture: Picture) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            detail: None,
            picture,
            checked: false,
            switch: false,
            shortcut: None,
        }
    }

    /// The whole row for a screen reader, and for a menu that the system draws.
    fn label(&self) -> String {
        let mut text = label(&self.text);
        if let Some(detail) = self.detail {
            text = format!("{text}{DETAIL}{}", tr(detail));
        }
        // Linux menus can't have both a check mark and a logo.
        if self.checked && !self.switch && cfg!(target_os = "linux") {
            text = format!("✓  {text}");
        }
        with_hint(text, self.shortcut)
    }

    fn native(&self) -> Box<dyn IsMenuItem> {
        let (id, text) = (self.id.as_str(), self.label());
        if self.switch || (self.checked && cfg!(windows)) {
            Box::new(CheckMenuItem::with_id(id, text, true, self.checked, None))
        } else {
            Box::new(IconMenuItem::with_id(id, text, true, self.icon(), None))
        }
    }

    fn icon(&self) -> Option<tray_icon::menu::Icon> {
        // The desktop picks the background, so a midtone has to fit all.
        Some(native_icon(&self.picture.draw(16, [115, 125, 139])))
    }
}

#[cfg(not(target_os = "macos"))]
fn action(id: &str, text: &str, icon: Icon) -> Row {
    Row::Item(Item::new(id, tr(text), Picture::Symbol(icon)))
}

#[cfg(not(target_os = "macos"))]
fn computers(s: &Status, destinations: &mut Vec<(MenuId, [u8; 32])>) -> Vec<Row> {
    let here = s.sending.is_none() && s.receiving.is_none();
    let mut rows = vec![Row::Item(Item {
        detail: Some(if here { HERE } else { "Return here" }),
        checked: here,
        shortcut: Some(s.home),
        ..Item::new(
            "home",
            &s.local,
            Picture::computer(Some(std::env::consts::OS)),
        )
    })];
    let (connected, others): (Vec<_>, Vec<_>) = s
        .devices
        .iter()
        .partition(|d| d.availability == Availability::Connected);
    for d in &connected {
        // A desktop can still show a former menu, so a position is not enough.
        let id: String = d.id.iter().map(|byte| format!("{byte:02x}")).collect();
        let checked = s.sending == Some(d.id);
        // Choosing the current destination again must not restart its route.
        if !checked {
            destinations.push((MenuId::new(&id), d.id));
        }
        rows.push(Row::Item(Item {
            checked,
            shortcut: d.shortcut,
            ..Item::new(&id, &d.name, Picture::computer(d.os.as_deref()))
        }));
    }
    if !connected.is_empty() {
        rows.push(Row::Item(Item {
            shortcut: Some(s.next),
            ..Item::new(
                "next",
                tr("Next computer"),
                Picture::Symbol(Icon::ArrowRight),
            )
        }));
    }
    if !others.is_empty() {
        let title = format!("{} ({})", tr("Other computers"), others.len());
        let mut more = vec![];
        for d in others {
            let detail = match d.availability {
                Availability::Connected => continue,
                Availability::ReceiveOnly => "Receive only",
                Availability::Nearby => "Nearby",
                Availability::Waiting => "Waiting for approval",
                Availability::Offline => "Offline",
            };
            more.push(Row::Item(Item {
                detail: Some(detail),
                ..Item::new("computers", &d.name, Picture::computer(d.os.as_deref()))
            }));
        }
        more.push(Row::Separator);
        more.push(action("computers", "Manage computers…", Icon::Settings));
        rows.push(Row::More(
            Item::new("", title, Picture::Symbol(Icon::Monitor)),
            more,
        ));
    }
    rows.push(Row::Separator);
    rows
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn rows(
    status: Option<&Status>,
    destinations: &mut Vec<(MenuId, [u8; 32])>,
) -> Vec<Row> {
    let mut rows = vec![];
    if let Some(s) = status {
        rows.extend([Row::Status, Row::Separator]);
        if s.setup {
            rows.push(action("computers", "Finish setup…", Icon::Sparkles));
        } else if s.paused {
            rows.push(action("retry", "Resume sharing", Icon::PlayOutline));
        } else {
            rows.extend(computers(s, destinations));
            rows.push(action("pause", "Pause sharing", Icon::Pause));
        }
        if !s.setup {
            rows.push(action(PREVIEW, "Preview overlay", Icon::Copy));
            rows.push(action(
                "clipboard-folder",
                "Open clipboard folder",
                Icon::Folder,
            ));
            for (text, icon, checked, on, off) in [
                (
                    "Sound on switch",
                    Icon::Volume,
                    s.sound,
                    "sound-on",
                    "sound-off",
                ),
                (
                    "Show input direction",
                    Icon::Width,
                    s.show_focus,
                    "focus-on",
                    "focus-off",
                ),
            ] {
                rows.push(Row::Item(Item {
                    checked,
                    switch: true,
                    ..Item::new(
                        if checked { off } else { on },
                        tr(text),
                        Picture::Symbol(icon),
                    )
                }));
            }
        }
        rows.push(Row::Separator);
    }
    if !status.is_some_and(|s| s.setup) {
        rows.push(action("open", "Open Keywave", Icon::PanelLeft));
        rows.push(action("settings", "Settings…", Icon::Settings));
    }
    rows.push(match status.and_then(|s| s.update_status) {
        Some(update) => action("update-status", update.label(), Icon::Download),
        None => action("update", "Check for update…", Icon::Refresh),
    });
    rows.push(Row::Separator);
    rows.push(action("quit", "Quit Keywave", Icon::LogOut));
    rows
}

#[cfg(not(target_os = "macos"))]
pub fn build(
    status: Option<&Status>,
    preview: &PreviewItem,
    destinations: &mut Vec<(MenuId, [u8; 32])>,
) -> Result<Menu, Error> {
    let menu = Menu::new();
    for row in rows(status, destinations) {
        match row {
            Row::Separator => menu.append(&PredefinedMenuItem::separator())?,
            Row::Status => {
                let Some(s) = status else { continue };
                let (direction, accent) = s.icon();
                let logo = native_icon(&icon_bitmap(direction, 16, accent, s.light));
                let (state, detail) = s.headline();
                let title = format!("Keywave{DETAIL}{}", tr(state));
                let detail = label(&detail);
                // Windows draws two lines on this row. Linux needs two rows.
                let (title, detail) = if cfg!(windows) {
                    (format!("{title}{DETAIL}{detail}"), None)
                } else {
                    (title, Some(detail))
                };
                menu.append(&IconMenuItem::new(title, false, Some(logo), None))?;
                if let Some(detail) = detail {
                    menu.append(&MenuItem::new(detail, false, None))?;
                }
            }
            Row::Item(item) if item.id == PREVIEW => {
                preview.set_icon(item.icon());
                menu.append(preview)?;
            }
            Row::Item(item) => menu.append(&*item.native())?,
            Row::More(item, rows) => {
                let more = Submenu::new(item.label(), true);
                more.set_icon(item.icon());
                for row in rows {
                    match row {
                        Row::Item(item) => more.append(&*item.native())?,
                        _ => more.append(&PredefinedMenuItem::separator())?,
                    }
                }
                menu.append(&more)?;
            }
        }
    }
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
            monochrome_tray: false,
            language: Default::default(),
            update_status: None,
            update_notice: None,
            local: "Desk".into(),
            target: "Studio".into(),
            sending: None,
            paused: false,
            setup: false,
            input_blocked: false,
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

    /// The row of the connected computer in the sample.
    #[cfg(not(target_os = "macos"))]
    fn peer() -> String {
        "01".repeat(32)
    }

    #[cfg(not(target_os = "macos"))]
    fn ids(status: &Status) -> Vec<String> {
        rows(Some(status), &mut vec![])
            .into_iter()
            .map(|row| match row {
                Row::Separator => "-".into(),
                Row::Status => "status".into(),
                Row::Item(item) => item.id,
                Row::More(_, rows) => format!("more {}", rows.len()),
            })
            .collect()
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_menu_has_the_rows_of_the_one_on_macos() {
        let mut status = sample();
        let end = "- open settings update - quit";
        let all = "status - home peer next more 5 - pause preview clipboard-folder \
                   sound-on focus-off";
        assert_eq!(
            ids(&status).join(" "),
            format!("{all} {end}").replace("peer", &peer())
        );
        status.paused = true;
        status.sound = true;
        status.update_status = Some(UpdateStatus::Available);
        assert_eq!(
            ids(&status).join(" "),
            "status - retry preview clipboard-folder sound-off focus-off \
             - open settings update-status - quit"
        );
        assert_eq!(
            status.tooltip(),
            "Keywave\nUpdate available\nSharing paused"
        );
        status.setup = true;
        status.update_status = None;
        assert_eq!(ids(&status).join(" "), "status - computers - update - quit");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_check_mark_shows_where_input_goes() {
        let mut status = sample();
        let menu = |status: &Status| {
            let mut destinations = vec![];
            let checks = rows(Some(status), &mut destinations)
                .into_iter()
                .filter_map(|row| match row {
                    Row::Item(item) if !item.switch && item.checked => Some(item.id),
                    _ => None,
                });
            (checks.collect::<Vec<_>>(), destinations)
        };
        let (checks, destinations) = menu(&status);
        assert_eq!(checks, ["home"]);
        assert_eq!(destinations, [(MenuId::new(peer()), [1; 32])]);
        status.sending = Some([1; 32]);
        let (checks, destinations) = menu(&status);
        assert_eq!(checks, [peer()]);
        assert!(destinations.is_empty());
        status.sending = None;
        status.receiving = Some("Office".into());
        assert!(menu(&status).0.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn the_native_menu_has_every_row_in_order() {
        let status = sample();
        let menu = build(Some(&status), &preview_item(), &mut vec![]).unwrap();
        let items = menu.items();
        assert_eq!(items.len(), rows(Some(&status), &mut vec![]).len());
        let header = items[0].as_icon_menuitem().unwrap();
        assert!(!header.is_enabled());
        assert_eq!(
            header.text(),
            "Keywave   ·   Ready   ·   1 connected · Private discovery"
        );
        let home = items[2].as_check_menuitem().unwrap();
        assert!(home.is_checked());
        // The library leaves out the shortcut here, but not in the menu.
        assert_eq!(home.text(), "Desk   ·   This computer");
        let more = items.iter().find_map(|item| item.as_submenu()).unwrap();
        let more = more.items();
        let nearby = more[0].as_icon_menuitem().unwrap();
        assert_eq!(nearby.text(), "A && B   ·   Nearby");
        assert_eq!(nearby.id().as_ref(), "computers");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_native_menu_marks_the_destination_beside_its_logo() {
        let mut status = sample();
        status.sending = Some([1; 32]);
        let menu = build(Some(&status), &preview_item(), &mut vec![]).unwrap();
        let items = menu.items();
        let text = |index: usize| items[index].as_icon_menuitem().unwrap().text();
        assert_eq!(text(0), "Keywave   ·   Active");
        assert_eq!(items[1].as_menuitem().unwrap().text(), "Sending to Studio");
        assert_eq!(text(3), "Desk   ·   Return here     F9");
        assert_eq!(text(4), "✓  A && B");
        let checks = items.iter().filter_map(|item| item.as_check_menuitem());
        let checks: Vec<_> = checks.map(|item| item.is_checked()).collect();
        assert_eq!(checks, [false, true]);
    }
}
