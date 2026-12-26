//! Arranging the computers: drag one onto another, and drop it on a side.
use super::*;
use relay_desktop::{Glow, text_width};
use relay_keyboard::{HeldSound, hold_sound, play_sound};
use std::{
    cell::Cell,
    f32::consts::TAU,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
    time::Duration,
};
use ueye::{
    core::{heading::TextRole, theme::LinearGradient, token::FontSize},
    primitives::{
        Canvas, CanvasImage, CanvasPicture, DragEvent, DragRole, DragStep, Draggable, DrawCmd,
        DrawingFrame, Length as Extent, Orientation, SizedDrawing, TextAnchor,
    },
    tree::ImageSource,
};

type Point = [f32; 2];

const HEIGHT: f32 = 236.;
/// Widest cell in points, and its height as a share of the width.
const CELL: f32 = 124.;
const RATIO: f32 = 0.6;
/// Space between two cards as a share of a cell.
const GAP: f32 = 0.1;
const FRAME: Duration = Duration::from_millis(33);
/// Seconds for a card to slide into its cell.
const SLIDE: f32 = 0.24;
/// Seconds that a computer stands out after a drop, and to come to rest.
const SHOW: f32 = 1.9;
const REST: f32 = 0.45;

const INK: [u8; 3] = [25, 29, 37];
const WHITE: [u8; 3] = [255; 3];

/// Starts with the first frame that shows it.
#[derive(Default)]
struct Start(Cell<Option<f64>>);

impl Start {
    fn since(&self, time: f64) -> f32 {
        let start = self.0.get().unwrap_or(time);
        self.0.set(Some(start));
        (time - start) as f32
    }
}

#[derive(Clone, Copy)]
pub enum Gesture {
    Begin,
    Move(DragEvent),
    Drop,
    Cancel,
    Step(DragStep),
}

#[derive(Default)]
pub(super) struct Arranging {
    /// Of the picture. Known once it was on screen.
    size: Rc<Cell<Point>>,
    /// A drag began, and its first movement tells where.
    begins: bool,
    drag: Option<Drag>,
    slide: Rc<Slide>,
    /// The computer that the arrow keys move.
    chosen: Option<Id>,
    /// Plays as long as the wave runs.
    sound: Option<HeldSound>,
    /// Counts the changes of all this.
    changes: u64,
}

#[derive(Clone)]
struct Drag {
    id: Id,
    pointer: Point,
    /// From the middle of the card to the pointer.
    grip: Point,
    over: Option<Over>,
}

/// The computer below the pointer, with the grid around it.
#[derive(Clone)]
struct Over {
    id: Id,
    side: Option<[i8; 2]>,
    start: Rc<Start>,
}

/// Cards on the way to their cells.
#[derive(Default)]
struct Slide {
    from: Vec<(Id, Point)>,
    /// Shows that it was dropped once it arrives.
    dropped: Option<Id>,
    start: Start,
}

/// Where the cells are.
struct Board {
    places: Vec<(Id, [i32; 2])>,
    origin: Point,
    cell: Point,
}

impl Board {
    /// There is a free cell on every side.
    fn new(places: Vec<(Id, [i32; 2])>, size: Point) -> Self {
        let count = |axis: usize| {
            let last = places.iter().map(|(_, cell)| cell[axis]).max();
            (last.unwrap_or(0) + 3) as f32
        };
        let [columns, rows] = [count(0), count(1)];
        let width = CELL.min(size[0] / columns).min(size[1] / rows / RATIO);
        let cell = [width, width * RATIO];
        Self {
            places,
            origin: [
                0.5 * (size[0] - (columns - 2.) * cell[0]),
                0.5 * (size[1] - (rows - 2.) * cell[1]),
            ],
            cell,
        }
    }

    fn cell_of(&self, id: Id) -> Option<[i32; 2]> {
        let mut places = self.places.iter();
        places.find(|(who, _)| *who == id).map(|(_, cell)| *cell)
    }

    fn at(&self, cell: [i32; 2]) -> Option<Id> {
        let mut places = self.places.iter();
        places.find(|(_, taken)| *taken == cell).map(|(id, _)| *id)
    }

    fn middle(&self, cell: [i32; 2]) -> Point {
        std::array::from_fn(|axis| self.origin[axis] + (cell[axis] as f32 + 0.5) * self.cell[axis])
    }

    fn cell_at(&self, point: Point) -> [i32; 2] {
        std::array::from_fn(|axis| {
            ((point[axis] - self.origin[axis]) / self.cell[axis]).floor() as i32
        })
    }

    /// What a pointer with the card of `dragged` points at. The grid of a
    /// computer stays until the pointer leaves it or finds another computer.
    fn over(&self, dragged: Id, pointer: Point, before: Option<&Over>) -> Option<Over> {
        let cell = self.cell_at(pointer);
        let (id, side) = match self.at(cell) {
            Some(id) if id != dragged => (id, Some([0, 0])),
            // Its own cell is free, but a drop there changes nothing.
            taken => {
                let id = before?.id;
                let from = self.cell_of(id)?;
                let side = [cell[0] - from[0], cell[1] - from[1]];
                if side.iter().any(|step| step.abs() > 1) {
                    return None;
                }
                let side = side.map(|step| step as i8);
                (id, taken.is_none().then_some(side))
            }
        };
        let same = before.filter(|over| over.id == id && over.side == side);
        Some(same.cloned().unwrap_or_else(|| Over {
            id,
            side,
            start: Rc::default(),
        }))
    }
}

impl Panel {
    fn board(&self) -> Option<Board> {
        let size = self.arranging.size.get();
        (size[0] > 0.).then(|| Board::new(self.state.places(), size))
    }

