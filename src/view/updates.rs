use super::*;
use crate::update::{Change, ChangeKind};
use ueye::core::heading::TextAlign;

const REPOSITORY: &str = "https://github.com/syl20bnr/keywave";
const RELEASES: &str = "https://github.com/syl20bnr/keywave/releases";
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// `xtask notices` writes this file.
const THIRD_PARTY: &str = include_str!("../../THIRD-PARTY-NOTICES.txt");
/// The line between two licenses.
const NOTICE_RULE: &str =
    "\n========================================================================\n";

fn version(caption: &str, number: &str, color: ColorRef) -> Column<Message> {
    group()
        .align(Align::Center)
        .gap(XS)
        .child(section(tr(caption)).color(FAINT))
        .child(
            Label::new(format!("v{number}"))
                .size(Size::Md)
                .weight(Weight::Semibold)
                .color(color),
        )
}

fn release_notes(changes: &[Change]) -> View {
    let mut notes = group().gap(LG).child(section(tr("What’s new")));
    for kind in ChangeKind::ALL {
        let mut entries = changes.iter().filter(|c| c.kind == kind).peekable();
        if entries.peek().is_none() {
            continue;
        }
        let icon = match kind {
            ChangeKind::Feature => Icon::Star,
            ChangeKind::Fix => Icon::Tools,
            ChangeKind::Improvement => Icon::Chart,
            ChangeKind::Maintenance => Icon::Hammer,
            ChangeKind::Other => Icon::FileText,
        };
        let mut items = group().child(
            Badge::new(tr(kind.title()))
                .icon(icon)
                .intent(Intent::Primary)
                .emphasis(Emphasis::Solid),
        );
        for change in entries {
            items = items.child(Label::new(&change.summary));
        }
        notes = notes.child(items);
    }
    shimmer(
        Surface::new()
            .padding(Size::Xl)
            .corner_radius(Size::Lg)
            .child(notes),
    )
}

impl Panel {
    pub(super) fn update_button(&self) -> Option<IconButton<Message>> {
        matches!(self.state.runtime.update, UpdateStatus::Available(_)).then(|| {
            IconButton::new(Icon::Download, tr("Update available"))
                .key("review-update")
                .intent(Intent::Primary)
                .emphasis(Emphasis::Soft)
                .patch(|patch| {
                    patch.with_surface(|surface| {
                        surface.with_marks(|marks| marks.paint(page_background()))
                    })
                })
                .on_press(Message::ReviewUpdate)
        })
    }

    pub(super) fn update_card(&self) -> Option<View> {
        let runtime = &self.state.runtime;
        let UpdateStatus::Available(release) = &runtime.update else {
            return None;
        };
        if runtime.dismissed_update.as_ref() == Some(&release.version) {
            return None;
        }
        let details = group()
            .gap(XS)
            .child(Label::new(tr("Update available")).weight(Weight::Semibold))
            .child(Label::caption(format!("Keywave v{}", release.version)).color(FAINT));
        let review = Button::new(tr("Review"))
            .key("review-release")
            .size(Size::Sm)
            .intent(Intent::Primary)
            .trailing_icon(Icon::ArrowRight)
            .on_press(Message::ReviewUpdate);
        let dismiss = IconButton::new(Icon::Close, tr("Dismiss update"))
            .key("dismiss-update")
            .size(Size::Sm)
            .intent(Intent::Neutral)
            .on_press(Message::DismissUpdate(release.version.clone()));
        Some(shimmer(
            Surface::new()
                .key("update-card")
                .padding_symmetric(Size::Lg, Size::Md)
                .corner_radius(Size::Lg)
                .child(
                    row()
                        .child(
                            IconView::decorative(Icon::Download)
                                .size(Size::Lg)
                                .intent(Intent::Primary),
                        )
                        .child(details)
                        .child(review)
                        .child(dismiss),
                ),
        ))
    }

    pub(super) fn dismiss_update(&mut self, version: String) {
        let runtime = &mut self.state.runtime;
        if let UpdateStatus::Available(release) = &runtime.update
            && version == release.version
            && runtime.dismissed_update.as_ref() != Some(&version)
        {
            runtime.dismissed_update = Some(version.clone());
            self.submit(Command::DismissUpdate(version));
        }
    }

    pub(super) fn about(&self) -> View {
        shimmer(
            Surface::new()
                .padding(Size::Lg)
                .corner_radius(Size::Lg)
                .child(
                    group()
                        .gap(LG)
                        .child(row().child(mark()).child(
                            group().gap(XS).child(section(tr("About Keywave"))).child(
                                Label::caption(format!("v{VERSION}   ·   MIT")).color(FAINT),
                            ),
                        ))
                        .child(
                            row()
                                .gap(SM)
                                .child(
                                    Button::new(tr("Check for update…"))
                                        .on_press(Message::Send(Command::CheckUpdate))
                                        .key("check-update")
                                        .intent(Intent::Primary)
                                        .full_width(true)
                                        .icon(Icon::Refresh),
                                )
                                .child(
                                    soft("GitHub", Message::Browse(REPOSITORY))
                                        .icon(Icon::ExternalLink),
                                ),
                        )
                        .child(self.third_party()),
                ),
        )
    }

