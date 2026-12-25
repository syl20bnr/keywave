//! The computers side by side, drawn with Ueye. The light plays below the names
//! of the Keywave look, and above the cards of the other one.
use iced::{Length as Side, Size, widget::shader};
use iced_wgpu::Renderer;
use ueye::core::heading::Weight;
use ueye::core::primitives::Color;
use ueye::core::recipes::Border;
use ueye::core::theme::{ColorRef, Paint, TintedColor};
use ueye::host::NativeRenderer;
use ueye::primitives::{
    Align, CommonBuilder as _, HostRenderer, HostSlot, Icon, Justify, Label, Length, Overflow,
    Panel, Stack, Wrap,
};
use ueye::{Element, Program, ThemeConfig};

use super::fit;
use super::flight::Row;
use super::light::Light;
use super::name::Names;
use super::switch::Look;

/// Strength of the logo behind a name.
const WATERMARK: f32 = 0.15;
const RADIUS: f32 = 10.;
pub const INK: [u8; 3] = [25, 29, 37];
pub const WHITE: [u8; 3] = [255; 3];

/// One frame of the popup.
#[derive(Clone, Debug, Default)]
pub struct Desk {
    /// In points.
    pub size: [f32; 2],
    pub row: Row,
    pub computers: Vec<(String, Option<String>)>,
    pub to: usize,
    pub accent: [u8; 3],
    pub light: bool,
    pub look: Look,
    pub cards: Vec<Card>,
    pub caret: bool,
    pub lamp: Option<Light>,
    /// Only for the Keywave look.
    pub names: Names,
}

/// How the text and the logo of a card look.
#[derive(Clone, Copy, Debug, Default)]
pub struct Card {
    /// Opacity of what is on the card.
    pub lit: f32,
    pub ink: [u8; 3],
    /// How far the logo hops, in points.
    pub hop: f32,
}

impl Program for Desk {
    type Message = Desk;

    fn update(&mut self, desk: Desk) {
        *self = desk;
    }

    fn view(&self) -> Element<Desk> {
        let lamp = self.lamp.clone().map(|lamp| slot(LIGHT, lamp, self.size));
        let page = Stack::z()
            .width(Length::Px(self.size[0]))
            .height(Length::Px(self.size[1]));
        let computers = self.computers.iter().enumerate();
        match self.look {
            Look::Keywave => page
                .children(lamp)
                .children(computers.filter_map(|(i, (_, os))| self.watermark(i, os.as_deref())))
                .child(slot(NAMES, self.names.clone(), self.size)),
            Look::Glow => page
                .children(computers.map(|(i, computer)| self.card(i, computer, &self.row)))
                .children(lamp),
        }
        .into()
    }
}

const LIGHT: HostRenderer<Light, ()> = HostRenderer::new("light");
const NAMES: HostRenderer<Names, ()> = HostRenderer::new("names");

fn slot<P: 'static>(renderer: HostRenderer<P, ()>, payload: P, size: [f32; 2]) -> Element<Desk> {
    let nothing = Stack::column()
        .width(Length::Px(size[0]))
        .height(Length::Px(size[1]));
    HostSlot::new(renderer.as_name(), renderer, payload, nothing)
        .sized_by_fallback()
        .into()
}

/// Runs a shader of Iced in its place in the view.
struct Shade<P>(std::marker::PhantomData<P>);

impl<P: shader::Program<()> + Clone + 'static> NativeRenderer<Renderer> for Shade<P> {
    type Payload = P;
    type Event = ();

    fn measure(&self, _: &P, available: Size) -> Size {
        available
    }

    fn view<'a>(&'a self, shade: &'a P) -> iced::Element<'a, (), iced::Theme, Renderer> {
        shader::Shader::new(shade.clone())
            .width(Side::Fill)
            .height(Side::Fill)
            .into()
    }
}

/// A window that knows how to draw the light and the names.
pub fn open(gpu: &super::gpu::Gpu) -> super::Window {
    let mut window = gpu.window(Desk::default(), [100., 100.], Desk::theme());
    window.register(LIGHT, Shade(std::marker::PhantomData));
    window.register(NAMES, Shade(std::marker::PhantomData));
    window
}

impl Desk {
    /// Only the cards show, so the picture around them stays clear.
    fn theme() -> ThemeConfig {
        let mut theme = ThemeConfig::default();
        theme.appearance.show_powered_by = false;
        theme.appearance.window_opacity = 0.;
        theme
    }

    /// The logo behind the name on a card that the light draws.
    fn watermark(&self, i: usize, os: Option<&str>) -> Option<Element<Desk>> {
        let card = self.cards.get(i)?;
        let side = fit::LOGO * self.row.card / Row::CARD;
        let lift = match os {
            Some("macos") => fit::APPLE * side,
            _ => 0.,
        };
        let logo = Icon::svg(tinted(watermark(os)?))
            .size(side)
            .color(faded(card.ink, WATERMARK * card.lit))
            .positioned([
                self.row.middle(i) - 0.5 * side,
                0.5 * (self.size[1] - side) - card.hop - lift,
            ])
            .key(format!("logo-{i}"));
        Some(logo.into())
    }

    fn card(&self, i: usize, (name, os): &(String, Option<String>), row: &Row) -> Element<Desk> {
        let on = i == self.to;
        let shows = self.cards.get(i).map_or(0., |card| card.lit);
        let accent = if self.light {
            self.accent.map(|c| (f32::from(c) * 0.72) as u8)
        } else {
            self.accent.map(|c| c + (255 - c) / 4)
        };
        let (surface, rim, ink) = if self.light {
            ([250, 251, 253], [150, 160, 176], INK)
        } else {
            ([19, 18, 24], [92, 90, 112], [255, 255, 255])
        };
        // The scale of a card on a narrow screen.
        let scale = row.card / Row::CARD;
        let size = 21. * scale.max(0.7);
        let logo = logo(os.as_deref()).map(|svg| {
            Icon::svg(tinted(svg))
                .size(15. * scale.max(0.8))
                .color(faded(if on { accent } else { ink }, shows))
                .key(format!("logo-{i}"))
        });
        let label = Label::new(name.clone())
            .size(size)
            .weight(Weight::Semibold)
            .color(faded(ink, shows))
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
                    .child(label),
            );
        if on && self.caret {
            // Typing lands here.
            lines = lines.child(
                Panel::new(Stack::column())
                    .fill(Paint::from(tint(ink, 0.9)))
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
            .positioned([
                row.left + i as f32 * (row.card + row.gap),
                0.5 * (self.size[1] - row.height),
            ])
            // Ueye fades between two colors or shapes of a card. A new key
            // shows the new one at once.
            .key(format!("card-{i}-{}-{}", self.light, row.card))
            .into()
    }
}

fn rgb([r, g, b]: [u8; 3]) -> ColorRef {
    ColorRef::Custom(Color::from_rgb(r, g, b))
}

/// A color with an opacity.
fn faded([r, g, b]: [u8; 3], opacity: f32) -> ColorRef {
    let alpha = (255. * opacity.clamp(0., 1.)).round() as u8;
    ColorRef::Custom(Color::from_rgba_unmultiplied(r, g, b, alpha))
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
        Some("linux") => Some(include_str!("../../icons/tux.svg")),
        os => logo(os),
    }
}

fn logo(os: Option<&str>) -> Option<&'static str> {
    Some(match os? {
        "windows" => include_str!("../../icons/windows.svg"),
        "macos" => include_str!("../../icons/macos.svg"),
        "linux" => include_str!("../../icons/linux.svg"),
        _ => return None,
    })
}