    /// Whether there is something to arrange.
    fn arranges(&self) -> bool {
        !self.state.runtime.paused && self.state.peers.iter().any(|p| p.trusted)
    }

    pub(super) fn arrangement(&self) -> Option<View> {
        if !self.arranges() {
            return None;
        }
        let state = &self.arranging;
        let picture = Picture {
            computers: self.computers(),
            places: self.state.places(),
            local: self.state.local,
            accent: self.state.preferences.accent.rgb(),
            light: self.state.is_light(),
            highlight: self.draft.highlight,
            size: state.size.clone(),
            drag: state.drag.clone(),
            slide: state.slide.clone(),
            chosen: self.chosen(),
            rest: Cell::new(false),
        };
        let mut hash = DefaultHasher::new();
        state.changes.hash(&mut hash);
        (&picture.computers, &picture.places, picture.local).hash(&mut hash);
        (picture.accent, picture.light, picture.highlight as u8).hash(&mut hash);
        let title = tr("Arrange computers");
        let chosen = picture.name(self.chosen()).unwrap_or_default();
        let canvas = Canvas::sized(picture, hash.finish())
            .animate(FRAME)
            // The way of a card to its new cell is no decoration.
            .live_input(state.drag.is_none())
            .decorative()
            .key("places")
            .width(Extent::FILL)
            .height(Extent::Px(HEIGHT));
        // The frames of the cards are drawings above this one, and only let
        // the pointer through to a control.
        let canvas = Draggable::new(canvas, DragRole::Reorder)
            .key("arrange")
            .label(title)
            .value_text(chosen)
            .width(Extent::FILL)
            .axis(Orientation::Both)
            .on_drag_start(Message::Arrange(Gesture::Begin))
            .on_drag(|event| Message::Arrange(Gesture::Move(event)))
            .on_drag_end(Message::Arrange(Gesture::Drop))
            .on_drag_cancel(Message::Arrange(Gesture::Cancel))
            .on_step(|step| Message::Arrange(Gesture::Step(step)));
        let help = "Drag a computer onto another one and drop it on one of its sides, or in the middle to swap them. The switch overlay follows this order on all your computers.";
        let card = group()
            .gap(SM)
            .child(section(title))
            .child(Label::caption(tr(help)).color(FAINT))
            .child(canvas);
        Some(shimmer(Surface::new().padding(Size::Lg).child(card)))
    }

    fn computers(&self) -> Vec<Tile> {
        let local = Tile {
            id: self.state.local,
            name: self.state.preferences.name.clone(),
            os: Some(self.local_os.to_owned()),
            here: true,
        };
        let peers = self.state.peers.iter().filter(|p| p.trusted);
        let peers = peers.map(|p| Tile {
            id: p.id,
            name: p.name.clone(),
            os: p.os.clone(),
            here: p.ready,
        });
        std::iter::once(local).chain(peers).collect()
    }

    fn chosen(&self) -> Id {
        let known = |id: &Id| self.state.peers.iter().any(|p| p.id == *id && p.trusted);
        let chosen = self.arranging.chosen.filter(known);
        chosen.unwrap_or(self.state.local)
    }

    pub(super) fn arrange(&mut self, gesture: Gesture) {
        let Some(board) = self.board() else { return };
        let state = &mut self.arranging;
        state.changes += 1;
        match gesture {
            Gesture::Begin => state.begins = true,
            Gesture::Move(event) => {
                let begins = std::mem::take(&mut state.begins);
                let start = sub(event.position, event.delta);
                // A click moves nothing.
                if state.drag.is_none()
                    && let Some(id) = board.at(board.cell_at(start))
                {
                    state.chosen = Some(id);
                    if !begins {
                        return;
                    }
                    let middle = board.middle(board.cell_of(id).unwrap());
                    state.slide = Rc::default();
                    state.drag = Some(Drag {
                        id,
                        pointer: start,
                        grip: sub(start, middle),
                        over: None,
                    });
                }
                if let Some(drag) = &mut state.drag {
                    drag.pointer = event.position;
                    drag.over = board.over(drag.id, drag.pointer, drag.over.as_ref());
                }
                self.sound();
            }
            Gesture::Drop => {
                state.begins = false;
                let target = state.drag.as_ref().and_then(|drag| {
                    let over = drag.over.as_ref()?;
                    Some((drag.id, over.id, over.side?))
                });
                match target {
                    Some((id, beside, side)) => self.put(id, beside, side),
                    None if state.drag.is_some() => self.glide(None),
                    None => {}
                }
            }
            Gesture::Cancel => self.glide(None),
            Gesture::Step(step) if state.drag.is_none() => self.steer(&board, step),
            Gesture::Step(_) => {}
        }
    }

    /// Move a computer with the arrow keys. Page up and down choose which one.
    fn steer(&mut self, board: &Board, step: DragStep) {
        let id = self.chosen();
        if step.big {
            let ids = self.state.by_place();
            let at = ids.iter().position(|who| *who == id).unwrap_or(0);
            let next = if step.steps > 0 { ids.len() - 1 } else { 1 };
            self.arranging.chosen = Some(ids[(at + next) % ids.len()]);
            return;
        }
        let steps = step.steps.signum();
        let way = match step.axis {
            // Up counts as more.
            Orientation::Vertical => [0, -steps],
            _ => [steps, 0],
        };
        let Some(from) = board.cell_of(id) else {
            return;
        };
        let to = [from[0] + way[0], from[1] + way[1]];
        let sides = board.places.iter().filter(|(other, _)| *other != id);
        let mut sides = sides.map(|(id, cell)| (*id, [to[0] - cell[0], to[1] - cell[1]]));
        let next = |side: &[i32; 2]| side.iter().all(|step| step.abs() <= 1);
        let target = match board.at(to) {
            Some(other) => Some((other, [0, 0])),
            None => sides.find(|(_, side)| next(side)),
        };
        if let Some((beside, side)) = target {
            self.put(id, beside, side.map(|step| step as i8));
        }
    }