    /// The licenses of the software and fonts in Keywave.
    fn third_party(&self) -> Collapsible<Message> {
        let notices = Collapsible::new("third-party", tr("Third-party notices"))
            .bare(true)
            .open(self.notices)
            .on_toggle(Message::Notices);
        if !self.notices {
            return notices;
        }
        // One label for each paragraph, so that only the visible ones are drawn.
        let mut text = group().gap(SM).padding_symmetric(ZERO, SM);
        for part in THIRD_PARTY.split(NOTICE_RULE) {
            for paragraph in part.split("\n\n").map(|p| p.trim_matches('\n')) {
                if !paragraph.is_empty() {
                    text = text.child(Label::caption(paragraph).color(FAINT));
                }
            }
            text = text.child(Divider::new());
        }
        notices.child(
            ScrollArea::new()
                .key("third-party-text")
                .width(Length::Fill)
                .height(Length::Pixels(260.))
                .child(text),
        )
    }

    pub(super) fn update_page(&self) -> Column<Message> {
        let status = &self.state.runtime.update;
        let title = match status {
            UpdateStatus::Idle | UpdateStatus::Checking => "Checking for updates…",
            UpdateStatus::Current => "Keywave is up to date",
            UpdateStatus::Available(_) => "Update available",
            UpdateStatus::Installing => "Updating Keywave…",
            UpdateStatus::Failed(_) => "Update failed",
        };
        let mut info = group().align(Align::Center).gap(MD);
        let (label, dismiss) = match status {
            UpdateStatus::Available(release) => ("Later", Some(release.version.clone())),
            UpdateStatus::Checking | UpdateStatus::Installing => ("Run in background", None),
            _ => ("Done", None),
        };
        let mut footer = row()
            .gap(SM)
            .child(page_soft(label, Message::CloseUpdate(dismiss)).full_width(true));
        let detail = |label: &str| Label::new(tr(label)).align(TextAlign::Center);
        let installed = version("Installed", VERSION, ColorRef::Role(ColorRole::Text));
        match status {
            UpdateStatus::Available(release) => {
                info = info.child(
                    row()
                        .child(installed)
                        .child(
                            IconView::decorative(Icon::ArrowRight)
                                .size(Size::Lg)
                                .intent(Intent::Primary),
                        )
                        .child(version("Available", &release.version, ACCENT)),
                );
                if let Some(reason) = &release.obstacle {
                    info = info.child(detail(reason));
                } else {
                    info = info.child(detail(
                        "Keywave will restart automatically. Unsaved settings will be lost.",
                    ));
                    footer = footer.child(
                        page_button("Update & restart")
                            .key("install-update")
                            .full_width(true)
                            .icon(
                                (self.draft.language() == Language::English)
                                    .then_some(Icon::Download),
                            )
                            .intent(Intent::Primary)
                            .on_press(Message::Send(Command::InstallUpdate(
                                release.version.clone(),
                            ))),
                    );
                }
            }
            UpdateStatus::Failed(error) => {
                info = info
                    .child(
                        IconView::decorative(Icon::Warning)
                            .size(Size::Xl)
                            .intent(Intent::Warning),
                    )
                    .child(detail(error));
                footer = footer.child(
                    page_soft("Try again", Message::Send(Command::CheckUpdate))
                        .full_width(true)
                        .icon(Icon::Refresh)
                        .intent(Intent::Primary),
                );
            }
            UpdateStatus::Current => {
                info = info
                    .child(
                        IconView::decorative(Icon::Check)
                            .size(Size::Xl)
                            .intent(Intent::Primary),
                    )
                    .child(installed)
                    .child(detail("You have the latest stable release."))
            }
            _ => {
                info = info
                    .child(installed)
                    .child(
                        Progress::new(None)
                            .bounce(true)
                            .show_value(false)
                            .intent(Intent::Primary)
                            .width(Length::Fill),
                    )
                    .child(detail(if matches!(status, UpdateStatus::Installing) {
                        "Downloading and verifying the update. Keywave will restart automatically."
                    } else {
                        "Looking for a newer stable release on GitHub."
                    }));
            }
        }
        let mut page = group()
            .gap(XL)
            .child(signal_heading(tr(title)))
            .child(shimmer(
                Surface::new()
                    .padding(Size::Lg)
                    .corner_radius(Size::Lg)
                    .child(info),
            ))
            .child(footer);
        if let UpdateStatus::Available(release) = status
            && !release.changes.is_empty()
        {
            page = page.child(release_notes(&release.changes));
        }
        page.child(
            page_soft("Release notes on GitHub", Message::Browse(RELEASES))
                .full_width(true)
                .icon(Icon::ExternalLink)
                .emphasis(Emphasis::Ghost),
        )
    }
}
