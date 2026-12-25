//! The computers side by side, drawn with Ueye. The light plays above them.
use ueye::core::heading::Weight;
use ueye::core::primitives::Color;
use ueye::core::recipes::Border;
use ueye::core::theme::{ColorRef, Paint, TintedColor};
use ueye::primitives::{
    Align, CommonBuilder as _, Icon, Justify, Label, Length, Overflow, Panel, Stack, TextAlign,
    Wrap,
};
use ueye::{Element, Program, ThemeConfig};

use crate::fit;
use crate::flight::Row;
use crate::protocol::{Computer, Look};

pub const RADIUS: f32 = 10.;
const INK: [u8; 3] = [25, 29, 37];

#[derive(Clone, Debug, Default)]
pub struct Desk {
    pub computers: Vec<Computer>,
    pub to: usize,
    pub accent: [u8; 3],
    pub light: bool,
    pub look: Look,
    /// In percent.
    pub size: u32,
    pub page: f32,
}

impl Program for Desk {
    type Message = Desk;

    fn update(&mut self, desk: Desk) {
        *self = desk;
    }

    fn view(&self) -> Element<Desk> {
        let row = Row::new(self.computers.len(), self.page, self.look, self.size);
        let cards = Stack::row()
            .gap(row.gap)
            .children(
                self.computers
                    .iter()
                    .enumerate()
                    .map(|(i, computer)| match self.look {
                        Look::Keywave => self.label(i, computer, &row),
                        Look::Glow => self.card(i, computer, &row),
                    }),
            );
        Stack::column()
            .width(Length::Fill(1.))
            .height(Length::Fill(1.))
            .align(Align::Center)
            .justify(Justify::Center)
            .child(cards)
            .into()
    }
}

impl Desk {
    /// Only the cards show, so the page around them stays clear.
    pub fn theme() -> ThemeConfig {
        let mut theme = ThemeConfig::default();
        theme.appearance.show_powered_by = false;
        theme.appearance.window_opacity = 0.;
        theme
    }

    /// The name on a card that the canvas draws. The page puts the logo behind it
    /// in the middle.
    fn label(&self, i: usize, computer: &Computer, row: &Row) -> Element<Desk> {
        let ink = rgb(if self.light { INK } else { [255; 3] });
        let scale = row.card / Row::CARD;
        let logo = watermark(computer.os.as_deref()).map(|svg| {
            Icon::svg(tinted(svg))
                .size(fit::LOGO * scale)
                .color(ink)
                .key(format!("logo-{i}"))
        });
        let size = fit::size(self.computers.iter().map(|c| c.name.as_str()));
        let width = fit::width(&computer.name, size);
        let mut name = Label::new(computer.name.clone())
            .size(size * scale.max(0.6))
            .align(TextAlign::Center)
            .line_height(fit::LINE)
            .weight(Weight::Bold)
            .color(ink)
            .wrap(Wrap::Word)
            .max_lines(fit::LINES)
            .overflow(Overflow::Ellipsis)
            .key(format!("name-{i}"));
        // Lines that break leave no empty space beside them.
        if let Some(width) = width {
            name = name.width(Length::Px(width * scale.max(0.6)));
        }
        let line = Stack::row()
            .width(Length::Fill(1.))
            .height(Length::Fill(1.))
            .align(Align::Center)
            .justify(Justify::Center)
            .children(logo)
            .child(name);
        Panel::new(line)
            .padding(fit::PADDING * scale)
            .width(Length::Px(row.card))
            .height(Length::Px(row.height))
            .key(format!("card-{i}"))
            .into()
    }

    fn card(&self, i: usize, computer: &Computer, row: &Row) -> Element<Desk> {
        let on = i == self.to;
        let accent = rgb(if self.light {
            self.accent.map(|c| (f32::from(c) * 0.72) as u8)
        } else {
            self.accent.map(|c| c + (255 - c) / 4)
        });
        let (surface, rim, ink) = if self.light {
            ([250, 251, 253], [150, 160, 176], INK)
        } else {
            ([19, 18, 24], [92, 90, 112], [255, 255, 255])
        };
        // The scale of a card on a narrow screen.
        let scale = row.card / Row::CARD;
        let size = 21. * scale.max(0.7);
        let logo = logo(computer.os.as_deref()).map(|svg| {
            Icon::svg(tinted(svg))
                .size(15. * scale.max(0.8))
                .color(if on { accent } else { rgb(ink) })
                .key(format!("logo-{i}"))
        });
        let name = Label::new(computer.name.clone())
            .size(size)
            .weight(Weight::Semibold)
            .color(rgb(ink))
            .wrap(Wrap::Word)
            .max_lines(2)
            .overflow(Overflow::Ellipsis)
            .key(format!("name-{i}"));
        let mut lines = Stack::column()
            .gap(9. * scale)
            .width(Length::Fill(1.))
            .child(
                Stack::row()
                    .gap(9. * scale)
                    .align(Align::Center)
                    .justify(Justify::Start)
                    .width(Length::Fill(1.))
                    .children(logo)
                    .child(name),
            );
        if on {
            // Typing lands here.
            lines = lines.child(
                Panel::new(Stack::column())
                    .fill(Paint::from(rgb(ink)))
                    .corners(1.)
                    .width(Length::Px(8. * scale))
                    .height(Length::Px(17. * scale))
                    .key("caret"),
            );
        }
        Panel::new(lines)
            .fill(Paint::from(tint(surface, 0.96)))
            .border(Border::all(1., tint(rim, 0.55)))
            .corners(RADIUS * row.zoom)
            .padding(16. * scale)
            .width(Length::Px(row.card))
            .height(Length::Px(row.height))
            .key(format!("card-{i}"))
            .into()
    }
}

fn rgb([r, g, b]: [u8; 3]) -> ColorRef {
    ColorRef::Custom(Color::from_rgb(r, g, b))
}

fn tint(color: [u8; 3], alpha: f32) -> TintedColor {
    rgb(color).alpha(alpha)
}

/// Takes the color of the text around it.
fn tinted(svg: &str) -> Vec<u8> {
    svg.replace("<path", "<path fill=\"currentColor\"")
        .into_bytes()
}

/// Only large, filled shapes still show when they are this faint.
fn watermark(os: Option<&str>) -> Option<&'static str> {
    match os {
        Some("linux") => Some(include_str!("tux.svg")),
        os => logo(os),
    }
}

fn logo(os: Option<&str>) -> Option<&'static str> {
    Some(match os? {
        "windows" => include_str!("../../crates/desktop/icons/windows.svg"),
        "macos" => include_str!("../../crates/desktop/icons/macos.svg"),
        "linux" => include_str!("../../crates/desktop/icons/linux.svg"),
        _ => return None,
    })
}