    fn put(&mut self, id: Id, beside: Id, side: [i8; 2]) {
        let layout = self.state.arranged(id, beside, side);
        // The sound of the wave only has to end.
        if layout.is_some() && self.arranging.sound.is_none() {
            play_sound(self.draft.vibe, self.volume());
        }
        self.glide(layout.is_some().then_some(id));
        if let Some(layout) = layout {
            // The other computers and the popup hear of it from the tray.
            self.state.layout = layout;
            self.submit(Command::Arrange(id, beside, side));
        }
    }

    fn volume(&self) -> u8 {
        if self.draft.sound {
            self.draft.volume
        } else {
            0
        }
    }

    /// Whether a wave runs to a free cell.
    fn waves(&self) -> bool {
        let over = self.arranging.drag.as_ref().and_then(|d| d.over.as_ref());
        over.and_then(|over| over.side)
            .is_some_and(|side| side != [0, 0])
    }

    /// The wave sounds like someone who hammers the switch shortcut.
    fn sound(&mut self) {
        let sound = self.arranging.sound.take();
        self.arranging.sound = (self.waves())
            .then(|| sound.or_else(|| hold_sound(self.draft.vibe, self.volume())))
            .flatten();
    }

    /// Another page or a pause can take the picture away in the middle of a drag.
    pub(super) fn stop_hidden_drag(&mut self) {
        let runtime = &self.state.runtime;
        let covered = self.updates || self.support || runtime.setup || runtime.input_blocked;
        let shown = self.settings && self.tab == 2 && !covered && self.arranges();
        if self.arranging.drag.is_some() && !shown {
            self.glide(None);
        }
    }

    /// Let the cards slide from where they are now to the cells they get.
    pub(super) fn glide(&mut self, dropped: Option<Id>) {
        let Some(board) = self.board() else { return };
        let mut from: Vec<_> = (board.places.iter())
            .map(|(id, cell)| (*id, board.middle(*cell)))
            .collect();
        if let Some(drag) = self.arranging.drag.take()
            && let Some((_, at)) = from.iter_mut().find(|(id, _)| *id == drag.id)
        {
            *at = drag.middle();
        }
        self.sound();
        self.arranging.begins = false;
        self.arranging.changes += 1;
        self.arranging.slide = Rc::new(Slide {
            from,
            dropped,
            start: Start::default(),
        });
    }
}

impl Drag {
    fn middle(&self) -> Point {
        [
            self.pointer[0] - self.grip[0],
            self.pointer[1] - self.grip[1],
        ]
    }
}

#[derive(Hash)]
struct Tile {
    id: Id,
    name: String,
    os: Option<String>,
    /// Whether it is connected.
    here: bool,
}

struct Picture {
    computers: Vec<Tile>,
    places: Vec<(Id, [i32; 2])>,
    local: Id,
    accent: [u8; 3],
    light: bool,
    highlight: Highlight,
    size: Rc<Cell<Point>>,
    drag: Option<Drag>,
    slide: Rc<Slide>,
    chosen: Id,
    rest: Cell<bool>,
}

/// A card on the picture.
#[derive(Clone, Copy)]
struct Card {
    middle: Point,
    half: Point,
    alpha: f32,
    /// How far it stands out, and its beat.
    stands: f32,
    beat: f32,
    /// How far it steps back.
    dim: f32,
}

