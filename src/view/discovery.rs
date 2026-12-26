//! The private key editor lives only for the duration of the Settings page.
use super::*;

#[derive(Clone)]
pub enum KeyAction {
    Change,
    Input(Zeroizing<String>),
    Apply,
    Regenerate,
    Generate,
    Cancel,
}

#[derive(Default)]
enum Mode {
    #[default]
    Summary,
    Import(Zeroizing<String>),
    Confirm,
    Saving,
    Changed,
    Error(String),
}

#[derive(Default)]
pub(super) struct Discovery {
    current: Option<DiscoveryKey>,
    mode: Mode,
}

impl Discovery {
    /// The headless scene never reads the user's profile or clipboard.
    pub(super) fn scene() -> Self {
        Self {
            current: Some(
                "kw1_AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE"
                    .parse()
                    .unwrap(),
            ),
            ..Self::default()
        }
    }

    fn parse(&self, text: &str) -> Result<DiscoveryKey, &'static str> {
        let key = text.parse()?;
        if self.current.as_ref() == Some(&key) {
            Err("This computer already uses that key.")
        } else {
            Ok(key)
        }
    }

    pub(super) fn receive(&mut self, reply: DiscoveryReply) {
        match reply {
            DiscoveryReply::Current(key) => self.current = Some(key),
            DiscoveryReply::Changed(key) => {
                self.current = Some(key);
                self.mode = Mode::Changed;
            }
            DiscoveryReply::Error(reason) => self.mode = Mode::Error(reason),
        }
    }

    pub(super) fn update(&mut self, action: KeyAction) -> Option<Command> {
        match (&self.mode, action) {
            (Mode::Saving, _) => {}
            (_, KeyAction::Change) => self.mode = Mode::Import(Zeroizing::new(String::new())),
            (Mode::Import(_), KeyAction::Input(value)) => self.mode = Mode::Import(value),
            (Mode::Import(value), KeyAction::Apply) => {
                let key = self.parse(value).ok()?;
                self.mode = Mode::Saving;
                return Some(Command::SetDiscoveryKey(key));
            }
            (Mode::Import(_), KeyAction::Regenerate) => self.mode = Mode::Confirm,
            (Mode::Confirm, KeyAction::Generate) => {
                self.mode = Mode::Saving;
                return Some(Command::RegenerateDiscoveryKey);
            }
            (_, KeyAction::Cancel) => self.mode = Mode::Summary,
            _ => {}
        }
        None
    }

    pub(super) fn view(&self) -> View {
        let mut title = row()
            .gap(SM)
            .child(group().child(section(tr("Discovery Key"))));
        let content = match &self.mode {
            Mode::Import(value) => {
                let validation = self.parse(value);
                let error = if value.is_empty() { None } else { validation.as_ref().err().copied().map(tr) };
                group()
                    .child(title)
                    .child(TextField::new("new-discovery-key", value.as_str())
                        .password(true)
                        .clearable(true)
                        .label(tr("Key from another computer"))
                        .placeholder(tr("Paste a key or leave empty for open discovery"))
                        .on_input(|text| Message::Discovery(KeyAction::Input(Zeroizing::new(text))))
                        .on_submit(Message::Discovery(KeyAction::Apply))
                        .error_if(error))
                    .child(Label::caption(tr(if value.is_empty() {
                        "Open discovery lets anyone on this network see your computer name. Changing modes disconnects peers."
                    } else {
                        "Changing keys disconnects this computer. Pairings stay saved."
                    })).color(FAINT))
                    .child(row().gap(SM)
                        .child(Button::new(tr(if value.is_empty() { "Use open discovery" } else { "Apply key" })).intent(Intent::Primary).size(Size::Sm)
                            .disabled(validation.is_err())
                            .on_press(Message::Discovery(KeyAction::Apply)))
                        .child(soft("Regenerate", Message::Discovery(KeyAction::Regenerate)).size(Size::Sm))
                        .child(cancel()))
            }
            Mode::Confirm => group()
                .child(title)
                .child(Label::new(tr("Generate a new Discovery Key?")).weight(Weight::Semibold))
                .child(Label::new(tr("This computer will disconnect until you share the new key with your other computers. Pairings stay saved.")).color(FAINT))
                .child(row()
                    .child(Button::new(tr("Generate key")).intent(Intent::Danger).size(Size::Sm)
                        .on_press(Message::Discovery(KeyAction::Generate)))
                    .child(cancel())),
            Mode::Saving => group().child(title).child(Label::caption(tr("Changing key…")).color(FAINT)),
            summary => {
                // Encode only when pressed. The key is never a label or an accessibility value.
                let current = self.current.clone();
                title = title
                    .child(CopyButton::lazy(move || current.as_ref().map(DiscoveryKey::encode).unwrap_or_default())
                        .key("copy-discovery-key")
                        .disabled(self.current.as_ref().is_none_or(DiscoveryKey::is_open))
                        .label(tr("Copy key"))
                        .feedback(CopyFeedback::Label)
                        .intent(Intent::Neutral)
                        .size(Size::Sm))
                    .child(soft("Change key", Message::Discovery(KeyAction::Change)).size(Size::Sm));
                let hint = match summary {
                    Mode::Error(reason) => Label::new(tr(reason)).color(ColorRef::Intent(Intent::Warning,IntentSlot::Text)),
                    _ if self.current.as_ref().is_some_and(DiscoveryKey::is_open) =>
                        Label::caption(tr("Open discovery. Anyone on this network can see your name. Pairing is required.")).color(FAINT),
                    Mode::Changed => Label::caption(tr("Key updated. Use the same key on your other computers.")).color(ACCENT),
                    _ => Label::caption(tr("Share this key privately. New computers still need pairing.")).color(FAINT),
                };
                group().gap(XS).child(title).child(hint)
            }
        };
        shimmer(Surface::new().padding(Size::Lg).child(content))
    }
}

