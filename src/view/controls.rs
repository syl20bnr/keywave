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
        let controls = group()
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
                    .child(Label::new(tr("Volume")))
                    .child(
                        Slider::new("volume", self.draft.volume.into(), 0.0..=100.)
                            .label(tr("Volume"))
                            .label_visible(false)
                            .show_value(false)
                            .step(5.)
                            .decimals(0)
                            .suffix(tr("%"))
                            .width(Length::Fill)
                            .disabled(!self.draft.sound)
                            .on_change(|volume| Message::Volume(volume as u8)),
                    )
                    // Keep the rail the same length as the percentage changes.
                    .child(group().width(Length::Pixels(48.)).child(Label::new(format!(
                        "{}{}",
                        self.draft.volume,
                        tr("%")
                    ))))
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
        let switching = shimmer(Surface::new().padding(Size::Lg).child(controls));
        #[cfg(target_os = "linux")]
        if self.local_os == "linux" {
            return group()
                .gap(LG)
                .child(switching)
                .child(self.access.settings(c))
                .into();
        }
        switching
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
        // "None" only disables the manual shortcut. Its usual explanation
        // would be misleading when a switch still sends a snapshot.
        if c.recipients != Recipients::None || !c.rules.iter().any(|(_, r)| r.clipboard) {
            card = card.child(Label::caption(behavior).color(FAINT));
        }
        // Without the choice of a folder there is nothing to say about it, but
        // never hide that Keywave deletes files.
        let sends = c.recipients != Recipients::None;
        if !sends
            && !c.rules.iter().any(|(_, r)| r.clipboard_files)
            && self.draft.clipboard_expiry.is_none()
        {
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
        if sends {
            card = card.child(
                Label::caption(tr(
                    "This includes text, images and files. Copied text can include passwords.",
                ))
                .color(FAINT),
            );
        }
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
            .child(actions)
            .child(Divider::new())
            .children(self.expiry());
        shimmer(Surface::new().padding(Size::Lg).child(card))
    }

    /// When to delete received clipboards.
    fn expiry(&self) -> Vec<View> {
        // The amounts are where each unit starts.
        let units = [
            (TimeUnit::Minutes, "Minutes", 30),
            (TimeUnit::Hours, "Hours", 24),
            (TimeUnit::Days, "Days", 7),
        ];
        let expiry = self.draft.clipboard_expiry;
        let chosen = expiry.and_then(|e| units.iter().position(|(unit, ..)| *unit == e.unit));
        let choices = segment(
            "expiry",
            ["Never", units[0].1, units[1].1, units[2].1],
            chosen.map_or(0, |i| i + 1),
            move |i| {
                let unit = i.checked_sub(1).map(|i| units[i]);
                Message::Expiry(unit.map(|(unit, _, amount)| Expiry { amount, unit }))
            },
        );
        let mut choice = row().gap(SM).child(group().child(choices));
        let mut caption = None;
        if let (Some(Expiry { amount, unit }), Some(i)) = (expiry, chosen) {
            choice = choice.child(
                NumberField::new("expiry-amount", amount.into(), 1. ..=Expiry::LIMIT.into())
                    .label(tr(units[i].1))
                    .label_visible(false)
                    .stepper_labels(tr("Decrease"), tr("Increase"))
                    .width(Length::Pixels(118.))
                    .on_change(move |amount| {
                        let amount = amount as u32;
                        Message::Expiry(Some(Expiry { amount, unit }))
                    }),
            );
            let text = tr(
                "Keywave permanently deletes the files it saved once they are this old. Files you changed or moved stay.",
            );
            caption = Some(Label::caption(text).color(FAINT).into());
        }
        let title = section(tr("Delete received clipboards after"));
        let parts = [title.into(), choice.into()].into_iter();
        parts.chain(caption).collect()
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
            if let Some(folder) = ueye::FolderPicker::pick_titled(title) {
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
                    .on_change(move |clipboard| {
                        Message::Rule(
                            id,
                            Rule {
                                clipboard,
                                clipboard_files: clipboard && r.clipboard_files,
                                ..r
                            },
                        )
                    }),
            )
            .child(
                Checkbox::new(format!("clipboard-files-{id:?}"), r.clipboard_files)
                    .label(tr("Include files and images when switching"))
                    .on_change(move |clipboard_files| {
                        Message::Rule(
                            id,
                            Rule {
                                clipboard: clipboard_files || r.clipboard,
                                clipboard_files,
                                ..r
                            },
                        )
                    }),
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