impl SizedDrawing for Picture {
    fn draw(&self, frame: &DrawingFrame) -> CanvasPicture {
        self.size.set(frame.size);
        let board = Board::new(self.places.clone(), frame.size);
        let since = self.slide.start.since(frame.time);
        let landed = since - SLIDE;
        let ends = if self.slide.dropped.is_some() {
            SHOW + REST
        } else {
            0.
        };
        self.rest.set(self.drag.is_none() && landed >= ends);

        // The one that was dropped stands out like the active one in the popup.
        let mut glow = Glow::default();
        if self.slide.dropped.is_some() && landed > 0. {
            let leaves = smooth(1. - (landed - SHOW) / REST);
            glow.grown = (1. - (-9. * landed).exp() * (13. * landed).cos()) * leaves;
            glow.age = landed;
        }
        let half = board.cell.map(|side| 0.5 * (side - GAP * board.cell[0]));
        let arrived = ease(since / SLIDE);
        let card = |id: Id, cell: [i32; 2]| {
            let to = board.middle(cell);
            let from = self.slide.from.iter().find(|(who, _)| *who == id);
            let middle = from.map_or(to, |(_, from)| mix(*from, to, arrived));
            let here = self.tile(id).is_none_or(|tile| tile.here);
            let mut card = Card {
                middle,
                half,
                alpha: if here { 1. } else { 0.55 },
                stands: 0.,
                beat: 0.,
                dim: 0.,
            };
            let busy = glow.grown.clamp(0., 1.);
            let own = if self.slide.dropped == Some(id) {
                card.stands = busy;
                card.beat = glow.beat();
                card.alpha += (1. - card.alpha) * busy;
                glow
            } else {
                card.dim = busy;
                Glow::default()
            };
            card.half = half.map(|side| side * own.scale(self.highlight, busy));
            card
        };

        let mut draw = Drawing {
            commands: vec![],
            accent: self.accent,
            light: self.light,
        };
        let mut cards: Vec<_> = self
            .places
            .iter()
            .map(|(id, at)| (*id, card(*id, *at)))
            .collect();
        // The one that was dropped passes over the others.
        cards.sort_by_key(|(id, _)| self.slide.dropped == Some(*id));
        let over = self.drag.as_ref().and_then(|drag| drag.over.as_ref());
        if let Some(over) = over
            && let Some(cell) = board.cell_of(over.id)
        {
            self.grid(&mut draw, &board, half, cell, over);
        }
        let dragged = self.drag.as_ref().map(|drag| drag.id);
        for (id, card) in &mut cards {
            if Some(*id) == dragged {
                // Its place waits for it.
                draw.slot(*card, 0.35, 0.);
                card.alpha = 0.;
                continue;
            }
            if card.stands > 0. {
                draw.halo(*card, self.highlight, landed);
            }
            draw.body(*card, *id == self.local, self.highlight);
            if card.stands > 0. && self.highlight == Highlight::Beacon {
                draw.chase(*card, landed);
            }
            if frame.state.focus_visible && self.chosen == *id {
                draw.outline(*card, 3., 1.5, 1.);
            }
        }
        // What the pointer carries, and the other one if they swap.
        let mut carried = vec![];
        if let Some(drag) = &self.drag {
            let side = over.and_then(|over| over.side);
            if let Some(over) = over
                && side == Some([0, 0])
                && let Some(home) = board.cell_of(drag.id)
            {
                let mut home = card(over.id, home);
                home.alpha *= 0.5;
                carried.push((over.id, home));
            }
            let mut ghost = card(drag.id, [0, 0]);
            ghost.middle = drag.middle();
            ghost.alpha = if side.is_some() { 0.62 } else { 0.85 };
            carried.push((drag.id, ghost));
        }
        for (id, card) in &carried {
            draw.body(*card, *id == self.local, self.highlight);
        }
        if let Some(over) = over
            && let Some(cell) = board.cell_of(over.id)
        {
            let grown = over.start.since(frame.time);
            let from = board.middle(cell);
            match over.side {
                Some([0, 0]) => draw.outline(card(over.id, cell), 2.5, 2., ease(grown / 0.15)),
                Some(side) => {
                    let to = [cell[0] + i32::from(side[0]), cell[1] + i32::from(side[1])];
                    draw.wave(from, board.middle(to), frame.time, ease(grown / 0.25));
                }
                None => {}
            }
        }
        let swaps = |id| over.is_some_and(|over| over.id == id && over.side == Some([0, 0]));
        // Two names on top of each other are hard to read.
        for (id, card) in cards.iter().filter(|(id, _)| !swaps(*id)).chain(&carried) {
            self.label(&mut draw, *id, *card);
        }
        draw.commands.into()
    }

    fn at_rest(&self) -> bool {
        self.rest.get()
    }
}

impl Picture {
    fn tile(&self, id: Id) -> Option<&Tile> {
        self.computers.iter().find(|tile| tile.id == id)
    }

    fn name(&self, id: Id) -> Option<String> {
        self.tile(id).map(|tile| tile.name.clone())
    }

    /// The free cells around a computer, each with an arrow away from it.
    fn grid(&self, draw: &mut Drawing, board: &Board, half: Point, at: [i32; 2], over: &Over) {
        for row in -1..=1 {
            for column in -1..=1 {
                let cell = [at[0] + column, at[1] + row];
                let home = self.drag.as_ref().and_then(|drag| board.cell_of(drag.id));
                if board.at(cell).is_some() || home == Some(cell) {
                    continue;
                }
                let chosen = over.side.map(|side| side.map(i32::from)) == Some([column, row]);
                let card = Card {
                    middle: board.middle(cell),
                    half,
                    alpha: 1.,
                    stands: 0.,
                    beat: 0.,
                    dim: 0.,
                };
                let (line, fill) = if chosen { (1., 0.2) } else { (0.45, 0.06) };
                draw.slot(card, line, fill);
                draw.arrow(
                    card,
                    [column as f32, row as f32],
                    if chosen { 1. } else { 0.7 },
                );
            }
        }
    }

    /// The name on a card, above everything else on it, and the logo.
    fn label(&self, draw: &mut Drawing, id: Id, card: Card) {
        let Some(tile) = self.tile(id) else { return };
        let filled = card.stands > 0.5 && self.highlight == Highlight::Spotlight;
        let ink = match (filled, self.light) {
            (true, _) if bright(self.accent) => INK,
            (false, true) => INK,
            _ => WHITE,
        };
        let shows = card.alpha * (1. - 0.45 * card.dim);
        let [r, g, b] = ink;
        let color = Color::from_rgba_unmultiplied(r, g, b, (255. * shows).round() as u8);
        if let Some(logo) = relay_desktop::OsLogo::for_os(tile.os.as_deref()) {
            let side = 1.25 * card.half[1];
            let light = ink == INK;
            let source = ImageSource::Bytes {
                name: format!("{}-{light}.png", logo.label),
                mime: "image/png".into(),
                bytes: logo.picture(light),
            };
            let [x, y] = card.middle;
            let place = [x - 0.5 * side, y - 0.5 * side, side, side];
            draw.commands.push(DrawCmd::Image(Rc::new(CanvasImage {
                opacity: 0.16 * shows,
                ..CanvasImage::new(source, place)
            })));
        }
        let (lines, size) = fit(&tile.name, 2. * card.half[0] - 12.);
        let top = card.middle[1] - 0.6 * size * (lines.len() - 1) as f32;
        for (i, line) in lines.into_iter().enumerate() {
            draw.commands.push(DrawCmd::SizedText {
                position: [card.middle[0], top + 1.2 * size * i as f32],
                text: line,
                role: TextRole::Title,
                size: FontSize::Custom(size),
                color: ColorRef::Custom(color),
                anchor: TextAnchor::CENTER,
            });
        }
    }
}

