//! Linux can enumerate input devices by their stable udev links even before
//! this account can open them. Never request access on startup or on focus.
use super::*;
use relay_keyboard::{NEEDS_KEYBOARD, NEEDS_MOUSE};
use rustix::fs::{Access, access};
use std::{fs, path::Path, process::Stdio};

const HELPER: &str = "/usr/lib/keywave/keywave-input-access";
const UNAVAILABLE: &str =
    "Couldn’t open the system prompt. Check that Polkit and ACL tools are installed.";
const FAILED: &str = "Couldn’t save access. Check that the devices are connected and try again.";

#[derive(Default)]
pub(super) struct InputAccess {
    devices: Vec<Device>,
    pending: Option<Receiver<Result<(), &'static str>>>,
    feedback: Option<&'static str>,
}

struct Device {
    id: String,
    name: String,
    kind: &'static str,
    readable: bool,
    selected: bool,
}

impl Device {
    fn kind(id: &str) -> Option<&'static str> {
        if !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
        {
            return None;
        }
        match id {
            id if id.ends_with("-event-kbd") => Some(NEEDS_KEYBOARD),
            id if id.ends_with("-event-mouse") => Some(NEEDS_MOUSE),
            _ => None,
        }
    }

    fn from_link(link: fs::DirEntry) -> Option<Self> {
        let id = link.file_name().into_string().ok()?;
        let kind = Self::kind(&id)?;
        let node = link.path().canonicalize().ok()?;
        let event = node.file_name()?.to_str()?;
        event.strip_prefix("event")?.parse::<u32>().ok()?;
        let name = fs::read_to_string(
            Path::new("/sys/class/input")
                .join(event)
                .join("device/name"),
        )
        .ok()?;
        Some(Self {
            id,
            name: name.trim().to_owned(),
            kind,
            readable: access(&node, Access::READ_OK).is_ok(),
            selected: false,
        })
    }
}

impl InputAccess {
    pub(super) fn scan() -> Self {
        let mut devices: Vec<_> = fs::read_dir("/dev/input/by-id")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(Device::from_link)
            .collect();
        devices.sort_by(|a, b| a.id.cmp(&b.id));
        Self::from_devices(devices)
    }

    fn from_devices(mut devices: Vec<Device>) -> Self {
        for kind in [NEEDS_KEYBOARD, NEEDS_MOUSE] {
            let mut matching = devices.iter_mut().filter(|d| d.kind == kind);
            if let Some(only) = matching.next()
                && matching.next().is_none()
            {
                only.selected = true;
            }
        }
        Self {
            devices,
            ..Self::default()
        }
    }

    pub(super) fn refresh(&mut self) {
        let mut updated = Self::scan();
        for device in &mut updated.devices {
            if let Some(previous) = self.devices.iter().find(|d| d.id == device.id) {
                device.selected = previous.selected;
            }
        }
        self.devices = updated.devices;
    }

    pub(super) fn select(&mut self, id: &str, selected: bool) {
        if self.pending.is_none()
            && let Some(d) = self.devices.iter_mut().find(|d| d.id == id)
        {
            d.selected = selected;
            self.feedback = None;
        }
    }

    // Settings grants one explicit interface. Setup may only request
    // checked interfaces from the groups actually shown in the warning.
    fn requested(&self, id: Option<&str>, issues: &[String]) -> Vec<String> {
        self.devices
            .iter()
            .filter(|d| {
                !d.readable
                    && match id {
                        Some(id) => d.id == id,
                        None => d.selected && issues.iter().any(|issue| issue == d.kind),
                    }
            })
            .map(|d| d.id.clone())
            .collect()
    }

    pub(super) fn request(
        &mut self,
        id: Option<&str>,
        issues: &[String],
        wake: Option<Arc<dyn Fn() + Send + Sync>>,
    ) {
        let ids = self.requested(id, issues);
        if ids.is_empty() || self.pending.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.feedback = None;
        std::thread::spawn(move || {
            let _ = tx.send(authorize(&ids));
            if let Some(wake) = wake {
                wake();
            }
        });
    }

