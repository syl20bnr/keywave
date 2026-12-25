//! The invitation to sponsor Keywave, on the About page and once by itself.
use super::{sponsors::SPONSORS, *};
use crate::chrome::ring;
use ueye::{
    core::heading::TextAlign,
    primitives::{CommonBuilder, Image, ImageFit, Length as Extent, Stack},
    tree::ImageSource,
};

pub(super) const SPONSOR: &str = "https://github.com/sponsors/syl20bnr";
const PICTURE: f32 = 44.;
/// The picture with the light around it.
const RING: f32 = 56.;
const PER_ROW: usize = 6;

fn sponsor(place: usize, (url, picture): (&'static str, &'static [u8])) -> View {
    let login = url.rsplit('/').next().unwrap_or(url);
    let picture = Image::new(ImageSource::Bytes {
        name: format!("{login}.png"),
        mime: "image/png".into(),
        bytes: picture.into(),
    })
    .decorative()
    .fit(ImageFit::Cover)
    .corners(ueye::core::token::Corner::custom(PICTURE / 2.))
    .width(Extent::Px(PICTURE))
    .height(Extent::Px(PICTURE));
    let face = Stack::z()
        .width(Extent::Px(RING))
        .height(Extent::Px(RING))
        .child(
            Column::new()
                .padding(Space::Custom((RING - PICTURE) / 2.))
                .child(picture),
        )
        .child(ring(place));
    Pressable::new(face)
        .key(login)
        .label(format!("GitHub, {login}"))
        .tooltip(format!("@{login}"))
        .on_press(Message::Browse(url))
        .into()
}

fn sponsors() -> View {
    // Rows of about the same length.
    let rows = SPONSORS.len().div_ceil(PER_ROW).max(1);
    let mut faces = group().align(Align::Center).gap(SM);
    let people: Vec<_> = SPONSORS.iter().copied().enumerate().collect();
    for people in people.chunks(people.len().div_ceil(rows).max(1)) {
        faces = faces.child(
            Row::new()
                .gap(SM)
                .children(people.iter().map(|&(place, person)| sponsor(place, person))),
        );
    }
    group()
        .align(Align::Center)
        .gap(MD)
        .child(section(tr("Thank you to my amazing sponsors!")))
        .child(faces)
        .into()
}

fn centered(text: &str) -> Label<Message> {
    Label::new(tr(text)).align(TextAlign::Center)
}

fn invitation() -> Column<Message> {
    group()
        .gap(LG)
        .align(Align::Center)
        .child(centered(
            "Keywave is free and open source. If it makes your desk a little happier, you can sponsor me on GitHub. Every bit helps!",
        ))
        .child(
            Button::new(tr("Sponsor me on GitHub"))
                .key("sponsor")
                .size(Size::Lg)
                .full_width(true)
                .intent(Intent::Primary)
                .icon(Icon::Heart)
                .on_press(Message::Sponsor),
        )
}

fn card(content: Column<Message>) -> View {
    shimmer(
        Surface::new()
            .padding(Size::Lg)
            .corner_radius(Size::Lg)
            .child(content),
    )
}

impl Panel {
    pub(super) fn support_card(&self) -> View {
        let title = Row::new()
            .align(Align::Center)
            .gap(SM)
            .child(
                IconView::decorative(Icon::Heart)
                    .size(Size::Lg)
                    .intent(Intent::Primary),
            )
            .child(section(tr("Support Keywave")));
        card(
            group()
                .gap(LG)
                .align(Align::Center)
                .child(title)
                .child(invitation())
                .child(sponsors()),
        )
    }

    /// Keywave shows this page once, after a week.
    pub(super) fn support_page(&self) -> View {
        let week = group()
            .gap(LG)
            .align(Align::Center)
            .child(centered(
                "Your keyboard and mouse have been surfing between your computers for a whole week. How cool is that?!",
            ))
            .child(invitation())
            .child(
                centered(
                    "And the best part: this is the only time Keywave will ever ask on this computer. Promise!",
                )
                .color(FAINT),
            )
            .child(sponsors());
        let page = group()
            .gap(MD)
            .padding_symmetric(Space::Custom(PAGE_MARGIN - Preview::MARGIN), LG)
            .child(signal_heading(tr("One week together!")))
            .child(self.popup(tr("Thank you!"), self.state.preferences.accent.rgb(), true))
            .child(aside(card(week)));
        let close = page_soft("Keep surfing", Message::CloseSupport)
            .key("close-support")
            .full_width(true);
        // The way out stays in sight in a small window.
        panel_page(
            group()
                .height(Length::Fill)
                .gap(ZERO)
                .child(
                    ScrollArea::new()
                        .key("support-scroll")
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .child(page),
                )
                .child(group().padding_symmetric(XL, MD).child(close)),
        )
    }
}