/// The lines of a name and their size, in a card with this much `room`.
fn fit(name: &str, room: f32) -> (Vec<String>, f32) {
    const LARGEST: f32 = 14.;
    const SMALLEST: f32 = 10.;
    let size = |lines: &[&str]| {
        let widest = lines
            .iter()
            .map(|line| text_width(line))
            .fold(0.1, f32::max);
        (room / widest).min(LARGEST)
    };
    let whole = size(&[name]);
    let halves = name.split_once([' ', '-']);
    if whole < LARGEST - 2.
        && let Some((first, second)) = halves
        && size(&[first, second]) > whole.max(SMALLEST)
    {
        let size = size(&[first, second]);
        return (vec![first.into(), second.into()], size);
    }
    if whole >= SMALLEST {
        return (vec![name.into()], whole);
    }
    let mut short = name.to_owned();
    while !short.is_empty() && text_width(&short) + 1. > room / SMALLEST {
        short.pop();
    }
    (vec![format!("{}…", short.trim_end())], SMALLEST)
}

struct Drawing {
    commands: Vec<DrawCmd>,
    accent: [u8; 3],
    light: bool,
}

impl Drawing {
    fn path(
        &mut self,
        points: Vec<Point>,
        closed: bool,
        fill: Paint,
        stroke: Option<(f32, Paint)>,
    ) {
        self.commands.push(DrawCmd::Path {
            points,
            closed,
            fill,
            stroke,
        });
    }

    /// Light on a dark page, a deep shade on a light one.
    fn hot(&self) -> [u8; 3] {
        if self.light {
            self.accent.map(|c| (f32::from(c) * 0.66) as u8)
        } else {
            blend(self.accent, WHITE, 0.75)
        }
    }

    /// The accent, dark enough to see on a light page.
    fn line(&self) -> [u8; 3] {
        if self.light && bright(self.accent) {
            self.hot()
        } else {
            self.accent
        }
    }

    /// Cut metal, as in the popup.
    fn body(&mut self, card: Card, lit: bool, highlight: Highlight) {
        let mut shades = if self.light {
            [[255, 255, 255], [154, 164, 178], [255; 3], [224, 226, 229]]
        } else {
            [[103, 114, 130], [45, 51, 61], [45, 52, 65], [12, 15, 21]]
        };
        let full = if bright(self.accent) { 0.86 } else { 0.6 };
        let deep = blend([0; 3], self.accent, full);
        let (metal, bevel) = match highlight {
            Highlight::Heartbeat => (0.25 + 0.6 * card.beat, 0.5 + 0.5 * card.beat),
            Highlight::Spotlight => (0.96, 1.),
            Highlight::Beacon => (0.3, 0.6),
        };
        let back = card.dim * if self.light { 0.2 } else { 0.5 };
        for (i, shade) in shades.iter_mut().enumerate() {
            let (color, share) = if i < 2 {
                (self.accent, bevel)
            } else {
                (blend([0; 3], deep, [1., 0.68][i - 2]), metal)
            };
            *shade = blend(blend(*shade, color, share * card.stands), [0; 3], back);
        }
        for (grown, alpha) in [(4., 0.05), (2.5, 0.08), (1., 0.12)] {
            let mut shadow = cut(card, grown);
            for point in &mut shadow {
                point[1] += 2.;
            }
            let color = custom([7, 10, 15]).alpha(alpha * card.alpha);
            self.path(shadow, true, color.into(), None);
        }
        let paint = |from: [u8; 3], to: [u8; 3]| {
            let [from, to] = [from, to].map(|c| custom(c).alpha(card.alpha));
            Paint::Linear(LinearGradient::new(from, to, 90.))
        };
        self.path(cut(card, 0.), true, paint(shades[0], shades[1]), None);
        self.path(cut(card, -1.), true, paint(shades[2], shades[3]), None);
        if lit {
            self.edge(card);
        }
    }

    /// The accent along the left and the lower edge, like on every card.
    fn edge(&mut self, card: Card) {
        let [left, _, corner, end] = {
            let points = cut(card, -0.75);
            [points[7], points[0], points[6], points[5]]
        };
        let start = mix(corner, left, 0.75);
        let mut before = [start, corner];
        let mut pieces = vec![(before, 0.8)];
        before = [corner, end];
        pieces.push((before, 0.8));
        let last = [card.middle[0] + 0.3 * card.half[0], end[1]];
        for i in 0..6 {
            let [from, to] = [i, i + 1].map(|i| mix(end, last, i as f32 / 6.));
            pieces.push(([from, to], 0.8 * (1. - i as f32 / 6.)));
        }
        for (points, alpha) in pieces {
            let color = custom(self.line()).alpha(alpha * card.alpha);
            self.path(
                points.into(),
                false,
                Paint::None,
                Some((1.75, color.into())),
            );
        }
    }

    /// An empty place.
    fn slot(&mut self, card: Card, line: f32, fill: f32) {
        let color = custom(self.line());
        let fill = color.alpha(fill).into();
        let stroke = Some((1.25, color.alpha(line).into()));
        self.path(cut(card, -1.), true, fill, stroke);
    }

    fn outline(&mut self, card: Card, distance: f32, width: f32, alpha: f32) {
        let color = custom(self.line()).alpha(alpha);
        self.path(
            cut(card, distance),
            true,
            Paint::None,
            Some((width, color.into())),
        );
    }