    pub(super) fn finished(&mut self) -> bool {
        match self.pending.as_ref().map(Receiver::try_recv) {
            Some(Ok(result)) => self.feedback = result.err(),
            Some(Err(TryRecvError::Disconnected)) => self.feedback = Some(FAILED),
            _ => return false,
        }
        self.pending = None;
        true
    }

    pub(super) fn settings(&self, controls: &Controls) -> View {
        let busy = self.pending.is_some();
        let header = row()
            .child(group().child(section(tr("Input devices"))))
            .child(
                soft("Refresh", Message::CheckInputs)
                    .key("refresh-inputs")
                    .icon(Icon::Refresh)
                    .size(Size::Sm)
                    .disabled(busy),
            );
        let mut intro = group().gap(XS).child(
            Label::caption(tr(
                "Switches only affect Keywave. Linux permissions stay in place.",
            ))
            .color(FAINT),
        );
        if self.devices.iter().any(|d| !d.readable) {
            intro = intro.child(Label::caption(tr("Choosing Allow lets all apps running as you read that device, including keystrokes. Access stays after updates.")).color(FAINT));
        }
        let mut body = group().gap(MD).child(header).child(intro);
        for (kind, label, icon) in [
            (NEEDS_KEYBOARD, "Keyboard", Icon::Keyboard),
            (NEEDS_MOUSE, "Mouse", Icon::Pointer),
        ] {
            let mut rows = group().gap(SM).child(
                row()
                    .gap(SM)
                    .child(IconView::decorative(icon).intent(Intent::Primary))
                    .child(Label::new(tr(label)).weight(Weight::Semibold)),
            );
            let mut devices = self.devices.iter().filter(|d| d.kind == kind).peekable();
            if devices.peek().is_none() {
                rows = rows.child(
                    Label::caption(tr("Connect a device, then choose Refresh.")).color(FAINT),
                );
            }
            for device in devices {
                let id = device.id.clone();
                if device.readable {
                    rows = rows.child(
                        Switch::new(id.clone(), !controls.ignored_inputs.contains(&id))
                            .label(&device.name)
                            .label_first(true)
                            .width(Side::Fill(1.))
                            .icons(true)
                            .on_change(move |enabled| Message::UseInput(id.clone(), enabled)),
                    );
                } else {
                    rows = rows.child(
                        row()
                            .child(group().child(Label::new(&device.name).color(FAINT)))
                            .child(
                                soft("Allow…", Message::AllowInputs(Some(id.clone())))
                                    .key(format!("allow-{id}"))
                                    .accessible_label(format!(
                                        "{} {} {}",
                                        tr("Allow"),
                                        tr(label),
                                        device.name
                                    ))
                                    .intent(Intent::Primary)
                                    .size(Size::Sm)
                                    .disabled(busy),
                            ),
                    );
                }
            }
            if kind == NEEDS_MOUSE {
                body = body.child(Divider::new());
            }
            body = body.child(rows);
        }
        if busy {
            body = body.child(Label::new(tr("Waiting for approval…")));
        } else if let Some(message) = self.feedback {
            body = body.child(Label::new(tr(message)));
        }
        shimmer(Surface::new().padding(Size::Lg).child(body))
    }

