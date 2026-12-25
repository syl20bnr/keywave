use super::*;
use std::path::Path;

fn vibe_selector(selected: Vibe, enabled: bool) -> View {
    let choices = Vibe::ALL.map(|vibe| Choice::new(vibe.label(), vibe.label()));
    Select::new("vibe", choices)
        .label(tr("Vibe"))
        .label_visible(false)
        .size(Size::Sm)
        .width(Length::Pixels(170.))
        .disabled(!enabled)
        .selected(selected.label())
        .on_select(move |key| {
            let vibe = Vibe::ALL
                .into_iter()
                .find(|v| v.label() == key.as_str())
                .unwrap_or(selected);
            Message::Vibe(vibe)
        })
        .into()
}

impl Panel {
    pub(super) fn record(&mut self, assignment: Assignment) {
        // An answer to a window that has closed since must not count.
        let last = self.state.runtime.recorded.map_or(0, |(number, _)| number);
        self.prompts = self.prompts.max(last) + 1;
        self.recording = Some((assignment, self.prompts));
        self.submit(Command::Record(self.prompts));
    }

    /// Put the answer to the open prompt into the draft.
    pub(super) fn collect_shortcut(&mut self) {
        let Some((number, shortcut)) = self.state.runtime.recorded else {
            return;
        };
        let Some((assignment, _)) = self.recording.take_if(|(_, prompt)| *prompt == number) else {
            return;
        };
        let Some(shortcut) = shortcut else { return };
        let controls = &mut self.draft.controls;
        match assignment {
            Assignment::Next => controls.next = shortcut,
            Assignment::Home => controls.home = shortcut,
            Assignment::Share => controls.share = shortcut,
            Assignment::Direct(id) => {
                let shortcut = Some(shortcut);
                controls.set_rule(
                    id,
                    Rule {
                        shortcut,
                        ..controls.rule(id)
                    },
                );
            }
        }
    }

    /// A button that shows a shortcut and waits for another one.
    fn shortcut(&self, assignment: Assignment, shortcut: Option<Shortcut>) -> View {
        let recording = self.recording.is_some_and(|(a, _)| a == assignment);
        let label = match shortcut {
            _ if recording => tr("Press a key…").into(),
            Some(shortcut) => shortcut.to_string(),
            None => tr("None").into(),
        };
        Button::new(label)
            .key(format!("record-{assignment:?}"))
            .size(Size::Sm)
            .emphasis(Emphasis::Soft)
            .intent(if recording {
                Intent::Primary
            } else {
                Intent::Neutral
            })
            // The keyboard is out of reach then.
            .disabled(self.state.runtime.paused)
            .on_press(Message::Record(assignment))
            .into()
    }

    pub(super) fn controls(&self) -> View {
        let c = &self.draft.controls;
        let modes = [Mode::Both, Mode::Keyboard, Mode::Mouse];
        let clone = c.clone();
        let mut controls = group()
            .gap(SM)
            .child(section(tr("Switching")))
            .child(segment(
                "mode",
                ["Both", "Keyboard", "Mouse"],
                modes.iter().position(|m| m == &c.mode).unwrap(),
                move |i| {
                    Message::Controls(Controls {
                        mode: modes[i],
                        ..clone.clone()
                    })
                },
            ))
            .children(
                [
                    (Assignment::Next, "Next computer", c.next),
                    (Assignment::Home, "Return here", c.home),
                    (Assignment::Share, "Send clipboard", c.share),
                ]
                .map(|(assignment, label, shortcut)| {
                    row()
                        .child(group().child(Label::new(tr(label))))
                        .child(self.shortcut(assignment, Some(shortcut)))
                        .into()
                }),
            )
            .child(
                Label::caption(tr(
                    "Click a shortcut, then press any key or combination. Esc cancels.",
                ))
                .color(FAINT),
            )
            .child(
                Checkbox::new("sound", self.draft.sound)
                    .label(tr("Play a sound when switching"))
                    .on_change(Message::Sound),
            )
            .child(
                row()
                    .child(group().child(Label::new(tr("Vibe"))))
                    .child(vibe_selector(self.draft.vibe, self.draft.sound)),
            )
            .child(
                row()
                    .child(
                        Slider::new("volume", self.draft.volume.into(), 0.0..=100.)
                            .label(tr("Volume"))
                            .step(5.)
                            .decimals(0)
                            .suffix(tr("%"))
                            .width(Length::Fill)
                            .disabled(!self.draft.sound)
                            .on_change(|volume| Message::Volume(volume as u8)),
                    )
                    .child(
                        soft(
                            "Preview",
                            Message::Send(Command::Preview(self.draft.clone())),
                        )
                        .key("preview-sound")
                        .size(Size::Sm)
                        .disabled(!self.draft.sound),
                    ),
            );
        let mut peers: Vec<_> = self.state.peers.iter().filter(|p| p.trusted).collect();
        if peers.len() > 1 {
            peers.sort_by_key(|p| {
                (
                    c.order
                        .iter()
                        .position(|id| id == &p.id)
                        .unwrap_or(usize::MAX),
                    p.name.to_lowercase(),
                    p.id,
                )
            });
            controls = controls.child(
                row()
                    .child(group().child(Label::new(tr("Cycle order"))))
                    .child(
                        soft(
                            "Alphabetical",
                            Message::Controls(Controls {
                                order: vec![],
                                ..c.clone()
                            }),
                        )
                        .size(Size::Sm)
                        .disabled(c.order.is_empty()),
                    ),
            );
            for (i, peer) in peers.iter().enumerate() {
                let mut order: Vec<_> = peers.iter().map(|p| p.id).collect();
                order.swap(i, i.saturating_sub(1));
                controls = controls.child(
                    row().child(group().child(Label::new(&peer.name))).child(
                        soft(
                            "Move up",
                            Message::Controls(Controls { order, ..c.clone() }),
                        )
                        .size(Size::Sm)
                        .disabled(i == 0),
                    ),
                );
            }
        }
        shimmer(Surface::new().padding(Size::Lg).child(controls))
    }