fn cancel() -> Button<Message> {
    soft("Cancel", Message::Discovery(KeyAction::Cancel)).size(Size::Sm)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paste(value: String) -> KeyAction {
        KeyAction::Input(Zeroizing::new(value))
    }

    #[test]
    fn import_rejects_bad_or_identical_keys_and_waits_for_the_save_result() {
        let mut editor = Discovery::scene();
        let current = editor.current.clone().unwrap();
        editor.update(KeyAction::Change);
        for invalid in ["kw1_short".into(), current.encode()] {
            editor.update(paste(invalid));
            assert!(editor.update(KeyAction::Apply).is_none());
        }
        let replacement = DiscoveryKey::generate().unwrap();
        editor.update(paste(replacement.encode()));
        assert!(matches!(editor.update(KeyAction::Apply),
            Some(Command::SetDiscoveryKey(key)) if key == replacement));
        assert!(matches!(editor.mode, Mode::Saving));
        assert!(editor.update(KeyAction::Apply).is_none());
        editor.receive(DiscoveryReply::Error("Cannot save".into()));
        assert_eq!(editor.current.as_ref(), Some(&current));
        editor.receive(DiscoveryReply::Changed(replacement.clone()));
        assert_eq!(editor.current.as_ref(), Some(&replacement));
    }

    #[test]
    fn empty_input_switches_to_open_once() {
        let mut editor = Discovery::scene();
        editor.update(KeyAction::Change);
        assert!(matches!(editor.update(KeyAction::Apply),
            Some(Command::SetDiscoveryKey(key)) if key.is_open()));
        editor.receive(DiscoveryReply::Changed(DiscoveryKey::open()));
        editor.update(KeyAction::Change);
        assert!(editor.update(KeyAction::Apply).is_none());
    }

    #[test]
    fn regeneration_requires_confirmation_and_can_be_cancelled() {
        let mut editor = Discovery::scene();
        assert!(editor.update(KeyAction::Generate).is_none());
        for cancel in [true, false] {
            editor.update(KeyAction::Change);
            assert!(editor.update(KeyAction::Regenerate).is_none());
            if cancel {
                editor.update(KeyAction::Cancel);
                assert!(editor.update(KeyAction::Generate).is_none());
            } else {
                assert!(matches!(
                    editor.update(KeyAction::Generate),
                    Some(Command::RegenerateDiscoveryKey)
                ));
            }
        }
    }

    #[test]
    fn leaving_settings_drops_the_key_and_any_paste() {
        let state = Snapshot {
            layout: Default::default(),
            local: [1; 32],
            target: [1; 32],
            preferences: Preferences::new("Desk".into()),
            announced_name: String::new(),
            peers: vec![],
            runtime: Default::default(),
            notice: None,
        };
        let mut panel = Panel::scene(state, true);
        panel.update(Message::Discovery(KeyAction::Change));
        panel.update(Message::Discovery(paste("unfinished".into())));
        panel.update(Message::Settings(false));
        assert!(panel.discovery.current.is_none());
        assert!(matches!(panel.discovery.mode, Mode::Summary));
    }
}