    pub(super) fn view(&self, issues: &[String]) -> View {
        let busy = self.pending.is_some();
        let has_choices = self
            .devices
            .iter()
            .any(|d| !d.readable && issues.iter().any(|issue| issue == d.kind));
        let mut body = group().gap(SM).child(section(tr("Input access")));
        if has_choices {
            body = body.child(Label::new(tr("Choose the devices you want to share.")));
        }
        for issue in issues {
            let kind = match issue.as_str() {
                NEEDS_KEYBOARD => "Keyboard",
                NEEDS_MOUSE => "Mouse",
                other => {
                    body = body.child(Label::new(tr(other)));
                    continue;
                }
            };
            let mut choices = self
                .devices
                .iter()
                .filter(|d| d.kind == issue && !d.readable)
                .peekable();
            let granted = self.devices.iter().any(|d| d.kind == issue && d.readable);
            if granted {
                body = body.child(Label::new(tr(if issue == NEEDS_KEYBOARD {
                    "Enable a keyboard in Settings → Input to use shortcuts."
                } else {
                    "Enable a mouse in Settings → Input to share it."
                })));
                if choices.peek().is_none() {
                    continue;
                }
            }
            if choices.peek().is_none() {
                body = body.child(Label::new(tr(if issue == NEEDS_KEYBOARD {
                    "Connect a keyboard for shortcuts, then check again."
                } else {
                    "Connect a mouse, then check again."
                })));
                continue;
            }
            body = body.child(Label::caption(tr(kind)).color(FAINT));
            for device in choices {
                let id = device.id.clone();
                body = body.child(
                    Checkbox::new(id.clone(), device.selected)
                        .label(device.name.clone())
                        .disabled(busy)
                        .on_change(move |checked| Message::SelectInput(id.clone(), checked)),
                );
            }
        }
        if has_choices {
            body = body.child(Label::caption(tr("All apps running as you can read these devices, including keystrokes. Access stays after updates and restarts.")).color(FAINT));
        }
        if let Some(message) = self.feedback {
            body = body.child(Label::new(tr(message)));
        }
        let mut actions = row();
        if has_choices {
            actions = actions.child(
                page_button(if busy {
                    "Waiting for approval…"
                } else {
                    "Allow selected devices"
                })
                .key("allow-input")
                .intent(Intent::Primary)
                .disabled(busy || self.requested(None, issues).is_empty())
                .on_press(Message::AllowInputs(None)),
            );
        }
        body.child(actions.child(soft("Check again", Message::CheckInputs).disabled(busy)))
            .into()
    }
}