    /// Who gets the clipboard of this computer, and where others arrive.
    pub(super) fn sharing(&self) -> View {
        let c = &self.draft.controls;
        let recipients = [Recipients::None, Recipients::All, Recipients::Selected];
        let choose = c.clone();
        let mut card = group()
            .gap(SM)
            .child(section(tr("Send clipboard to")))
            .child(segment(
                "recipients",
                ["None", "All", "Selected"],
                recipients.iter().position(|r| *r == c.recipients).unwrap(),
                move |i| {
                    Message::Controls(Controls {
                        recipients: recipients[i],
                        ..choose.clone()
                    })
                },
            ));
        let behavior = match c.recipients {
            Recipients::None => tr("This computer never sends its clipboard. Your other computers can still send theirs here.").into(),
            Recipients::All => tr_with("{} sends what you copied to any of your trusted computers. If several are connected, a list asks which one, or all of them.", c.share),
            Recipients::Selected => tr_with("{} sends what you copied only to the computers you check here. If several of them are connected, a list asks which one, or all of them.", c.share),
        };
        card = card.child(Label::caption(behavior).color(FAINT));
        if c.recipients == Recipients::None {
            return shimmer(Surface::new().padding(Size::Lg).child(card));
        }
        if c.recipients == Recipients::Selected {
            for peer in self.state.peers.iter().filter(|p| p.trusted) {
                let (id, r) = (peer.id, c.rule(peer.id));
                card = card.child(
                    Checkbox::new(format!("send-{id:?}"), r.send)
                        .label(&peer.name)
                        .on_change(move |send| Message::Rule(id, Rule { send, ..r })),
                );
            }
        }
        card = card.child(
            Label::caption(tr(
                "This includes text, images and files. Copied text can include passwords.",
            ))
            .color(FAINT),
        );
        let folder = self.draft.clipboard_folder();
        let home = directories::UserDirs::new();
        let shown = home
            .and_then(|home| Some(folder.strip_prefix(home.home_dir()).ok()?.to_owned()))
            .map_or_else(|| folder.clone(), |rest| Path::new("~").join(rest));
        let mut actions = row()
            .gap(SM)
            .child(soft("Change folder…", Message::ChooseFolder).size(Size::Sm))
            .child(soft("Open folder", Message::OpenFolder).size(Size::Sm));
        if self.draft.clipboard_folder.is_some() {
            actions = actions.child(soft("Use default", Message::DefaultFolder).size(Size::Sm));
        }
        card = card
            .child(Divider::new())
            .child(section(tr("Save received clipboards in")))
            .child(
                Label::caption(tr("What your other computers send is ready to paste here. A copy is also saved in this folder."))
                    .color(FAINT),
            )
            .child(Label::code(shown.display().to_string()).color(FAINT))
            .child(actions);
        shimmer(Surface::new().padding(Size::Lg).child(card))
    }

    pub(super) fn choose_folder(&mut self) {
        // One dialog at a time.
        if self.folder.is_some() {
            return;
        }
        let (chosen, folder) = mpsc::channel();
        self.folder = Some(folder);
        let (title, wake) = (tr("Save received clipboards in"), self.wake.clone());
        std::thread::spawn(move || {
            if let Some(folder) = ueye::FolderPicker::pick(title) {
                let _ = chosen.send(folder);
            }
            drop(chosen);
            if let Some(wake) = wake {
                wake();
            }
        });
    }

    pub(super) fn peer_controls(&self, id: Id) -> View {
        let r = self.draft.controls.rule(id);
        let mut direct = row()
            .gap(SM)
            .child(group().child(Label::new(tr("Switch directly"))))
            .child(self.shortcut(Assignment::Direct(id), r.shortcut));
        if r.shortcut.is_some() {
            let none = Rule {
                shortcut: None,
                ..r
            };
            direct = direct.child(
                IconButton::new(Icon::Close, tr("Remove shortcut"))
                    .key(format!("remove-{id:?}"))
                    .size(Size::Sm)
                    .intent(Intent::Neutral)
                    .on_press(Message::Rule(id, none)),
            );
        }
        let speeds = [50, 75, 100, 150, 200];
        group()
            .child(direct)
            .child(Label::caption(tr("Pointer speed on this computer")).color(FAINT))
            .child(segment(
                &format!("speed-{id:?}"),
                speeds
                    .map(|speed| format!("{speed}{}", tr("%")))
                    .each_ref()
                    .map(String::as_str),
                speeds.iter().position(|n| *n == r.speed).unwrap_or(2),
                move |i| {
                    Message::Rule(
                        id,
                        Rule {
                            speed: speeds[i],
                            ..r
                        },
                    )
                },
            ))
            .child(
                Checkbox::new(format!("receive-{id:?}"), r.receive)
                    .label(tr("Allow this computer to control mine"))
                    .on_change(move |receive| Message::Rule(id, Rule { receive, ..r })),
            )
            .child(
                Checkbox::new(format!("clipboard-{id:?}"), r.clipboard)
                    .label(tr("Share clipboard text when switching"))
                    .on_change(move |clipboard| Message::Rule(id, Rule { clipboard, ..r })),
            )
            .child(
                Label::caption(tr(
                    "Enable on both computers. Copied text can include passwords.",
                ))
                .color(FAINT),
            )
            .into()
    }
}
