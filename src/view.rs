use super::*;
use crate::chrome::{mark, shimmer};
use relay_desktop::{
    Highlight, Look, OsLogo, Preview, PreviewScene, connected_count, language, tr, tr_with,
};
use std::{
    cell::RefCell,
    io::{self, BufRead, Write},
    sync::{
        Arc, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
};
use ueye::{
    core::{
        frame::{EventFlow, WindowEvent, WindowRequest},
        state::{StateSlot, StateStyle},
        theme::{ColorRole, Emphasis, Hue, Paint, Space},
    },
    host::LiveFrame,
    prelude::*,
    primitives::{HostSlot, Length as Side, Panel as Swatch, Pressable, Stack},
};
use zeroize::Zeroizing;

mod controls;
mod discovery;
#[cfg(target_os = "linux")]
mod input_access;
mod places;
mod setup;
mod sponsors;
mod support;
mod updates;
use discovery::{Discovery, KeyAction};
use places::Arranging;

const ZERO: Space = Space::Custom(0.);
const XS: Space = Space::Named(Size::Xs);
const SM: Space = Space::Named(Size::Sm);
const MD: Space = Space::Named(Size::Md);
const LG: Space = Space::Named(Size::Lg);
const XL: Space = Space::Named(Size::Xl);
const PANEL_WIDTH: f32 = 540.;
// Keep the entire thumb inside Ueye's five-point resize border. The
// remaining 16 points of the usual 24-point inset stay inside the scroll.
const GUTTER: f32 = 8.;
const PAGE_WIDTH: f32 = PANEL_WIDTH - 2. * GUTTER;
const ACCENT: ColorRef = ColorRef::Intent(Intent::Primary, IntentSlot::Text);
const FAINT: ColorRef = ColorRef::Role(ColorRole::TextFaint);

pub struct Panel {
    state: Snapshot,
    local_os: &'static str,
    draft: Preferences,
    settings: bool,
    tab: usize,
    notices: bool,
    support: bool,
    edit_peer: Option<Id>,
    updates: bool,
    troubleshooting: bool,
    confirm: Option<Id>,
    outbound: bool,
    incoming: Option<Receiver<Update>>,
    discovery: Discovery,
    error: Option<String>,
    /// The control that waits for a shortcut, and the number of its prompt.
    recording: Option<(Assignment, u64)>,
    /// The number of the last prompt.
    prompts: u64,
    /// The folder dialog runs on its own thread.
    folder: Option<Receiver<PathBuf>>,
    #[cfg(target_os = "linux")]
    access: input_access::InputAccess,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
    /// The view decides what the preview shows and how wide it is.
    preview: RefCell<Preview>,
    frame: RefCell<Option<LiveFrame>>,
    arranging: Arranging,
}

/// What a shortcut does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Assignment {
    Next,
    Home,
    Share,
    Direct(Id),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Update {
    Devices(Box<Snapshot>),
    Discovery(DiscoveryReply),
    #[serde(skip)]
    Settings(bool),
}

#[derive(Clone)]
pub enum Message {
    Settings(bool),
    Tab(usize),
    Notices(bool),
    Sponsor,
    CloseSupport,
    EditPeer(Option<Id>),
    ReviewUpdate,
    DismissUpdate(String),
    CloseUpdate(Option<String>),
    Diagnostics,
    Browse(&'static str),
    #[cfg(target_os = "macos")]
    OpenPrivacy(&'static str),
    #[cfg(target_os = "linux")]
    SelectInput(String, bool),
    #[cfg(target_os = "linux")]
    UseInput(String, bool),
    #[cfg(target_os = "linux")]
    AllowInputs(Option<String>),
    #[cfg(target_os = "linux")]
    CheckInputs,
    Discovery(KeyAction),
    Name(String),
    Language(Language),
    Controls(Controls),
    Sound(bool),
    Vibe(Vibe),
    Volume(u8),
    Rule(Id, Rule),
    Arrange(places::Gesture),
    Space(u8),
    Record(Assignment),
    PlayPreview,
    ChooseFolder,
    OpenFolder,
    DefaultFolder,
    Expiry(Option<Expiry>),
    Outbound(bool),
    StartAtLogin(bool),
    ShowFocus(bool),
    MonochromeTray(bool),
    Accent(Accent),
    Saturation(u8),
    Background(usize),
    Duration(u32),
    Look(Look),
    Highlight(Highlight),
    OverlaySize(u32),
    Confirm(Option<Id>),
    Send(Command),
}

type View = Element<Message>;

fn panel_shell(
    content: impl Into<View>,
    actions: impl IntoIterator<Item = IconButton<Message>>,
) -> View {
    chrome::shell(content, Message::Browse(chrome::AUTHOR), actions, true)
}

fn eyebrow(text: &str) -> Label<Message> {
    Label::new(tr(text))
        .size(Size::Xxs)
        .weight(Weight::Bold)
        .color(ACCENT)
}

fn row() -> Row<Message> {
    Row::new().align(Align::Center).width(Length::Fill).gap(MD)
}

fn group() -> Column<Message> {
    Column::new().width(Length::Fill).gap(SM)
}

// Also limit the content when a tiling window manager gives us extra room.
fn panel_page(content: impl Into<View>) -> View {
    Page::new()
        .max_width(PAGE_WIDTH)
        .height(Length::Fill)
        .padding_symmetric(Space::Custom(GUTTER), ZERO)
        .child(content)
        .into()
}

fn scrolling_page(key: &'static str, page: Column<Message>) -> View {
    scroll(key, page.padding_symmetric(LG, XL))
}

fn scroll(key: &'static str, page: Column<Message>) -> View {
    panel_page(
        ScrollArea::new()
            .key(key)
            .width(Length::Fill)
            .height(Length::Fill)
            .child(page),
    )
}

/// Indent the content beside the preview, whose image reaches further out.
fn aside(content: impl Into<View>) -> Column<Message> {
    group().padding_symmetric(LG, ZERO).child(content)
}

fn wave(right: bool, color: ColorRef, size: Size) -> ueye::primitives::Icon<Message> {
    let svg = if right {
        include_bytes!("../brand/wave-right.svg").as_slice()
    } else {
        include_bytes!("../brand/wave-left.svg").as_slice()
    };
    ueye::primitives::Icon::svg(svg).size(size).color(color)
}

fn signal_heading(title: &str) -> View {
    let size = if title.chars().count() > 22 {
        Size::Md
    } else {
        Size::Lg
    };
    group()
        .align(Align::Center)
        .child(
            Row::new()
                .gap(MD)
                .align(Align::Center)
                .child(wave(false, ACCENT, Size::Xxl))
                .child(Label::new(title).size(size).weight(Weight::Bold))
                .child(wave(true, ACCENT, Size::Xxl)),
        )
        .into()
}

fn soft(label: &str, message: Message) -> Button<Message> {
    Button::new(tr(label))
        .emphasis(Emphasis::Soft)
        .on_press(message)
}

// Corner marks cover the underlying fill. Buttons outside a card sit
// directly on the page, whose background differs in both themes.
fn page_background() -> StateStyle<Paint> {
    StateStyle::from_base(ColorRef::Role(ColorRole::Background).into())
}

fn page_button(label: &str) -> Button<Message> {
    Button::new(tr(label)).patch(|patch| {
        patch.with_surface(|surface| surface.with_marks(|marks| marks.paint(page_background())))
    })
}

fn page_soft(label: &str, message: Message) -> Button<Message> {
    page_button(label)
        .emphasis(Emphasis::Soft)
        .on_press(message)
}

fn notice(text: &str) -> String {
    const ASSIGNED: &str = "is already assigned to another shortcut.";
    if let Some(shortcut) = text.strip_suffix(ASSIGNED) {
        return format!("{shortcut}{}", tr(ASSIGNED));
    }
    // The tray may append native OS details to an application-defined status.
    for status in [
        "Sharing paused.",
        "Changes were not saved.",
        "Could not update login startup.",
        "Could not remember connection time.",
    ] {
        if let Some(reason) = text.strip_prefix(status) {
            return format!("{} {}", tr(status), tr(reason.trim_start()));
        }
    }
    tr(text).into()
}

/// Apply a language to the window, with fonts that suit it.
pub fn set_language(new: Language) {
    static FONTS: AtomicBool = AtomicBool::new(false);
    if !FONTS.swap(true, Ordering::Relaxed) || language() != new {
        relay_desktop::set_language(new);
        let mut fonts = iced_graphics::text::font_system()
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let fonts = fonts.raw();
        *fonts = relay_desktop::fonts(new, fonts.db().clone());
    }
}

/// A section title. It is shown in capitals, which have no accents in Greek.
fn section(text: &str) -> Label<Message> {
    let plain = |c| match c {
        'ά' => 'α',
        'έ' => 'ε',
        'ή' => 'η',
        'ί' => 'ι',
        'ό' => 'ο',
        'ύ' => 'υ',
        'ώ' => 'ω',
        c => c,
    };
    Label::section(text.chars().map(plain).collect::<String>())
}

/// Every language under its own name.
pub fn language_selector<M: Clone + 'static>(
    selected: Language,
    event: impl Fn(Language) -> M + 'static,
) -> Element<M> {
    let choices = Language::ALL
        .iter()
        .map(|language| Choice::new(language.code(), language.name()));
    Select::new("language", choices)
        .label(tr("Language"))
        .label_visible(false)
        .size(Size::Sm)
        .width(Length::Pixels(190.))
        .selected(selected.code())
        .on_select(move |key| {
            let found = Language::ALL.iter().find(|l| l.code() == key.as_str());
            event(found.copied().unwrap_or(selected))
        })
        .into()
}

fn segment<const N: usize>(
    key: &str,
    options: [&str; N],
    selected: usize,
    event: impl Fn(usize) -> Message + 'static,
) -> SegmentedControl<Message> {
    SegmentedControl::new(
        key,
        options
            .into_iter()
            .enumerate()
            .map(|(i, option)| Choice::new(i.to_string(), tr(option))),
    )
    .selected(selected.to_string())
    .intent(Intent::Primary)
    .on_select(move |key| event(key.0.parse().unwrap_or_default()))
}

impl Panel {
    pub fn scene(state: Snapshot, settings: bool) -> Self {
        // Keep the example computers identical on every screenshot host.
        Self::new(state, settings, "windows")
    }

    fn new(state: Snapshot, settings: bool, local_os: &'static str) -> Self {
        set_language(state.preferences.language());
        let mut panel = Self {
            local_os,
            draft: state.preferences.clone(),
            updates: state.runtime.check_id > 0,
            support: state.runtime.support,
            #[cfg(target_os = "linux")]
            access: input_access::InputAccess::scan(),
            troubleshooting: false,
            state,
            settings,
            tab: 0,
            notices: false,
            edit_peer: None,
            confirm: None,
            outbound: false,
            incoming: None,
            discovery: Discovery::default(),
            error: None,
            recording: None,
            prompts: 0,
            folder: None,
            wake: None,
            preview: Preview::still().into(),
            frame: None.into(),
            arranging: Arranging::default(),
        };
        if settings {
            panel.discovery = Discovery::scene();
        }
        panel
    }

    /// Never display the previous computer while the first new frame draws.
    fn show_preview(&self, scene: Option<PreviewScene>) {
        if self.preview.borrow_mut().show(scene) {
            self.frame.borrow_mut().take();
        }
    }

    /// Whether the preview has moved on.
    fn collect_frame(&self) -> bool {
        let Some(new) = self.preview.borrow().take() else {
            return false;
        };
        *self.frame.borrow_mut() = LiveFrame::from_rgba(new.width, new.height, new.rgba);
        true
    }

    /// The switch popup for the active computer. Its image reaches past the
    /// card on every side, into the margins of the page.
    fn preview(&self) -> View {
        let paused = self.state.runtime.paused;
        let name = if paused {
            tr("Sharing paused")
        } else {
            self.state.target_name()
        };
        let accent = if paused {
            [143, 153, 168]
        } else {
            self.state.preferences.accent_rgb()
        };
        self.popup(name, accent, !paused)
    }

    fn popup(&self, name: &str, accent: [u8; 3], playing: bool) -> View {
        let width = ueye::state::ViewThread::current()
            .viewport()
            .map_or(PAGE_WIDTH, |[width, _]| width - 2. * GUTTER)
            .clamp(260., PAGE_WIDTH) as u32;
        self.show_preview(Some(PreviewScene {
            name: name.into(),
            accent,
            light: self.state.is_light(),
            vibe: self.state.preferences.vibe,
            width,
            playing,
        }));
        self.collect_frame();
        // Screen readers and the first moment before a frame get the name.
        let label = Column::new()
            .align(Align::Center)
            .padding_symmetric(ZERO, Space::Custom(46.))
            .width(Length::Pixels(width as f32))
            .height(Length::Pixels(Preview::HEIGHT))
            .child(Label::new(name).size(Size::Xl).weight(Weight::Bold));
        let popup: View = match &*self.frame.borrow() {
            Some(frame) => HostSlot::new("popup", LiveFrame::SLOT, frame.clone(), label)
                .sized_by_fallback()
                .into(),
            None => label.into(),
        };
        let popup = Pressable::new(popup)
            .key("play-preview")
            .label(tr("Preview"))
            .disabled(!playing)
            .on_press(Message::PlayPreview);
        group().align(Align::Center).child(popup).into()
    }

    fn console(&self) -> View {
        let c = &self.state.preferences.controls;
        let shortcut = |shortcut: Shortcut, label: &str| {
            group().align(Align::Center).child(
                Row::new()
                    .align(Align::Center)
                    .gap(SM)
                    .child(
                        Badge::new(shortcut.to_string())
                            .intent(Intent::Neutral)
                            .emphasis(Emphasis::Solid),
                    )
                    .child(
                        Label::new(tr(label))
                            .size(Size::Xs)
                            .weight(Weight::Semibold),
                    ),
            )
        };
        let mut console = group().gap(XS);
        if !self.state.runtime.paused {
            let mode = match c.mode {
                Mode::Both => "KEYBOARD + MOUSE ON",
                Mode::Keyboard => "KEYBOARD ON",
                Mode::Mouse => "MOUSE ON",
            };
            console = console.child(group().align(Align::Center).child(eyebrow(mode)));
        }
        console = console.child(self.preview());
        if !self.state.runtime.paused {
            let mut shortcuts = vec![(c.next, "Next computer"), (c.home, "Return here")];
            if c.recipients != Recipients::None {
                shortcuts.push((c.share, "Send clipboard"));
            }
            // Combinations need a line each.
            let short = shortcuts.iter().all(|(s, _)| s.to_string().len() < 5);
            let shortcuts = shortcuts
                .into_iter()
                .map(|(s, label)| shortcut(s, label).into());
            let shortcuts: View = if short {
                row().gap(SM).children(shortcuts).into()
            } else {
                group().children(shortcuts).into()
            };
            console = console.child(shortcuts);
        }
        console.into()
    }

    fn devices(&self) -> View {
        let order = self.state.cycle();
        let ready = self.state.peers.iter().filter(|p| p.ready).count();
        let ordered = order
            .iter()
            .skip(1)
            .filter_map(|id| self.state.peers.iter().find(|p| p.id == *id && p.online))
            .chain(
                self.state
                    .peers
                    .iter()
                    .filter(|p| p.online && (!p.ready || !self.state.can_send(p.id))),
            );
        let mut page = group().gap(LG).child(
            row()
                .child(
                    Column::new()
                        .width(Length::Fill)
                        .child(section(tr("Computers"))),
                )
                .child(Label::caption(connected_count(ready + 1)).color(FAINT)),
        );
        let local = Computer {
            id: self.state.local,
            name: self.state.preferences.name.clone(),
            os: Some(self.local_os.into()),
            online: true,
            trusted: true,
            ready: true,
        };
        let devices = std::iter::once(&local).chain(ordered);
        page = page.child(
            group()
                .gap(MD)
                .keyed_children(
                    devices.map(|p| self.computer(p).key(format!("peer-{:02x?}", p.id))),
                )
                .unwrap(),
        );
        if self.state.runtime.paused {
            return page
                .child(Label::new(tr(
                    "Keyboard and mouse stay local. Other computers cannot send input.",
                )))
                .child(page_soft("Resume sharing", Message::Send(Command::Retry)))
                .child(self.diagnostics())
                .into();
        }
        let looking = !self.state.peers.iter().any(|p| p.online);
        if looking {
            page = page.child(shimmer(
                Surface::new().padding(Size::Lg).child(
                    group()
                        .gap(SM)
                        .child(Label::new(tr("Looking for computers")).weight(Weight::Semibold))
                        .child(self.search_advice())
                        .child(
                            row()
                                .gap(SM)
                                .child(
                                    Button::new(tr("Set up Discovery Key"))
                                        .on_press(Message::Settings(true))
                                        .intent(Intent::Primary)
                                        .key("set-up-discovery")
                                        .full_width(true),
                                )
                                .child(
                                    soft("Connection diagnostics", Message::Diagnostics)
                                        .full_width(true),
                                ),
                        ),
                ),
            ));
        }
        if (!looking && ready == 0)
            || self.troubleshooting
            || (!looking && self.state.peers.iter().any(|p| p.trusted && !p.ready))
            || !self.state.runtime.permissions.is_empty()
            || self.state.runtime.incompatible
        {
            page = page.child(self.diagnostics());
        }
        page.into()
    }

    fn computer(&self, peer: &Computer) -> View {
        let local = peer.id == self.state.local;
        let active = peer.id == self.state.target;
        let os = peer.os.as_deref();
        let icon = match OsLogo::for_os(os) {
            Some(logo) => {
                let icon = ueye::primitives::Icon::svg(logo.svg).label(logo.label);
                if os == Some("windows") {
                    icon.hue(Hue::Blue)
                } else {
                    icon
                }
            }
            None => ueye::primitives::Icon::new(Icon::Monitor),
        };
        let mut line = row().child(icon.size(Size::Lg)).child(
            group()
                .gap(XS)
                .child(Label::new(&peer.name).weight(Weight::Semibold))
                .child(
                    Label::caption(tr(if local {
                        "This computer"
                    } else if !peer.online {
                        "Offline"
                    } else if peer.ready && !self.state.can_send(peer.id) {
                        "Receive only"
                    } else if peer.ready {
                        "Connected"
                    } else if peer.trusted {
                        "Waiting for approval"
                    } else {
                        "Nearby"
                    }))
                    .color(FAINT),
                ),
        );
        if active {
            line = line.child(
                Badge::new(tr("Active"))
                    .intent(Intent::Primary)
                    .emphasis(Emphasis::Solid),
            );
        }
        if !local && !peer.ready {
            line = line.child(
                soft(
                    if peer.trusted { "Forget" } else { "Pair" },
                    Message::Confirm(Some(peer.id)),
                )
                .size(Size::Sm),
            );
        } else if !local && self.settings {
            line = line.child(soft("Forget", Message::Confirm(Some(peer.id))).size(Size::Sm));
        }
        let mut body = group().gap(MD).child(line);
        if !peer.online
            && let Some((_, when)) = self
                .state
                .runtime
                .last_connected
                .iter()
                .find(|(id, _)| id == &peer.id)
        {
            body = body.child(Label::caption(setup::last_connected(*when)).color(FAINT));
        }
        if peer.trusted && !local && self.settings {
            body = body.child(self.peer_controls(peer.id));
        }
        if peer.online && peer.trusted && !peer.ready {
            body = body.child(Label::code(pairing_code(self.state.local, peer.id)).color(ACCENT));
        }
        if self.confirm == Some(peer.id) {
            let prompt = if peer.trusted {
                "Remove keyboard and mouse access on this computer?"
            } else {
                "Compare this code on both computers. Only approve a match. Choose whether to allow incoming control."
            };
            body = body.child(Label::new(tr(prompt)));
            if !peer.trusted {
                body = body
                    .child(
                        Checkbox::new("outbound", !self.outbound)
                            .label(tr("Allow this computer to control mine"))
                            .on_change(|v| Message::Outbound(!v)),
                    )
                    .child(Label::code(pairing_code(self.state.local, peer.id)).color(ACCENT));
            }
            body = body.child(
                row()
                    .child(
                        Button::new(tr(if peer.trusted {
                            "Forget computer"
                        } else {
                            "Codes match"
                        }))
                        .intent(if peer.trusted {
                            Intent::Danger
                        } else {
                            Intent::Primary
                        })
                        .on_press(Message::Send(
                            if !peer.trusted && self.outbound {
                                Command::PairOutbound(peer.id)
                            } else {
                                Command::Trust(peer.id, !peer.trusted)
                            },
                        )),
                    )
                    .child(soft("Cancel", Message::Confirm(None))),
            );
        }
        // Offline peers in diagnostics are already inside a card.
        if !self.settings && !peer.online {
            body.into()
        } else {
            shimmer(Surface::new().padding(Size::Lg).child(body))
        }
    }

    fn language(&self) -> Row<Message> {
        row()
            .child(group().child(Label::new(tr("Language"))))
            .child(language_selector(self.draft.language(), Message::Language))
    }

    fn general(&self) -> View {
        let p = &self.draft;
        let details = group()
            .gap(MD)
            .child(self.language())
            .child(
                TextField::new("computer-name", &p.name)
                    .label(tr("Computer name"))
                    .max_len(crate::NAME_LIMIT)
                    .on_input(Message::Name),
            )
            .child(
                Checkbox::new("start-at-login", p.start_at_login)
                    .label(tr("Start Keywave at login"))
                    .on_change(Message::StartAtLogin),
            );
        group()
            .gap(LG)
            .child(shimmer(Surface::new().padding(Size::Lg).child(details)))
            .child(self.discovery.view())
            .into()
    }

    fn style(&self) -> View {
        let p = &self.draft;
        let accents = [
            Accent::Signal,
            Accent::Mint,
            Accent::Iris,
            Accent::Sunset,
            Accent::Sky,
        ];
        let durations = [750, 1350, 2500];
        let sizes = [80, 100, 130, 160, 200];
        let looks = [Look::Keywave, Look::Glow, Look::Legacy];
        shimmer(
            Surface::new().padding(Size::Lg).child(
                group()
                    .gap(SM)
                    .child(
                        row()
                            .child(group().gap(XS).child(section(tr("Appearance"))).child(
                                Label::caption(tr("App, tray and switch overlay")).color(FAINT),
                            ))
                            .child(
                                soft("Preview", Message::Send(Command::Preview(p.clone())))
                                    .key("preview"),
                            ),
                    )
                    .child(
                        row()
                            .child(
                                Checkbox::new("monochrome-tray", p.monochrome_tray)
                                    .label(tr("Monochrome tray icon"))
                                    .on_change(Message::MonochromeTray),
                            )
                            .child(
                                Checkbox::new("show-focus", p.show_focus)
                                    .label(tr("Show input direction in the tray"))
                                    .on_change(Message::ShowFocus),
                            ),
                    )
                    .child(Label::new(tr("Accent")))
                    .child(segment(
                        "accent",
                        ["Signal", "Mint", "Iris", "Sunset", "Sky"],
                        accents.iter().position(|a| a == &p.accent).unwrap(),
                        move |i| Message::Accent(accents[i]),
                    ))
                    .child(
                        row()
                            .child(Label::new(tr("Saturation")))
                            .child(
                                Slider::new(
                                    "saturation",
                                    p.saturation.into(),
                                    0. ..=Preferences::MOST_SATURATION.into(),
                                )
                                // On one line, so the page needs no scroll bar.
                                .label(tr("Saturation"))
                                .label_visible(false)
                                .show_value(false)
                                .step(5.)
                                .width(Length::Fill)
                                .on_change(|saturation| Message::Saturation(saturation as u8)),
                            )
                            .child(Label::new(format!("{}{}", p.saturation, tr("%"))))
                            // The window only takes the color once it is saved.
                            .child(swatch(p.accent_rgb())),
                    )
                    .child(Label::new(tr("Background")))
                    .child(segment(
                        "background",
                        ["Dark", "Light", "System"],
                        if p.system_theme { 2 } else { p.light as usize },
                        Message::Background,
                    ))
                    .child(Label::new(tr("Switch overlay")))
                    .child(segment(
                        "look",
                        ["Keywave", "Glow", "Legacy"],
                        looks.iter().position(|look| look == &p.look).unwrap(),
                        move |i| Message::Look(looks[i]),
                    ))
                    .children((p.look == Look::Keywave).then(|| {
                        let ways = [
                            Highlight::Heartbeat,
                            Highlight::Spotlight,
                            Highlight::Beacon,
                        ];
                        group()
                            .child(Label::new(tr("Active computer")))
                            .child(segment(
                                "highlight",
                                ["Heartbeat", "Spotlight", "Beacon"],
                                ways.iter().position(|way| way == &p.highlight).unwrap(),
                                move |i| Message::Highlight(ways[i]),
                            ))
                            .into()
                    }))
                    .child(Label::new(tr("Overlay size")))
                    .child(segment(
                        "overlay-size",
                        ["0.8", "1", "1.3", "1.6", "2"]
                            .map(|value| format!("{}×", value.replace('.', tr("."))))
                            .each_ref()
                            .map(String::as_str),
                        sizes.iter().position(|s| *s == p.overlay_size).unwrap_or(2),
                        move |i| Message::OverlaySize(sizes[i]),
                    ))
                    .child(Label::new(tr("Overlay duration")))
                    .child(segment(
                        "duration",
                        ["0.75", "1.35", "2.5"]
                            .map(|value| tr_with("{} s", value.replace('.', tr("."))))
                            .each_ref()
                            .map(String::as_str),
                        durations
                            .iter()
                            .position(|d| *d == p.duration_ms)
                            .unwrap_or(1),
                        move |i| Message::Duration(durations[i]),
                    )),
            ),
        )
    }

    fn peer_settings(&self) -> View {
        let mut page = group().gap(LG);
        if self.state.runtime.paused {
            page = page
                .child(section(tr("Discovery stopped.")))
                .child(page_soft("Resume sharing", Message::Send(Command::Retry)))
                .child(self.diagnostics());
        } else if !self.state.peers.iter().any(|p| p.online) {
            page = page
                .child(
                    group()
                        .gap(SM)
                        .child(section(tr("Looking for computers")))
                        .child(Label::new(tr(
                            "Open Keywave on your other computer, then choose Pair on both.",
                        )))
                        .child(self.search_advice()),
                )
                .child(self.diagnostics());
        } else {
            let nearby = self.state.peers.iter().filter(|p| p.online && !p.trusted);
            page = page
                .keyed_children(nearby.map(|p| self.computer(p).key(format!("peer-{:02x?}", p.id))))
                .unwrap();
        }
        page.child(self.sharing())
            .children(self.trusted())
            .children(self.arrangement())
            .into()
    }

    fn trusted(&self) -> Option<View> {
        let peers: Vec<_> = self.state.peers.iter().filter(|p| p.trusted).collect();
        let first = peers.first()?;
        let selected = peers
            .iter()
            .copied()
            .find(|p| Some(p.id) == self.edit_peer)
            .unwrap_or(first);
        let ids: Vec<_> = peers.iter().map(|p| p.id).collect();
        let choices = peers
            .iter()
            .enumerate()
            .map(|(i, p)| Choice::new(i.to_string(), p.name.clone()));
        let selector = Select::new("trusted", choices)
            .selected(Key::new(
                ids.iter()
                    .position(|id| id == &selected.id)
                    .unwrap()
                    .to_string(),
            ))
            .width(Length::Pixels(190.))
            .on_select(move |k| {
                Message::EditPeer(
                    k.as_str()
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| ids.get(i))
                        .copied(),
                )
            });
        Some(
            group()
                .gap(MD)
                .child(
                    row()
                        .child(group().child(section(tr("Trusted computers"))))
                        .child(selector),
                )
                .child(self.computer(selected))
                .into(),
        )
    }

    fn with_notice(&self, mut page: Column<Message>) -> Column<Message> {
        if let Some(error) = self.error.as_ref().or(self.state.notice.as_ref()) {
            let mut notice = group().child(
                Label::new(notice(error))
                    .color(ColorRef::Intent(Intent::Warning, IntentSlot::Text)),
            );
            if self.error.is_none() && !self.state.runtime.input_blocked {
                notice = notice.child(page_soft("Retry", Message::Send(Command::Retry)));
            }
            page = page.child(notice);
        }
        page
    }

    fn preferences(&self) -> View {
        let p = &self.draft;
        let tabs = segment(
            "preferences",
            ["General", "Input", "Peers", "Style", "About"],
            self.tab,
            Message::Tab,
        );
        let mut content = self.with_notice(group().gap(LG)).child(match self.tab {
            1 => self.controls(),
            2 => self.peer_settings(),
            3 => self.style(),
            4 => group()
                .gap(LG)
                .child(self.support_card())
                .child(self.about())
                .child(self.diagnostics())
                .into(),
            _ => self.general(),
        });
        let validation = p.validate();
        if let Err(message) = &validation {
            content = content.child(
                Label::new(notice(message))
                    .color(ColorRef::Intent(Intent::Warning, IntentSlot::Text)),
            );
        }

        // Let long peer lists scroll independently of navigation and Save.
        let mut page = group()
            .height(Length::Fill)
            .padding_symmetric(ZERO, XL)
            .gap(ZERO)
            .child(group().padding_symmetric(LG, ZERO).child(tabs))
            .child(
                ScrollArea::new()
                    .key(format!("settings-scroll-{}", self.tab))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .child(content.padding(LG)),
            );
        if self.tab != 4 || p != &self.state.preferences {
            let save = page_button("Save changes")
                .key("save")
                .full_width(true)
                .intent(Intent::Primary)
                .disabled(p == &self.state.preferences || validation.is_err())
                .on_press(Message::Send(Command::Save(p.clone())));
            page = page.child(group().padding_symmetric(LG, ZERO).child(save));
        }
        panel_page(page)
    }

    fn navigate(&mut self, settings: bool) {
        self.updates = false;
        self.support = false;
        // Showing an already open page must leave its tab and key editor intact.
        if !self.state.runtime.setup && self.settings != settings {
            self.update(Message::Settings(settings));
        }
    }

    fn sync_draft(&mut self, saved: &Preferences) {
        let before = &self.state.preferences;
        if before == saved {
            return;
        }
        // A menu toggle or a one-way pairing can arrive during unrelated edits.
        let mut feedback = before.clone();
        feedback.sound = saved.sound;
        feedback.show_focus = saved.show_focus;
        if let Some(id) = self.edit_peer
            && before.controls.rule(id) != saved.controls.rule(id)
        {
            feedback.controls.set_rule(id, saved.controls.rule(id));
            if &feedback == saved {
                self.draft.controls.set_rule(id, saved.controls.rule(id));
            }
        }
        if &feedback == saved {
            if before.sound != saved.sound {
                self.draft.sound = saved.sound;
            }
            if before.show_focus != saved.show_focus {
                self.draft.show_focus = saved.show_focus;
            }
            return;
        }
        set_language(saved.language());
        self.draft = saved.clone();
    }

    fn submit(&mut self, command: Command) {
        if let Command::Save(p) | Command::Preview(p) = &command
            && let Err(error) = p.validate()
        {
            self.error = Some(error.to_string());
            return;
        }
        if let Command::Trust(id, true) | Command::PairOutbound(id) = &command {
            self.edit_peer = Some(*id);
        }
        if !matches!(command, Command::DismissUpdate(_)) {
            self.confirm = None;
        }
        if self.incoming.is_some() {
            let mut out = io::stdout().lock();
            let encoded = Zeroizing::new(serde_json::to_string(&command).unwrap());
            if writeln!(out, "{}", encoded.as_str())
                .and_then(|_| out.flush())
                .is_err()
            {
                self.error = Some("Lost contact with the tray. Reopen Keywave.".into());
            }
        }
    }
}

impl Program for Panel {
    type Message = Message;

    fn update(&mut self, message: Message) {
        self.error = None;
        let recording = self.recording.take();
        if recording.is_some() {
            self.submit(Command::StopRecording);
        }
        match message {
            // The same button cancels its prompt.
            Message::Record(assignment) if recording.is_some_and(|(a, _)| a == assignment) => {}
            Message::Record(assignment) => self.record(assignment),
            Message::PlayPreview => {
                let p = &self.state.preferences;
                let volume = if p.sound { p.volume } else { 0 };
                self.preview.borrow().play(volume);
            }
            Message::Diagnostics => self.troubleshooting = !self.troubleshooting,
            Message::ReviewUpdate => {
                self.updates = matches!(self.state.runtime.update, UpdateStatus::Available(_));
            }
            Message::DismissUpdate(version) => self.dismiss_update(version),
            Message::CloseUpdate(version) => {
                self.updates = false;
                if let Some(version) = version {
                    self.dismiss_update(version);
                }
            }
            #[cfg(target_os = "macos")]
            Message::OpenPrivacy(pane) => {
                let url = format!(
                    "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_{pane}"
                );
                if open::that(url).is_err() {
                    self.error = Some("Open System Settings → Privacy & Security and select the permission manually.".into());
                }
            }
            #[cfg(target_os = "linux")]
            Message::SelectInput(id, selected) => self.access.select(&id, selected),
            #[cfg(target_os = "linux")]
            Message::UseInput(id, enabled) => {
                let ignored = &mut self.draft.controls.ignored_inputs;
                if enabled {
                    ignored.remove(&id);
                } else {
                    ignored.insert(id);
                }
            }
            #[cfg(target_os = "linux")]
            Message::AllowInputs(id) => self.access.request(
                id.as_deref(),
                &self.state.runtime.permissions,
                self.wake.clone(),
            ),
            #[cfg(target_os = "linux")]
            Message::CheckInputs => {
                self.access.refresh();
                self.submit(Command::CheckAccess);
            }
            Message::Browse(url) => {
                if open::that_detached(url).is_err() {
                    self.error = Some(format!("{} {url}", tr("Open this link in your browser.")));
                }
            }
            Message::Notices(open) => self.notices = open,
            Message::Sponsor => {
                self.support = false;
                self.update(Message::Browse(support::SPONSOR));
            }
            Message::CloseSupport => self.support = false,
            Message::Tab(tab) => {
                #[cfg(target_os = "linux")]
                if tab == 1 {
                    self.access.refresh();
                }
                self.tab = tab;
                self.confirm = None;
            }
            Message::EditPeer(id) => {
                self.edit_peer = id;
                self.confirm = None;
            }
            Message::Settings(open) => {
                self.tab = 0;
                self.confirm = None;
                self.settings = open;
                self.discovery = Discovery::default();
                if open {
                    if self.incoming.is_some() {
                        self.submit(Command::RequestDiscoveryKey);
                    } else {
                        self.discovery = Discovery::scene();
                    }
                }
            }
            Message::Discovery(action) => {
                if self.settings
                    && let Some(command) = self.discovery.update(action)
                {
                    self.submit(command);
                }
            }
            Message::Name(name) => self.draft.name = name,
            Message::Language(language) => {
                self.draft.set_language(language);
                set_language(language);
            }
            Message::MonochromeTray(enabled) => self.draft.monochrome_tray = enabled,
            Message::ShowFocus(enabled) => self.draft.show_focus = enabled,
            Message::StartAtLogin(enabled) => self.draft.start_at_login = enabled,
            Message::Accent(accent) => self.draft.accent = accent,
            Message::Saturation(saturation) => self.draft.saturation = saturation,
            Message::Duration(duration) => self.draft.duration_ms = duration,
            Message::Look(look) => self.draft.look = look,
            Message::Highlight(highlight) => self.draft.highlight = highlight,
            Message::OverlaySize(size) => self.draft.overlay_size = size,
            Message::Background(choice) => {
                self.draft.system_theme = choice == 2;
                if choice < 2 {
                    self.draft.light = choice == 1;
                }
            }
            Message::Confirm(id) => {
                self.confirm = id;
                self.outbound = false;
            }
            Message::Outbound(value) => self.outbound = value,
            Message::Controls(controls) => self.draft.controls = controls,
            Message::Rule(id, rule) => self.draft.controls.set_rule(id, rule),
            Message::Arrange(gesture) => self.arrange(gesture),
            Message::Space(margin) => self.space(margin),
            Message::ChooseFolder => self.choose_folder(),
            Message::OpenFolder => {
                let folder = self.draft.clipboard_folder();
                if Preferences::open_folder(&folder).is_err() {
                    self.error = Some("Could not open the folder.".into());
                }
            }
            Message::DefaultFolder => self.draft.clipboard_folder = None,
            Message::Expiry(expiry) => self.draft.clipboard_expiry = expiry,
            Message::Sound(value) => self.draft.sound = value,
            Message::Vibe(vibe) => self.draft.vibe = vibe,
            Message::Volume(volume) => self.draft.volume = volume,
            Message::Send(command) => self.submit(command),
        }
    }

    fn view(&self) -> View {
        let runtime = &self.state.runtime;
        let support = self.support && !self.updates && !runtime.setup && !runtime.input_blocked;
        if !support && (self.updates || self.settings || runtime.setup || runtime.input_blocked) {
            self.show_preview(None);
        }
        if self.updates {
            return panel_shell(scrolling_page("update-scroll", self.update_page()), None);
        }
        if self.state.runtime.setup {
            return panel_shell(
                scrolling_page("welcome-scroll", self.welcome()),
                self.update_button(),
            );
        }
        if support {
            return panel_shell(self.support_page(), None);
        }
        let (label, icon) = if self.settings {
            ("Computers", Icon::Monitor)
        } else {
            ("Settings", Icon::Settings)
        };
        let ink = ColorRef::Role(ColorRole::Text);
        let fill = StateStyle::from_base(Paint::None)
            .with(StateSlot::Hovered, ink.alpha(0.09).into())
            .with(StateSlot::Pressed, ink.alpha(0.16).into());
        let action = IconButton::new(icon, tr(label))
            .key("settings")
            .intent(Intent::Neutral)
            .patch(|patch| {
                patch.with_surface(|surface| {
                    surface
                        .fill(fill)
                        .with_marks(|marks| marks.paint(page_background()))
                })
            })
            .on_press(Message::Settings(!self.settings));
        // Keep an entry point after dismissal and in Settings, without
        // duplicating the card's action immediately above it.
        let card = if self.settings {
            None
        } else {
            self.update_card()
        };
        let actions = self
            .update_button()
            .filter(|_| card.is_none())
            .into_iter()
            .chain([action]);
        if self.settings {
            return panel_shell(self.preferences(), actions);
        }
        let mut noted = self.error.is_some() || self.state.notice.is_some();
        let mut notes = self.with_notice(group().gap(XL));
        if let Some(card) = card {
            noted = true;
            notes = notes.child(card);
        }
        #[cfg(target_os = "macos")]
        if self.state.runtime.input_blocked {
            let resume = if self.state.runtime.permissions.is_empty() {
                page_button("Resume sharing").intent(Intent::Primary)
            } else {
                page_button("Check and resume")
                    .emphasis(Emphasis::Soft)
                    .icon(Icon::Refresh)
            };
            let page = notes.child(self.access_card()).child(
                resume
                    .full_width(true)
                    .on_press(Message::Send(Command::Retry)),
            );
            return panel_shell(scrolling_page("access-scroll", page), actions);
        }
        if self.state.peers.iter().any(|p| p.online && !p.trusted)
            && !self.state.peers.iter().any(|p| p.ready)
        {
            noted = true;
            notes = notes.child(Label::new(tr("Choose Pair on both computers and compare the codes. Once connected, try the next computer shortcut.")));
        }
        let mut page = group().gap(LG).padding_symmetric(ZERO, XL);
        if noted {
            page = page.child(aside(notes));
        }
        let page = page.child(self.console()).child(aside(self.devices()));
        panel_shell(scroll("main-scroll", page), actions)
    }

    fn window(&mut self, _event: &WindowEvent, requests: &mut Vec<WindowRequest>) -> EventFlow {
        #[cfg(target_os = "macos")]
        if matches!(_event, WindowEvent::Focused | WindowEvent::Opened)
            && (self.state.runtime.input_blocked || !self.state.runtime.permissions.is_empty())
        {
            self.submit(Command::CheckAccess);
        }
        let mut changed = self.collect_frame();
        #[cfg(target_os = "linux")]
        if self.access.finished() {
            self.access.refresh();
            self.submit(Command::CheckAccess);
            changed = true;
        }
        match self.folder.as_ref().map(Receiver::try_recv) {
            Some(Ok(folder)) => {
                self.draft.clipboard_folder = Some(folder);
                self.folder = None;
                changed = true;
            }
            Some(Err(TryRecvError::Disconnected)) => self.folder = None,
            _ => {}
        }
        while let Some(rx) = &self.incoming {
            match rx.try_recv() {
                Ok(Update::Settings(open)) => {
                    self.navigate(open);
                    changed = true;
                }
                Ok(Update::Discovery(reply)) => {
                    if self.settings {
                        self.discovery.receive(reply);
                        changed = true;
                    }
                }
                Ok(Update::Devices(state)) => {
                    let state = *state;
                    let look =
                        |state: &Snapshot| (state.preferences.accent_rgb(), state.is_light());
                    if look(&self.state) != look(&state) {
                        let (accent, light) = look(&state);
                        requests.push(WindowRequest::Theme(Box::new(panel_theme(accent, light))));
                    }
                    self.sync_draft(&state.preferences);
                    if let Some(id) = self.confirm
                        && !state.peers.iter().any(|p| p.id == id)
                    {
                        self.confirm = None;
                    }
                    if state.runtime.check_id != self.state.runtime.check_id {
                        self.updates = true;
                    }
                    if state.layout != self.state.layout {
                        self.settle();
                    }
                    self.support |= state.runtime.support && !self.state.runtime.support;
                    #[cfg(target_os = "linux")]
                    if self.state.runtime.permissions != state.runtime.permissions {
                        self.access.refresh();
                    }
                    self.state = state;
                    self.collect_shortcut();
                    changed = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    requests.push(WindowRequest::Close);
                    break;
                }
            }
        }
        self.stop_hidden_drag();
        self.keep_margin();
        if changed {
            EventFlow::Consumed
        } else {
            EventFlow::Ignored
        }
    }
}

/// Shows a color.
fn swatch([r, g, b]: [u8; 3]) -> View {
    let color = ColorRef::Custom(Color::from_rgb(r, g, b));
    Swatch::new(Stack::column())
        .fill(Paint::from(color))
        .corners(4.)
        .width(Side::Px(20.))
        .height(Side::Px(20.))
        .key(format!("swatch-{r}-{g}-{b}"))
        .into()
}

fn panel_theme([r, g, b]: [u8; 3], light: bool) -> ThemeConfig {
    use ueye::core::ThemeMode;
    let mut config = ThemeConfig::from_json(include_str!("../theme.json")).expect("bundled theme");
    config.appearance.theme = if light {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    config.appearance.primary = Color::from_rgb(r, g, b);
    config
}

/// Nearly every settings page fits without scrolling, if a screen with this much `room`
/// can hold the window with its frame.
fn height(room: Option<f32>) -> f32 {
    room.map_or(890., |room| (room - 40.).clamp(420., 890.))
}

/// The window and system tray both need a native main thread. Keep the tray alive
/// across window closes and pass snapshots over inherited handles only.
pub fn run_panel() -> anyhow::Result<()> {
    use ueye::host::{WindowAction, WindowEvent as DesktopEvent};
    let mut initial = String::new();
    io::stdin().read_line(&mut initial)?;
    let mut panel = Panel::new(serde_json::from_str(&initial)?, false, std::env::consts::OS);
    let show = Arc::new(AtomicBool::new(false));
    let activate = show.clone();
    let theme = panel_theme(panel.state.preferences.accent_rgb(), panel.state.is_light());
    let height = height(relay_desktop::room());
    ueye::host::run_started_with(
        move |start| {
            let (tx, rx) = mpsc::channel();
            panel.incoming = Some(rx);
            let waker = start.waker.clone();
            panel.wake = Some(Arc::new(move || waker.wake()));
            let waker = start.waker.clone();
            panel.preview = Preview::start(move || waker.wake()).into();
            std::thread::spawn(move || {
                for line in io::stdin().lock().lines().map_while(Result::ok) {
                    let line = Zeroizing::new(line);
                    let update = match line.as_str() {
                        "show" => {
                            activate.store(true, Ordering::Release);
                            None
                        }
                        page @ ("settings" | "computers") => {
                            activate.store(true, Ordering::Release);
                            Some(Update::Settings(page == "settings"))
                        }
                        _ => serde_json::from_str::<Update>(&line).ok(),
                    };
                    if let Some(update) = update
                        && tx.send(update).is_err()
                    {
                        break;
                    }
                    start.waker.wake();
                }
                drop(tx);
                start.waker.wake();
            });
            Ok(panel)
        },
        chrome::options(
            theme,
            (PANEL_WIDTH, height),
            (PANEL_WIDTH, height.min(796.)),
        ),
        move |_, _, event| {
            #[cfg(windows)]
            if event == DesktopEvent::Opened {
                relay_desktop::fix_panel_width(PANEL_WIDTH as u32);
            }
            if event == DesktopEvent::Poll && show.swap(false, Ordering::AcqRel) {
                WindowAction::Show
            } else {
                WindowAction::Default
            }
        },
    )
    .map_err(|error| anyhow::anyhow!("{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_fits_the_screen() {
        assert_eq!(height(None), 890.);
        assert_eq!(height(Some(1400.)), 890.);
        assert_eq!(height(Some(720.)), 680.);
        assert_eq!(height(Some(300.)), 420.);
    }

    #[test]
    fn settings_pages_fit_the_window() {
        use ueye_iced::headless::HeadlessWindow;
        for tab in 0..5 {
            let peer = |id: u8, name: &str| crate::Computer {
                id: [id; 32],
                name: name.into(),
                os: None,
                trusted: true,
                online: true,
                ready: true,
            };
            let state = Snapshot {
                layout: Default::default(),
                local: [1; 32],
                target: [2; 32],
                preferences: Preferences::new("Desk".into()),
                announced_name: String::new(),
                peers: vec![peer(2, "Orion"), peer(3, "Zenith")],
                runtime: Default::default(),
                notice: None,
            };
            let mut panel = Panel::scene(state, true);
            panel.tab = tab;
            let theme = ThemeConfig::from_json(include_str!("../theme.json")).unwrap();
            let mut window = HeadlessWindow::new(panel, (540., height(None)), theme);
            window.advance(std::time::Duration::from_millis(500));
            if tab == 1 {
                let rects = window.rects();
                let center = |key: &str| {
                    rects
                        .iter()
                        .find(|(path, _)| path.last().is_some_and(|s| s == key))
                        .unwrap_or_else(|| panic!("missing {key} in {rects:?}"))
                        .1
                        .center_y()
                };
                assert!((center("volume") - center("preview-sound")).abs() < 1.);
            }
            let key = format!("settings-scroll-{tab}");
            let mut paths = window.rects().into_keys();
            let path = paths.find(|path| path.last() == Some(&key)).unwrap();
            // The computers to arrange are below the settings of the peers.
            let scrolls = window.vertical_bar(&path).is_some();
            assert_eq!(scrolls, tab == 2, "tab {tab}");
        }
    }

    #[test]
    fn menu_navigation_and_feedback_preserve_pending_edits() {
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
        let mut panel = Panel::scene(state, false);
        panel.state.runtime.setup = true;
        panel.navigate(true);
        assert!(!panel.settings);
        panel.state.runtime.setup = false;
        panel.navigate(true);
        assert!(panel.settings);
        panel.update(Message::Tab(3));
        panel.update(Message::Name("Studio".into()));
        panel.update(Message::ShowFocus(false));
        panel.updates = true;
        panel.navigate(true);
        assert!(!panel.updates);
        assert_eq!(panel.tab, 3);

        let mut saved = panel.state.preferences.clone();
        saved.sound = true;
        panel.sync_draft(&saved);
        assert!(panel.draft.sound);
        assert!(!panel.draft.show_focus);
        let id = [2; 32];
        panel.submit(Command::PairOutbound(id));
        saved.controls.set_rule(
            id,
            Rule {
                receive: false,
                ..Default::default()
            },
        );
        panel.sync_draft(&saved);
        assert!(!panel.draft.controls.rule(id).receive);
        assert!(!panel.draft.show_focus);
        panel.state.runtime.input_blocked = true;
        panel.navigate(false);
        assert!(!panel.settings);
        assert_eq!(panel.draft.name, "Studio");
    }

    #[test]
    fn a_recorded_shortcut_lands_in_the_draft_of_its_own_prompt_only() {
        let mut panel = Panel::scene(
            Snapshot {
                layout: Default::default(),
                local: [1; 32],
                target: [1; 32],
                preferences: Preferences::new("Desk".into()),
                announced_name: String::new(),
                peers: vec![],
                // An earlier window asked four times.
                runtime: crate::Runtime {
                    recorded: Some((4, Shortcut::function(1))),
                    ..Default::default()
                },
                notice: None,
            },
            true,
        );
        let answer = |panel: &mut Panel, number, key| {
            panel.state.runtime.recorded = Some((number, key));
            panel.collect_shortcut();
        };
        let f5 = Shortcut::function(5);
        panel.update(Message::Record(Assignment::Share));
        panel.collect_shortcut();
        assert_eq!(panel.recording, Some((Assignment::Share, 5)));
        answer(&mut panel, 5, f5);
        assert_eq!(Some(panel.draft.controls.share), f5);
        assert_eq!(panel.recording, None);

        panel.update(Message::Record(Assignment::Direct([2; 32])));
        answer(&mut panel, 6, None);
        assert_eq!(panel.draft.controls.rule([2; 32]).shortcut, None);
        panel.update(Message::Record(Assignment::Direct([2; 32])));
        panel.update(Message::Record(Assignment::Direct([2; 32])));
        assert_eq!(panel.recording, None, "a second click cancels");
        panel.update(Message::Record(Assignment::Direct([2; 32])));
        answer(&mut panel, 8, f5);
        assert_eq!(panel.draft.controls.rule([2; 32]).shortcut, f5);
        assert!(panel.draft.validate().is_ok(), "the clipboard key is idle");
        panel.draft.controls.recipients = Recipients::All;
        let error = panel.draft.validate().unwrap_err();
        assert_eq!(notice(&error), error);
        assert!(error.starts_with("F5 is already"));
    }

    #[test]
    fn sound_controls_edit_the_draft_until_it_is_saved() {
        let mut p = Preferences::new("Studio".into());
        assert_eq!(p.vibe, Vibe::SingleSaw);
        assert_eq!(p.volume, 100);
        let mut saved = serde_json::to_value(&p).unwrap();
        saved["vibe"] = serde_json::json!("Groove");
        let restored: Preferences = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(restored.vibe, Vibe::Groove);
        saved.as_object_mut().unwrap().remove("vibe");
        saved.as_object_mut().unwrap().remove("volume");
        saved.as_object_mut().unwrap().remove("saturation");
        assert_eq!(serde_json::from_value::<Preferences>(saved).unwrap(), p);
        p.volume = 101;
        assert!(p.validate().is_err());

        p.volume = 100;
        let mut panel = Panel::scene(
            Snapshot {
                layout: Default::default(),
                local: [1; 32],
                target: [1; 32],
                preferences: p,
                announced_name: String::new(),
                peers: vec![],
                runtime: Default::default(),
                notice: None,
            },
            true,
        );
        panel.update(Message::Sound(true));
        panel.update(Message::Vibe(Vibe::Buzzsaw));
        panel.update(Message::Volume(35));
        panel.update(Message::Sound(false));
        panel.update(Message::Sound(true));
        assert_eq!(panel.draft.vibe, Vibe::Buzzsaw);
        assert_eq!(panel.draft.volume, 35);
        assert_eq!(panel.state.preferences.vibe, Vibe::SingleSaw);
        assert_eq!(panel.state.preferences.volume, 100);
        assert!(panel.draft.validate().is_ok());
    }

    #[test]
    fn hover_repaints_stay_inside_the_control() {
        // iced_tiny_skia 0.14 paints shadows outside its damage clip. Explicit
        // elevations can still cast them with material shadows switched off.
        let theme = panel_theme(Accent::Signal.rgb(), false).theme;
        assert!(!theme.materials.shadows.enabled);
        for shadow in theme.scales.elevation.to_array() {
            assert_eq!(shadow.color.a(), 0);
        }
        assert!(theme.motion.hover.is_none());
        assert!(theme.motion.press.is_none());
    }

    #[test]
    fn saturation_goes_from_gray_to_vivid_and_keeps_the_accent_as_bright() {
        let mut p = Preferences::new("Studio".into());
        let light =
            |[r, g, b]: [u8; 3]| 0.3 * f32::from(r) + 0.59 * f32::from(g) + 0.11 * f32::from(b);
        for accent in [
            Accent::Signal,
            Accent::Mint,
            Accent::Iris,
            Accent::Sunset,
            Accent::Sky,
        ] {
            p.accent = accent;
            p.saturation = 100;
            assert_eq!(p.accent_rgb(), accent.rgb());
            p.saturation = 0;
            let [r, g, b] = p.accent_rgb();
            assert!(r == g && g == b);
            let mut before = 0;
            for saturation in (0..=200).step_by(50) {
                p.saturation = saturation;
                assert!(p.validate().is_ok());
                let rgb = p.accent_rgb();
                let spread = rgb.iter().max().unwrap() - rgb.iter().min().unwrap();
                assert!(
                    spread > before || saturation == 0,
                    "{accent:?} {saturation}"
                );
                before = spread;
                // Dark letters stay on bright accents and white ones on the others.
                assert_eq!(light(rgb) > 140., light(accent.rgb()) > 140.);
            }
        }
        p.saturation = 201;
        assert!(p.validate().is_err());
    }

    #[test]
    fn panel_uses_saved_overlay_colors_in_both_modes() {
        for light in [true, false] {
            for accent in [
                Accent::Signal,
                Accent::Mint,
                Accent::Iris,
                Accent::Sunset,
                Accent::Sky,
            ] {
                let appearance = panel_theme(accent.rgb(), light).appearance;
                let [r, g, b] = accent.rgb();
                assert_eq!(appearance.primary, Color::from_rgb(r, g, b));
                assert_eq!(appearance.theme == ueye::core::ThemeMode::Light, light);
                assert!(!appearance.show_powered_by);
            }
        }
    }
}