    fn arrow(&mut self, card: Card, way: Point, alpha: f32) {
        let length = way[0].hypot(way[1]);
        let [x, y] = way.map(|side| side / length);
        let long = 0.36 * card.half[1];
        let head = 0.62 * long;
        let at = |along: f32, across: f32| {
            let [cx, cy] = card.middle;
            [cx + along * x - across * y, cy + along * y + across * x]
        };
        let stroke = Some((2., custom(self.line()).alpha(alpha).into()));
        self.path(
            vec![at(-long, 0.), at(long, 0.)],
            false,
            Paint::None,
            stroke,
        );
        let tip = vec![at(long - head, -head), at(long, 0.), at(long - head, head)];
        self.path(tip, false, Paint::None, stroke);
    }

    /// The three strands of the popup, which flow from one place to another
    /// with the light at their end.
    fn wave(&mut self, from: Point, to: Point, time: f64, grown: f32) {
        // How many waves fit in 100 points, how fast they run, and how high
        // they are in points.
        const STRANDS: [(f32, f32, f32); 3] = [(1.9, 1.5, 15.), (3.7, 2.3, 12.), (8.3, 3.4, 7.)];
        const STEP: f32 = 1.5;
        let way = [to[0] - from[0], to[1] - from[1]];
        let length = way[0].hypot(way[1]).max(1.);
        let [x, y] = way.map(|side| side / length);
        let reach = length * grown;
        let time = (time % 1000.) as f32;
        let point = |along: f32, across: f32| {
            [
                from[0] + along * x - across * y,
                from[1] + along * y + across * x,
            ]
        };
        // Beats leave the middle one after the other.
        let loud = |along: f32| {
            let beat = 0.5 + 0.5 * (TAU * (along / 75. - 1.9 * time)).cos();
            let ends = smooth(along / 16.) * smooth((reach - along) / 20.);
            (0.3 + 0.7 * beat * beat) * ends
        };
        let count = (reach / STEP).ceil() as usize + 1;
        let along = |i: usize| (i as f32 * STEP).min(reach);
        let accent = custom(self.accent);
        let hot = custom(self.hot());
        let glow = if self.light { 0.6 } else { 1. };
        self.path(
            vec![from, point(reach, 0.)],
            false,
            Paint::None,
            Some((1., accent.alpha(0.5).into())),
        );
        let strands = STRANDS.map(|(waves, speed, height)| {
            let line = (0..count).map(|i| {
                let s = along(i);
                let phase = TAU * (waves * s / 100. - speed * time);
                // A second wave keeps it from repeating.
                let sway = phase.sin() + 0.45 * (1.63 * phase + 0.7 * time).sin();
                point(s, 0.72 * height * sway * loud(s))
            });
            line.collect::<Vec<_>>()
        });
        for (width, alpha) in [(9., 0.10), (4.5, 0.20)] {
            for strand in &strands {
                let light = Some((width, accent.alpha(alpha * glow).into()));
                self.path(strand.clone(), false, Paint::None, light);
            }
        }
        for (i, strand) in strands.into_iter().enumerate() {
            let light = hot.alpha(1. - 0.2 * i as f32);
            self.path(strand, false, Paint::None, Some((1.25, light.into())));
        }
        let beat = 0.5 + 0.5 * (TAU * (reach / 75. - 1.9 * time)).cos();
        let center = point(reach, 0.);
        for (radius, alpha) in [(13., 0.10), (9., 0.16), (6., 0.3)] {
            self.commands.push(DrawCmd::Circle {
                center,
                radius: radius * (0.8 + 0.3 * beat),
                fill: accent.alpha(alpha * glow).into(),
                stroke: None,
            });
        }
        let gem = 3. + 1.6 * beat;
        let gem = [[0., -gem], [gem, 0.], [0., gem], [-gem, 0.]];
        let gem = gem.map(|corner| add(center, corner)).into();
        self.path(gem, true, hot.alpha(1.).into(), None);
    }

    /// The light around a computer that stands out.
    fn halo(&mut self, card: Card, highlight: Highlight, age: f32) {
        let accent = custom(self.accent);
        let burst = (-age / 0.22).exp();
        let (power, reach) = match highlight {
            Highlight::Heartbeat => (0.25 + 0.7 * card.beat, 8. + 6. * card.beat),
            Highlight::Spotlight => (0.4, 10.),
            Highlight::Beacon => (0.45, 8.),
        };
        let paper = if self.light { 0.6 } else { 1. };
        for i in (1..=6).rev() {
            let away = i as f32 / 6. * reach;
            let alpha = 0.16 * (power + burst) * card.stands * paper;
            self.path(
                cut(card, away),
                true,
                accent.alpha(alpha.min(0.3)).into(),
                None,
            );
        }
        if highlight == Highlight::Beacon {
            for start in [0., 0.5] {
                let phase = (0.95 * age + start).fract();
                // The first ring leaves as the card lands.
                if 0.95 * age < start {
                    continue;
                }
                let alpha = card.stands * (1. - phase).powf(1.4);
                self.outline(card, 26. * phase, 1.6, alpha);
            }
        }
    }

    /// Two lights chase each other around the edge.
    fn chase(&mut self, card: Card, age: f32) {
        const STEPS: usize = 40;
        let corners = cut(card, -1.);
        let around = |share: f32| {
            // Rays from the middle of the card to its edge.
            let (sin, cos) = (TAU * share).sin_cos();
            let ray = [cos * card.half[0], sin * card.half[1]];
            let reach = (0..corners.len()).filter_map(|i| {
                let [ax, ay] = sub(corners[i], card.middle);
                let [bx, by] = sub(corners[(i + 1) % corners.len()], card.middle);
                let edge = [bx - ax, by - ay];
                let cross = ray[0] * edge[1] - ray[1] * edge[0];
                let along = (ax * edge[1] - ay * edge[0]) / cross;
                let at = (ax * ray[1] - ay * ray[0]) / cross;
                (along > 0. && (-0.001..=1.001).contains(&at)).then_some(along)
            });
            let reach = reach.fold(f32::INFINITY, f32::min).min(2.);
            add(card.middle, ray.map(|side| side * reach))
        };
        for i in 0..STEPS {
            let [from, to] = [i, i + 1].map(|i| i as f32 / STEPS as f32);
            let share = 0.5 * (from + to);
            let light = (0.5 + 0.5 * (TAU * (2. * share - 1.1 * age)).cos()).powi(5);
            let color = custom(blend(self.line(), self.hot(), light));
            let alpha = card.stands * (0.45 + 0.55 * light);
            let line = Some((1.5 + light, color.alpha(alpha).into()));
            self.path(vec![around(from), around(to)], false, Paint::None, line);
        }
    }
}

