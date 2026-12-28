//! Linux can enumerate input devices by their stable udev links even before
//! this account can open them. Never request access on startup or on focus.
use super::*;
use relay_keyboard::{NEEDS_KEYBOARD, NEEDS_MOUSE};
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

    fn from_link(link: fs::DirEntry, issues: &[String]) -> Option<Self> {
        let id = link.file_name().into_string().ok()?;
        let kind = Self::kind(&id)?;
        if !issues.iter().any(|s| s == kind) {
            return None;
        }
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
            selected: false,
        })
    }
}

impl InputAccess {
    pub(super) fn scan(issues: &[String]) -> Self {
        if !issues
            .iter()
            .any(|s| matches!(s.as_str(), NEEDS_KEYBOARD | NEEDS_MOUSE))
        {
            return Self::default();
        }
        let mut devices: Vec<_> = fs::read_dir("/dev/input/by-id")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|link| Device::from_link(link, issues))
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

    pub(super) fn refresh(&mut self, issues: &[String]) {
        let mut updated = Self::scan(issues);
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

    pub(super) fn request(&mut self, wake: Option<Arc<dyn Fn() + Send + Sync>>) {
        let ids: Vec<_> = self
            .devices
            .iter()
            .filter(|d| d.selected)
            .map(|d| d.id.clone())
            .collect();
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

    pub(super) fn view(&self, issues: &[String]) -> View {
        let busy = self.pending.is_some();
        let mut body = group().gap(SM).child(section(tr("Input access")));
        if !self.devices.is_empty() {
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
            let mut choices = self.devices.iter().filter(|d| d.kind == issue).peekable();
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
        if !self.devices.is_empty() {
            body = body.child(Label::caption(tr("All apps running as you can read these devices, including keystrokes. Access stays after updates and restarts.")).color(FAINT));
        }
        if let Some(message) = self.feedback {
            body = body.child(Label::new(tr(message)));
        }
        let mut actions = row();
        if !self.devices.is_empty() {
            actions = actions.child(
                page_button(if busy {
                    "Waiting for approval…"
                } else {
                    "Allow selected devices"
                })
                .key("allow-input")
                .intent(Intent::Primary)
                .disabled(busy || !self.devices.iter().any(|d| d.selected))
                .on_press(Message::AllowInputs),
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
