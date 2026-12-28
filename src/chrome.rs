//! The panel and recovery dialog share one desktop frame.
mod shimmer;

use relay_desktop::tr_with;
pub use shimmer::{ring, shimmer};
use ueye::{
    core::{
        motion::{Ease, Effect, Reduced, SwapKey, Transition},
        theme::{ColorRole, Space},
        token::{Duration, Insets},
    },
    host::HostOptions,
    prelude::*,
    primitives::{CommonBuilder, IconSource, Length as PrimitiveLength, Panel, Pressable},
    state::WindowControlPosition,
    tree::NodeKind,
};

pub const AUTHOR: &str = "https://github.com/syl20bnr";

/// Options of the only window of a process, which opens right after.
pub fn options(theme: ThemeConfig, size: (f32, f32), min_size: (f32, f32)) -> HostOptions {
    #[cfg(target_os = "macos")]
    relay_desktop::center_next_window(size.0 == min_size.0);
    HostOptions {
        title: "Keywave".into(),
        app_id: Some("keywave".into()),
        icon: Some(include_bytes!("../brand/icon.png").as_slice().into()),
        // This misses the middle on macOS when the displays have different
        // pixel densities.
        centered: !cfg!(target_os = "macos"),
        size,
        min_size: Some(min_size),
        fixed_width: size.0 == min_size.0,
        // Like Track, avoid a full-window multisample pass per canvas layer.
        antialiasing: false,
        theme,
        window_control_position: WindowControlPosition::TopRight,
        window_corner_cut: shimmer::CUT,
        ..Default::default()
    }
}

pub(crate) fn mark<M>() -> ueye::primitives::Icon<M> {
    ueye::primitives::Icon::svg(include_bytes!("../brand/mark.svg").as_slice())
        .own_colors(true)
        .size(Size::Xxl)
}

// Keep the title bar button and its hit area in place. Its default click
// reaction would run on the replacement icon after the page changes.
fn animate_navigation_icon<M>(element: &mut Element<M>) {
    if let NodeKind::Icon(icon) = element.kind_mut()
        && let IconSource::Named(glyph) = icon.source
    {
        let motion = &mut icon.common.motion;
        let fade = Effect::Fade { from: 0.0 };
        motion.reaction = None;
        motion.swap = Some(SwapKey(glyph as u64));
        motion.exit = Some(
            Transition::new(
                &[Effect::Scale { from: 1.18 }, fade],
                Duration::Custom(200),
                Ease::Bezier(0.32, 0., 0.65, 1.),
            )
            .reduced(Reduced::Instant)
            .into(),
        );
        motion.enter = Some(
            Transition::new(&[fade], Duration::Custom(140), Ease::Standard)
                .delay(Duration::Custom(80))
                .reduced(Reduced::Instant)
                .into(),
        );
        motion.enter_at = Some(f64::MIN); // No fade on first mount.
        return;
    }
    for child in element.children_mut() {
        animate_navigation_icon(child);
    }
}

/// Who made Keywave, below every page. `browse` opens their profile.
fn credit<M: Clone + 'static>(browse: M) -> Element<M> {
    // It stays behind everything else.
    let faint = ColorRef::Role(ColorRole::TextFaint);
    let logo = ueye::primitives::Icon::svg(include_bytes!("../brand/github.svg").as_slice());
    let profile = Pressable::new(
        Row::new()
            .align(Align::Center)
            .gap(Space::Named(Size::Xs))
            .child(logo.size(Size::Sm).color(faint))
            .child(Label::caption("syl20bnr").color(faint)),
    )
    .key("author")
    .label("GitHub, syl20bnr")
    .tooltip(AUTHOR)
    .on_press(browse);
    let line = Row::new()
        .align(Align::Center)
        .gap(Space::Named(Size::Sm))
        .child(Label::caption(tr_with("Created by {}", "Sylvain Benner")).color(faint))
        .child(profile);
    Column::new()
        .width(Length::Fill)
        .align(Align::Center)
        .padding_symmetric(Space::Named(Size::Lg), Space::Named(Size::Sm))
        .child(line)
        .into()
}

/// A page between the title bar and the credit. `browse` opens `AUTHOR`.
pub fn shell<M: Clone + 'static>(
    content: impl Into<Element<M>>,
    browse: M,
    actions: impl IntoIterator<Item = IconButton<M>>,
    fixed_width: bool,
) -> Element<M> {
    let content = Column::new()
        .width(Length::Fill)
        .height(Length::Fill)
        .gap(Space::Custom(0.))
        .child(content)
        .child(credit(browse));
    let shell = Shell::new(content).padding(Space::Custom(0.));
    let room = ueye::state::window_titlebar();
    let mut actions = actions.into_iter().peekable();
    if room.is_none() && actions.peek().is_none() {
        return shimmer::window(shell);
    }
    // Keep the draggable panel against the window edges. Only its contents
    // are inset, so the caption buttons stay put as the page scrolls.
    let left = room.map_or(24., |r| (r.left + 12.).max(24.));
    let right = match room {
        // AppKit measures its own buttons, including their outer margins.
        #[cfg(target_os = "macos")]
        Some(r) if r.left == 0. && r.right > 0. => r.right,
        Some(r) if r.left == 0. && r.right > 0. => {
            // Ueye scales the controls and 24pt of extra drag space together.
            // Reserve just the controls. The middle of the bar still drags.
            let controls = WindowControlPosition::TopRight;
            let strip = if fixed_width {
                2. * controls.button_width_points()
            } else {
                controls.strip_width_points()
            };
            r.right * strip / (strip + 24.)
        }
        _ => 12.,
    };
    let compact = ueye::state::ViewThread::current()
        .viewport()
        .is_some_and(|[width, _]| width - left - right < 300.);
    let mut bar = Row::new()
        .width(Length::Fill)
        .align(Align::Center)
        .gap(Space::Named(Size::Sm))
        .child(mark())
        .child(
            Column::new().width(Length::Fill).child(
                Label::new("Keywave")
                    .size(if compact { Size::Sm } else { Size::Md })
                    .weight(Weight::Bold),
            ),
        );
    for button in actions {
        let mut button = button.into();
        animate_navigation_icon(&mut button);
        bar = bar.child(button);
    }
    let inset = Space::Named(Size::Md);
    let header = Panel::new(bar)
        .width(PrimitiveLength::FILL)
        .padding(Insets::new(
            inset,
            Space::Custom(right),
            inset,
            Space::Custom(left),
        ))
        .window_titlebar(true)
        .center_window_controls(true)
        .key("titlebar");
    shimmer::window(shell.header(header))
}