/// The outline of a card with cut corners, clockwise from the left end of its
/// top. `grown` moves it outward.
fn cut(card: Card, grown: f32) -> Vec<Point> {
    let [x, y] = card.middle;
    let [w, h] = card.half.map(|side| (side + grown).max(1.));
    // As much as on the cards of the popup.
    let corner = 0.157 * card.half[0] + grown * (2. - std::f32::consts::SQRT_2);
    let corner = corner.clamp(0., h);
    let (near, far) = (w - corner, h - corner);
    [
        [-near, -h],
        [near, -h],
        [w, -far],
        [w, far],
        [near, h],
        [-near, h],
        [-w, far],
        [-w, -far],
    ]
    .map(|point| add([x, y], point))
    .into()
}

fn custom([r, g, b]: [u8; 3]) -> ColorRef {
    ColorRef::Custom(Color::from_rgb(r, g, b))
}

fn blend(from: [u8; 3], to: [u8; 3], share: f32) -> [u8; 3] {
    let share = share.clamp(0., 1.);
    std::array::from_fn(|i| {
        let [from, to] = [from[i], to[i]].map(f32::from);
        (from + (to - from) * share).round() as u8
    })
}

/// Whether dark letters read better on this color.
fn bright([r, g, b]: [u8; 3]) -> bool {
    0.3 * f32::from(r) + 0.59 * f32::from(g) + 0.11 * f32::from(b) > 140.
}

fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn mix(a: Point, b: Point, share: f32) -> Point {
    [a[0] + (b[0] - a[0]) * share, a[1] + (b[1] - a[1]) * share]
}

fn smooth(share: f32) -> f32 {
    let share = share.clamp(0., 1.);
    share * share * (3. - 2. * share)
}