fn authorize(ids: &[String]) -> Result<(), &'static str> {
    let mut prompt = std::process::Command::new("/usr/bin/pkexec");
    prompt
        .arg("--disable-internal-agent")
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    if Path::new(HELPER).is_file() {
        prompt.arg(HELPER);
    } else {
        // Standalone and source builds have no installed helper. Use the
        // same fixed program, with device IDs passed only as positional args.
        prompt.args([
            "/usr/bin/sh",
            "-c",
            include_str!("../../packaging/keywave-input-access"),
            "keywave-input-access",
        ]);
    }
    match prompt.args(ids).status().map_err(|_| UNAVAILABLE)?.code() {
        Some(0) => Ok(()),
        Some(126) => Err("Access request canceled."),
        Some(127) => Err(UNAVAILABLE),
        _ => Err(FAILED),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_stable_input_names_can_be_selected() {
        assert_eq!(Device::kind("usb-Board-event-kbd"), Some(NEEDS_KEYBOARD));
        assert_eq!(
            Device::kind("usb-Board-if01-event-mouse"),
            Some(NEEDS_MOUSE)
        );
        for id in [
            "../event-kbd",
            "usb-*-event-mouse",
            "usb-Board-hidraw",
            "usb-Board-mouse",
            "a\n-event-kbd",
        ] {
            assert_eq!(Device::kind(id), None);
        }
    }

    #[test]
    fn ambiguous_interfaces_require_an_explicit_choice() {
        let devices = [
            "usb-one-event-kbd",
            "usb-two-event-kbd",
            "usb-one-event-mouse",
        ]
        .map(|id| Device {
            id: id.into(),
            name: id.into(),
            kind: Device::kind(id).unwrap(),
            readable: false,
            selected: false,
        });
        let mut access = InputAccess::from_devices(devices.into());
        assert!(!access.devices[0].selected && !access.devices[1].selected);
        assert!(access.devices[2].selected);
        access.select("usb-two-event-kbd", true);
        assert!(access.devices[1].selected);
        let (tx, rx) = mpsc::channel();
        access.pending = Some(rx);
        access.select("usb-two-event-kbd", false);
        assert!(access.devices[1].selected);
        assert!(!access.finished());
        tx.send(Err("Access request canceled.")).unwrap();
        assert!(access.finished());
        assert!(access.pending.is_none());
        assert_eq!(access.feedback, Some("Access request canceled."));
        assert!(access.devices[1].selected);
    }

    #[test]
    fn settings_show_both_interfaces_and_grant_only_the_requested_one() {
        let devices = [
            ("usb-board-event-kbd", "Studio keyboard", true),
            ("usb-dongle-if01-event-kbd", "Wireless mouse", false),
            ("usb-board-if01-event-mouse", "Studio keyboard", false),
            ("usb-dongle-event-mouse", "Wireless mouse", true),
        ]
        .map(|(id, name, readable)| Device {
            id: id.into(),
            name: name.into(),
            readable,
            kind: Device::kind(id).unwrap(),
            selected: false,
        });
        let mut access = InputAccess::from_devices(devices.into());
        let keyboard = "usb-board-event-kbd";
        let other = "usb-dongle-if01-event-kbd";
        let mouse = "usb-board-if01-event-mouse";
        access.select(other, true);
        access.select(mouse, true);
        assert_eq!(access.requested(None, &[NEEDS_KEYBOARD.into()]), [other]);
        assert_eq!(access.requested(Some(mouse), &[]), [mouse]);
        assert!(access.requested(Some(keyboard), &[]).is_empty());
        assert!(access.requested(Some("unknown"), &[]).is_empty());

        let state = Snapshot {
            layout: Default::default(),
            local: [1; 32],
            target: [1; 32],
            preferences: Preferences::new("Studio".into()),
            announced_name: String::new(),
            peers: vec![],
            runtime: Default::default(),
            notice: None,
        };
        let mut panel = Panel::new(state, true, "linux");
        panel.tab = 1;
        panel.access = access;
        panel.update(Message::UseInput(keyboard.into(), false));
        assert!(panel.draft.controls.ignored_inputs.contains(keyboard));
        assert!(panel.state.preferences.controls.ignored_inputs.is_empty());
        panel.update(Message::UseInput(keyboard.into(), true));
        assert_eq!(panel.state.preferences, panel.draft);
        let theme = ThemeConfig::from_json(include_str!("../../theme.json")).unwrap();
        let mut window = ueye_iced::headless::HeadlessWindow::new(panel, (540., 890.), theme);
        window.advance(std::time::Duration::from_millis(500));

        let rects = window.rects();
        let row_y = |key: &str| {
            rects
                .iter()
                .find(|(path, _)| path.last().is_some_and(|s| s == key))
                .unwrap_or_else(|| panic!("missing {key}"))
                .1
                .y
        };
        assert!(row_y("preview-sound") < row_y("refresh-inputs"));
        assert!(row_y("refresh-inputs") < row_y(keyboard));
        assert!(row_y(&format!("allow-{other}")) < row_y(&format!("allow-{mouse}")));
        assert!(row_y(&format!("allow-{mouse}")) < row_y("usb-dongle-event-mouse"));
    }

    #[test]
    fn helper_rejects_invalid_requests_before_making_changes() {
        for (uid, id) in [
            ("0", "a-event-kbd"),
            ("-1", "a-event-mouse"),
            ("1000", "../dev/input/event0"),
            ("1000", "*-event-kbd"),
            ("1000", "foo|bar-event-mouse"),
        ] {
            let status = std::process::Command::new("/usr/bin/sh")
                .args([
                    "-c",
                    include_str!("../../packaging/keywave-input-access"),
                    "test",
                    id,
                ])
                .env("PKEXEC_UID", uid)
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(2));
        }
    }
}
