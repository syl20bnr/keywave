//! The tray retains the profile lock while a separate UI process asks for
//! explicit consent. Closing the window or failing to launch never resets it.
use anyhow::Result;
use keywave::{language_selector, set_language};
use relay_desktop::{Language, tr};
use std::{
    path::PathBuf,
    process::{Command, Stdio},
};
use ueye::{
    core::theme::{Emphasis, Space},
    host::WindowAction,
    prelude::*,
};

pub const ARG: &str = "--recover-profile";

pub fn confirm() -> Result<bool> {
    let child = Command::new(std::env::current_exe()?)
        .arg(ARG)
        .env("ICED_BACKEND", "tiny-skia")
        .stdin(Stdio::null())
        .output()?;
    Ok(child.status.success() && child.stdout == b"reset\n")
}

#[derive(Clone)]
enum Action {
    Language(Language),
    OpenFolder,
    Author,
    Reset,
    Cancel,
}

struct Recovery {
    folder: PathBuf,
    language: Language,
    done: bool,
    show_path: bool,
}

impl Program for Recovery {
    type Message = Action;

    fn update(&mut self, message: Action) {
        if self.done {
            return;
        }
        match message {
            Action::Language(language) => {
                self.language = language;
                set_language(language);
            }
            Action::OpenFolder => self.show_path = open::that_detached(&self.folder).is_err(),
            Action::Author => {
                let _ = open::that_detached(keywave::chrome::AUTHOR);
            }
            Action::Cancel => self.done = true,
            Action::Reset => {
                println!("reset");
                self.done = true;
            }
        }
    }

    fn view(&self) -> Element<Action> {
        // A broken profile cannot reliably supply a language preference.
        let mut page = Column::new()
            .width(Length::Fill)
            .gap(Space::Named(Size::Lg))
            .child(
                Row::new()
                    .align(Align::Center)
                    .gap(Space::Named(Size::Md))
                    .child(IconView::decorative(Icon::Warning).intent(Intent::Warning))
                    .child(Label::new(tr("Recover your profile"))
                        .weight(Weight::Semibold).size(Size::Lg))
                    .child(language_selector(self.language, Action::Language)),
            )
            .child(Label::new(tr("Keywave cannot read profile.json. You can quit and repair it yourself or start with a new profile.")))
            .child(Label::new(tr("A new profile resets your identity, Discovery Key and settings. You’ll need to pair your computers again.")))
            .child(Label::caption(tr("Before resetting, Keywave saves a private copy as profile-backup-….json in the same folder. Keep it safe.")))
            .child(Button::new(tr("Open profile folder"))
                .emphasis(Emphasis::Soft).on_press(Action::OpenFolder));
        if self.show_path {
            page = page.child(Label::caption(self.folder.display().to_string()));
        }
        page = page.child(
            Row::new()
                .gap(Space::Named(Size::Md))
                .child(Button::new(tr("Quit")).on_press(Action::Cancel))
                .child(
                    Button::new(tr("Create new profile"))
                        .intent(Intent::Danger)
                        .on_press(Action::Reset),
                ),
        );
        let card = keywave::chrome::shimmer(Surface::new().padding(Size::Lg).child(page));
        keywave::chrome::shell(
            ScrollArea::new()
                .width(Length::Fill)
                .height(Length::Fill)
                .child(
                    Column::new()
                        .width(Length::Fill)
                        .padding(Space::Named(Size::Sm))
                        .child(card),
                ),
            Action::Author,
            None,
        )
    }
}

pub fn run(folder: PathBuf) -> Result<()> {
    let language = Language::system();
    set_language(language);
    ueye::host::run_started_with(
        |_| {
            Ok(Recovery {
                folder,
                language,
                done: false,
                show_path: false,
            })
        },
        keywave::chrome::options(
            ThemeConfig::from_json(include_str!("../theme.json")).expect("bundled theme"),
            (520., 488.),
            (440., 360.),
        ),
        |dialog, _, event| {
            keywave::chrome::center(event);
            if dialog.done {
                WindowAction::Close
            } else {
                WindowAction::Default
            }
        },
    )
    .map_err(|error| anyhow::anyhow!("{error}"))
}