/// Quick at first and slow at the end.
fn ease(share: f32) -> f32 {
    1. - (1. - share.clamp(0., 1.)).powi(3)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::{Event, Point as At, mouse};
    use std::cell::Ref;
    use ueye_iced::headless::HeadlessWindow;

    /// A window with a panel that the tests can look into.
    struct Window {
        window: HeadlessWindow<Shared>,
        panel: Rc<RefCell<Panel>>,
    }

    struct Shared(Rc<RefCell<Panel>>);

    impl Program for Shared {
        type Message = Message;

        fn update(&mut self, message: Message) {
            self.0.borrow_mut().update(message);
        }

        fn view(&self) -> View {
            self.0.borrow().view()
        }
    }

    const DESK: Id = [1; 32];
    const STUDIO: Id = [2; 32];
    const ORION: Id = [3; 32];

    fn window(light: bool, highlight: Highlight) -> Window {
        let peer = |id, name: &str, os: &str, ready| Computer {
            id,
            name: name.into(),
            os: Some(os.into()),
            trusted: true,
            online: ready,
            ready,
        };
        let mut preferences = Preferences::new("Desk".into());
        (preferences.light, preferences.system_theme) = (light, false);
        preferences.highlight = highlight;
        let state = Snapshot {
            local: DESK,
            target: DESK,
            preferences,
            announced_name: String::new(),
            peers: vec![
                peer(STUDIO, "Windows 11", "windows", true),
                peer(ORION, "Orion", "linux", false),
            ],
            notice: None,
            layout: Layout::default(),
            runtime: Default::default(),
        };
        let mut panel = Panel::scene(state, true);
        panel.tab = 2;
        let theme = panel_theme(panel.state.preferences.accent, light);
        let panel = Rc::new(RefCell::new(panel));
        let mut window = HeadlessWindow::new(Shared(panel.clone()), (540., 1100.), theme);
        window.advance(Duration::from_millis(500));
        Window { window, panel }
    }

    /// From the top left of the picture to a point of the window.
    fn at(window: &Window, point: Point) -> At {
        let mut rects = window.window.rects().into_iter();
        let is = |path: &[String]| path.last().is_some_and(|key| key == "places");
        let (_, rect) = rects.find(|(path, _)| is(path)).expect("a picture");
        At::new(rect.x + point[0], rect.y + point[1])
    }

    fn panel(window: &Window) -> Ref<'_, Panel> {
        window.panel.borrow()
    }

    fn point(window: &mut Window, to: Point) {
        let position = at(window, to);
        window
            .window
            .send(&Event::Mouse(mouse::Event::CursorMoved { position }));
        window.window.advance(Duration::from_millis(16));
    }

    fn press(window: &mut Window) {
        window
            .window
            .send(&Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Left,
            )));
    }

    fn release(window: &mut Window) {
        window
            .window
            .send(&Event::Mouse(mouse::Event::ButtonReleased(
                mouse::Button::Left,
            )));
    }

    fn middle(window: &Window, cell: [i32; 2]) -> Point {
        panel(window).board().unwrap().middle(cell)
    }

    /// Set `KEYWAVE_PREVIEW_DIR` to look at some of the frames.
    fn save(window: &mut Window, name: &str) {
        let Some(dir) = std::env::var_os("KEYWAVE_PREVIEW_DIR") else {
            return;
        };
        let (width, height) = window.window.size();
        let pixels = window.window.screenshot_at_scale(2.);
        let file = std::fs::File::create(PathBuf::from(dir).join(name)).unwrap();
        let mut image = png::Encoder::new(file, 2 * width as u32, 2 * height as u32);
        image.set_color(png::ColorType::Rgba);
        let mut image = image.write_header().unwrap();
        image.write_image_data(&pixels).unwrap();
    }

    #[test]
    fn a_computer_drops_above_another() {
        drops("beacon", false, Highlight::Beacon, [0, -1]);
    }

    #[test]
    fn a_computer_drops_on_a_corner_of_another() {
        drops("heartbeat", true, Highlight::Heartbeat, [-1, 1]);
    }

    #[test]
    fn a_computer_drops_on_the_left_of_another() {
        drops("spotlight", false, Highlight::Spotlight, [-1, 0]);
    }

    /// Drop a computer on a side of another, and swap two of them.
    fn drops(name: &str, light: bool, highlight: Highlight, side: [i8; 2]) {
        let mut window = window(light, highlight);
        save(&mut window, &format!("{name}-0.png"));
        assert_eq!(panel(&window).state.by_place(), [DESK, ORION, STUDIO]);
        let (start, desk) = (middle(&window, [2, 0]), middle(&window, [0, 0]));
        let free = middle(&window, side.map(i32::from));
        point(&mut window, start);
        press(&mut window);
        point(&mut window, mix(start, desk, 0.1));
        // The grid shows once the computer is on top of another one.
        assert!(
            panel(&window)
                .arranging
                .drag
                .as_ref()
                .unwrap()
                .over
                .is_none()
        );
        point(&mut window, desk);
        window.window.advance(Duration::from_millis(300));
        assert!(!panel(&window).waves(), "it swaps");
        save(&mut window, &format!("{name}-1.png"));
        point(&mut window, add(free, [6., 4.]));
        window.window.advance(Duration::from_millis(400));
        save(&mut window, &format!("{name}-2.png"));
        let drag = panel(&window).arranging.drag.clone().unwrap();
        assert_eq!(drag.over.unwrap().side, Some(side));
        assert!(panel(&window).waves());
        release(&mut window);
        assert!(!panel(&window).waves());
        assert_eq!(panel(&window).state.by_place(), [STUDIO, DESK, ORION]);
        for (n, wait) in [(3, 100), (4, 200), (5, 250), (6, 600)] {
            window.window.advance(Duration::from_millis(wait));
            save(&mut window, &format!("{name}-{n}.png"));
        }
        window.window.advance(Duration::from_secs(3));
        save(&mut window, &format!("{name}-7.png"));

        let cell = |id| panel(&window).board().unwrap().cell_of(id).unwrap();
        let [from, to] = [ORION, DESK].map(|id| middle(&window, cell(id)));
        point(&mut window, from);
        press(&mut window);
        point(&mut window, to);
        window.window.advance(Duration::from_millis(300));
        save(&mut window, &format!("{name}-8.png"));
        release(&mut window);
        assert_eq!(panel(&window).state.by_place(), [STUDIO, ORION, DESK]);

        // Nothing happens far from every computer.
        let before = panel(&window).state.layout.clone();
        point(&mut window, from);
        press(&mut window);
        point(&mut window, [2., 2.]);
        release(&mut window);
        assert_eq!(panel(&window).state.layout, before);
        assert!(panel(&window).arranging.drag.is_none());
    }

    #[test]
    fn a_drag_ends_when_its_page_goes_away() {
        let mut window = window(false, Highlight::Beacon);
        let (start, desk) = (middle(&window, [2, 0]), middle(&window, [0, 0]));
        let free = middle(&window, [0, -1]);
        point(&mut window, start);
        press(&mut window);
        point(&mut window, desk);
        point(&mut window, free);
        let mut panel = window.panel.borrow_mut();
        panel.stop_hidden_drag();
        assert!(panel.waves());
        panel.state.runtime.paused = true;
        panel.stop_hidden_drag();
        assert!(!panel.waves());
    }

    #[test]
    fn the_arrow_keys_move_a_computer() {
        let mut window = window(false, Highlight::Beacon);
        let panel = window.panel.clone();
        let mut key = |steps, big, axis| {
            let step = DragStep { steps, big, axis };
            let message = Message::Arrange(Gesture::Step(step));
            window.window.dispatch().send(message);
            window.window.wake();
            panel.borrow().state.by_place()
        };
        use Orientation::{Horizontal, Vertical};
        // Page down chooses the next one.
        assert_eq!(key(-1, true, Vertical), [DESK, ORION, STUDIO]);
        assert_eq!(key(1, false, Horizontal), [DESK, STUDIO, ORION]);
        assert_eq!(key(-1, false, Horizontal), [DESK, ORION, STUDIO]);
        // Up and to the left, above the first one.
        assert_eq!(key(1, false, Vertical), [DESK, ORION, STUDIO]);
        assert_eq!(key(-1, false, Horizontal), [ORION, DESK, STUDIO]);
        // Nothing is next to the cell above that.
        let before = panel.borrow().state.layout.clone();
        assert_eq!(key(1, false, Vertical), [ORION, DESK, STUDIO]);
        assert_eq!(panel.borrow().state.layout, before);
    }

    #[test]
    fn names_fit_their_cards() {
        for name in ["PC", "Windows 11", "Living-room", &"W".repeat(24)] {
            let (lines, size) = fit(name, 88.);
            assert!(lines.len() <= 2 && (10. ..=14.).contains(&size), "{name}");
            for line in lines {
                assert!(text_width(&line) * size <= 88.1, "{line}");
            }
        }
    }
}
