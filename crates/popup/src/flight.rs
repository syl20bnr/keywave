//! Where the light is, and how bright everything around it is.
use std::f32::consts::FRAC_PI_2;

use super::switch::{HEIGHT, Highlight, Look, Switch};

/// Seconds for the light to come most of the way.
const REACH: f32 = 0.15;
/// Seconds for the light to turn its trail around.
const TURN: f32 = 0.07;

/// Seconds for the wave of a ring from its middle to a card.
const SHOOT: f32 = 0.3;

pub type Point = [f32; 2];

/// Places the cards in columns and rows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grid {
    /// The column and the row of each card. None of them is empty.
    cells: Vec<[usize; 2]>,
    /// The upper left corner of all the cards.
    pub origin: Point,
    pub card: f32,
    pub gap: f32,
    pub height: f32,
    /// How much larger than its plain size everything is.
    pub zoom: f32,
    /// How far each card is from the first one, unless they are in cells.
    ring: Vec<Point>,
    /// From the middle of a ring to the edges of what is there.
    hub: Point,
}

impl Grid {
    pub const CARD: f32 = 204.;
    /// The margin that the size of the cards allows for.
    const USUAL: f32 = 28.;
    /// Least space between the card in the middle of a ring and the others, so
    /// that the wave shows, and between two of the others.
    const AROUND: f32 = 84.;
    const APART: f32 = 40.;
    /// Half the size of the clipboard in the middle of a ring.
    const CLIPBOARD: Point = [46., 58.];

    /// In the middle of the page.
    pub fn new(switch: &Switch) -> Self {
        if switch.ring {
            return Self::around(switch);
        }
        let count = switch.computers.len();
        let mut cells: Vec<_> = (0..count).map(|i| [i, 0]).collect();
        if switch.cells.len() == count {
            for axis in 0..2 {
                let mut lines: Vec<_> = switch.cells.iter().map(|cell| cell[axis]).collect();
                lines.sort_unstable();
                lines.dedup();
                for (cell, at) in cells.iter_mut().zip(&switch.cells) {
                    cell[axis] = lines.binary_search(&at[axis]).unwrap();
                }
            }
        }
        // The halo of the neon cards needs more space.
        let share = match switch.look {
            Look::Keywave => 1.,
            Look::Glow => 22. / 14.,
        };
        let height = Self::height(switch.look);
        let mut grid = Self {
            cells,
            origin: [0.; 2],
            card: Self::CARD,
            gap: share * Self::USUAL,
            height,
            zoom: 1.,
            ring: vec![],
            hub: [0.; 2],
        };
        // Many computers share a small screen with smaller cards. The margin
        // has no part in that: it only moves the cards apart.
        let [wide, high] = grid.size();
        let room = HEIGHT - height + high;
        let zoom = (switch.size as f32 / 100.).min(switch.page[1] / room);
        let fit = (switch.page[0] * 0.94 / wide).min(zoom);
        grid.card *= fit;
        grid.height *= zoom;
        grid.zoom = zoom;
        grid.gap = 0.;
        let cards = grid.size();
        let page = [
            0.94 * switch.page[0],
            switch.page[1] - (HEIGHT - height) * zoom,
        ];
        grid.gap = share * fit * f32::from(switch.margin);
        for axis in 0..2 {
            let gaps = grid.cells.iter().map(|cell| cell[axis]).max();
            if let Some(gaps @ 1..) = gaps {
                let most = (page[axis] - cards[axis]) / gaps as f32;
                grid.gap = grid.gap.min(most).max(0.);
            }
        }
        let size = grid.size();
        grid.origin = [0, 1].map(|axis| (switch.page[axis] - size[axis]) / 2.);
        grid
    }

    /// Of a card at a size of 100%.
    fn height(look: Look) -> f32 {
        match look {
            // As high as every other popup of the app.
            Look::Keywave => 96.,
            Look::Glow => 124.,
        }
    }

    /// The first card in the middle and the others around it, clockwise from the
    /// top. Cards are wider than high, so the space between their edges is the
    /// same, not the distance of their middles. These are on a rounded box
    /// instead of a circle, with their middles as far from one to the next.
    fn around(switch: &Switch) -> Self {
        let others = switch.computers.len().saturating_sub(1);
        let (card, height) = (Self::CARD, Self::height(switch.look));
        let hub = if switch.clipboard(0) {
            Self::CLIPBOARD
        } else {
            [card / 2., height / 2.]
        };
        // Between the middles of two that touch.
        let (wide, high) = (hub[0] + card / 2., hub[1] + height / 2.);
        let places = |gap: f32| {
            let bend = gap * FRAC_PI_2;
            let quarter = wide + bend + high;
            let place = move |along: f32| {
                let side = (along / quarter) as usize;
                let along = along - side as f32 * quarter;
                // Every other quarter goes from a side to the top or bottom.
                let along = if side % 2 == 1 {
                    quarter - along
                } else {
                    along
                };
                let [x, y] = if along < wide {
                    [along, high + gap]
                } else if along < wide + bend {
                    let (sin, cos) = ((along - wide) / gap).sin_cos();
                    [wide + gap * sin, high + gap * cos]
                } else {
                    [wide + gap, quarter - along]
                };
                [
                    if side < 2 { x } else { -x },
                    if side.is_multiple_of(3) { -y } else { y },
                ]
            };
            // The same way along the box is a shorter straight line around a
            // corner, so give each step its share until the lines are equal.
            let around = 4. * quarter;
            let mut steps = vec![around / others as f32; others];
            let mut tries = 0;
            loop {
                let mut along = 0.;
                let ring: Vec<Point> = (steps.iter())
                    .map(|step| {
                        let at = place(along);
                        along += step;
                        at
                    })
                    .collect();
                let lines: Vec<f32> = (0..others)
                    .map(|i| length(sub(ring[(i + 1) % others], ring[i])))
                    .collect();
                let mean = lines.iter().sum::<f32>() / others as f32;
                tries += 1;
                let done = others < 3 || tries > 20;
                if done || lines.iter().all(|line| (line - mean).abs() < 0.1) {
                    return std::iter::once([0.; 2]).chain(ring).collect::<Vec<_>>();
                }
                for (step, line) in steps.iter_mut().zip(&lines) {
                    *step *= mean / line;
                }
                let share = around / steps.iter().sum::<f32>();
                steps.iter_mut().for_each(|step| *step *= share);
            }
        };
        let near = |a: Point, b: Point| {
            let [x, y] = sub(a, b).map(f32::abs);
            length([(x - card).max(0.), (y - height).max(0.)]) < Self::APART
        };
        let mut gap = Self::AROUND;
        let mut ring = places(gap);
        while (1..ring.len()).any(|i| (1..i).any(|j| near(ring[i], ring[j]))) {
            gap += 4.;
            ring = places(gap);
        }
        let mut grid = Self {
            cells: vec![],
            origin: [0.; 2],
            card,
            gap,
            height,
            zoom: 1.,
            ring,
            hub,
        };
        let [wide, high] = grid.size();
        let zoom = (switch.size as f32 / 100.)
            .min(0.94 * switch.page[0] / wide)
            .min(switch.page[1] / (HEIGHT - height + high));
        for side in [&mut grid.card, &mut grid.height, &mut grid.gap] {
            *side *= zoom;
        }
        grid.zoom = zoom;
        grid.hub = hub.map(|side| side * zoom);
        grid.ring = grid.ring.iter().map(|at| at.map(|v| v * zoom)).collect();
        let size = grid.size();
        grid.origin = [0, 1].map(|axis| (switch.page[axis] - size[axis]) / 2.);
        grid
    }

    /// Space between the card in the middle of a ring and each of the others. 0
    /// without a ring.
    pub fn reach(&self) -> f32 {
        if self.ring.is_empty() { 0. } else { self.gap }
    }

    /// From the middle of a ring to the edges of what is there.
    pub fn hub(&self) -> Point {
        self.hub
    }

    /// Of all the cards together. The first card of a ring is in its middle.
    pub fn size(&self) -> Point {
        let half = self.half();
        if !self.ring.is_empty() {
            return [0, 1].map(|axis| {
                let far = self.ring.iter().map(|at| at[axis].abs());
                2. * (half[axis] + far.fold(0., f32::max))
            });
        }
        [0, 1].map(|axis| {
            let last = self.cells.iter().map(|cell| cell[axis]).max();
            let last = last.unwrap_or(0) as f32;
            2. * half[axis] + last * (2. * half[axis] + self.gap)
        })
    }

    pub fn middle(&self, card: usize) -> Point {
        if !self.ring.is_empty() {
            let at = self.ring.get(card).copied().unwrap_or_default();
            let size = self.size();
            return [0, 1].map(|axis| self.origin[axis] + size[axis] / 2. + at[axis]);
        }
        let cell = self.cells.get(card).copied().unwrap_or_default();
        let half = self.half();
        let at = |axis: usize| {
            let step = 2. * half[axis] + self.gap;
            self.origin[axis] + cell[axis] as f32 * step + half[axis]
        };
        [at(0), at(1)]
    }

    /// Where the light leaves a card and where it comes to one. It crosses a
    /// card on its own, so that the wave fills it.
    fn stops(&self, from: usize, to: usize) -> [Point; 2] {
        let mut stops = [from, to].map(|card| self.middle(card));
        if self.cells.len() == 1 {
            let side = 0.88 * self.half()[0];
            stops[0][0] -= side;
            stops[1][0] += side;
        }
        stops
    }

    /// From the middle of a card to its edges.
    pub fn half(&self) -> Point {
        [self.card / 2., self.height / 2.]
    }

    /// Whether a point is on a card, or as close as `near`.
    fn holds(&self, card: usize, point: Point, near: f32) -> bool {
        let (middle, half) = (self.middle(card), self.half());
        (0..2).all(|axis| (point[axis] - middle[axis]).abs() < half[axis] + near)
    }
}

pub fn dot(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

pub fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

pub fn length(a: Point) -> f32 {
    a[0].hypot(a[1])
}

/// The point between two others at a share of the way.
fn mix(a: Point, b: Point, share: f32) -> Point {
    [0, 1].map(|axis| a[axis] + (b[axis] - a[axis]) * share)
}

/// One card.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Glow {
    /// From 0 for a computer at rest to 1 for the one in use.
    pub lit: f32,
    /// The burst as the light arrives, from 1 to 0.
    pub burst: f32,
    /// From 0 at rest to 1 once the light is here. It overshoots.
    pub grown: f32,
    speed: f32,
    /// Seconds since the light came.
    pub age: f32,
    /// From 0 to 1 for a card without the control, once the light is not on it.
    pub dim: f32,
    /// The light goes to it, in a ring.
    used: bool,
    /// Its wave in a ring is here.
    here: bool,
    /// The light is here.
    pub on: bool,
    /// Where the wave from the middle of a ring starts and ends on its way to
    /// this card, from 0 to 1, before `beam` eases it.
    wave: [f32; 2],
}

/// Seconds between two beats of the card in use.
pub const BEAT: f32 = 0.52;

impl Glow {
    /// The part of the way from the middle of a ring that has a wave.
    pub fn beam(&self) -> [f32; 2] {
        self.wave.map(|share| share * (2. - share))
    }

    /// Strength of a beat from 0 to 1. The first one comes with the light.
    pub fn beat(&self) -> f32 {
        let phase = (self.age / BEAT).fract();
        // Quick to rise and slow to fall, without a corner.
        let rise = (phase / 0.16).min(1.);
        let fall = ((1. - phase) / 0.84).min(1.);
        let smooth = |v: f32| v * v * (3. - 2. * v);
        smooth(rise.min(fall)) * self.grown.clamp(0., 1.)
    }

    /// Size of the card.
    pub fn scale(&self, highlight: Highlight, busy: f32) -> f32 {
        match highlight {
            Highlight::Heartbeat => 1. + 0.07 * self.grown + 0.055 * self.beat(),
            // The others make room, as far as one of them is `busy`.
            Highlight::Spotlight => {
                1. + 0.16 * self.grown - 0.1 * (busy - self.grown).clamp(0., 1.)
            }
            Highlight::Beacon => 1. + 0.06 * self.grown,
        }
    }
}

#[derive(Debug, Default)]
pub struct Flight {
    pub cards: Vec<Glow>,
    pub to: usize,
    pub head: Point,
    pub speed: Point,
    /// The direction of the trail, which has a length of 1.
    pub way: Point,
    /// Shares of the trail behind the light and ahead of it, along its way.
    pub sides: [f32; 2],
    /// Brightness of the light on its own, without the sound.
    pub energy: f32,
    /// Where the light left.
    start: Point,
    /// The ends of the wave, behind the light and ahead of it.
    tips: [Point; 2],
    /// Half the length of the wave of a light that goes nowhere.
    stay: f32,
    /// The light is on the card of its target.
    pub landed: bool,
    /// How lit the card in the middle of a ring is.
    hub: f32,
}

impl Flight {
    /// Head for another computer from wherever the light is.
    pub fn launch(&mut self, switch: &Switch, grid: &Grid, resting: bool) {
        let count = switch.computers.len();
        if switch.ring {
            return self.point(switch, grid, resting);
        }
        let [from, to] = [switch.from, switch.to].map(|i| i.min(count.saturating_sub(1)));
        // Other cards on screen are a new start too.
        let other = resting || self.cards.len() != count;
        let fresh = other || count == 1;
        if other {
            self.cards = vec![Glow::default(); count];
            if let Some(card) = self.cards.get_mut(from) {
                card.lit = 1.;
            }
        }
        let [leave, goal] = grid.stops(from, to);
        if fresh {
            self.head = leave;
            self.start = self.head;
            self.speed = [0.; 2];
            self.energy = 0.;
            let way = sub(goal, self.head);
            let long = length(way);
            self.way = if long > 0. {
                way.map(|side| side / long)
            } else {
                [1., 0.]
            };
            self.sides = [1., 0.];
        }
        let way = sub(goal, self.head);
        // A light that came to a card leaves from there, even if it still moves.
        if self.landed || dot(self.speed, way) <= 0. {
            self.start = self.head;
        }
        // Leave at full speed, but never lose the speed of a light in flight.
        let kick = way.map(|side| 0.6 * side / REACH);
        if dot(self.speed, way) < 0. || length(self.speed) < length(kick) {
            self.speed = mix(self.speed, kick, if fresh { 1. } else { 0.7 });
        }
        self.to = to;
        self.landed = false;
        self.stay = 0.8 * grid.half()[0];
        if fresh {
            self.tips = self.goals(goal);
        }
    }

    /// Send the waves of a ring to other cards.
    fn point(&mut self, switch: &Switch, grid: &Grid, resting: bool) {
        let count = switch.computers.len();
        if resting || self.cards.len() != count {
            *self = Self {
                cards: vec![Glow::default(); count],
                ..Self::default()
            };
        }
        for (i, card) in self.cards.iter_mut().enumerate() {
            // It shoots out of the middle, unless it is already on its way.
            let before = std::mem::replace(&mut card.used, switch.uses(i));
            if card.used && !before {
                card.wave = [0.; 2];
            }
        }
        self.head = grid.middle(0);
        // A neon card has nothing but its light to stand out from this one.
        self.hub = match switch.look {
            Look::Keywave => 0.75,
            Look::Glow => 0.25,
        };
        self.to = switch.to;
        self.landed = false;
    }

    /// Follow the waves from the middle of a ring.
    fn circle(&mut self, grid: &Grid, elapsed: f32) {
        let hub = grid.middle(0);
        self.landed = true;
        for (i, card) in self.cards.iter_mut().enumerate().skip(1) {
            let [start, end] = &mut card.wave;
            if card.used {
                *end = (*end + elapsed / SHOOT).min(1.);
            } else if *end > 0. {
                // The wave before it lets go of the middle and runs out.
                *end = (*end + elapsed / SHOOT).min(1.);
                *start += elapsed / SHOOT;
                if *start >= 1. {
                    card.wave = [0.; 2];
                }
            }
            let tip = mix(hub, grid.middle(i), card.beam()[1]);
            card.here = card.used && grid.holds(i, tip, 0.);
            self.landed &= card.here || !card.used;
        }
        // With waves to all the cards, the light stays in the middle.
        let goal = grid.middle(self.to);
        let way = sub(goal, hub);
        // The shaders need a direction even for a light that stays.
        self.way = match length(way) {
            long if long > 0. => way.map(|side| side / long),
            _ => [1., 0.],
        };
        self.head = mix(hub, goal, self.cards[self.to].beam()[1]);
        self.start = hub;
        self.tips = [hub, self.head];
    }

    /// How far any card stands out.
    pub fn busy(&self) -> f32 {
        let grown = self.cards.iter().map(|card| card.grown);
        grown.fold(0., f32::max).min(1.)
    }

    /// How far the light is from where it left.
    pub fn flown(&self) -> f32 {
        length(sub(self.head, self.start))
    }

    /// Points from the light to where its wave ends, behind it and ahead.
    pub fn ends(&self) -> [f32; 2] {
        [0, 1].map(|end| {
            let ahead = dot(sub(self.tips[end], self.head), self.way);
            if end == 0 { -ahead } else { ahead }.max(0.)
        })
    }

    /// The wave goes from the middle of the card that the light left to the
    /// middle of its target.
    fn goals(&self, goal: Point) -> [Point; 2] {
        let way = sub(goal, self.start);
        if length(way) > 1. {
            let back = dot(way, self.way) < 0.;
            return if back {
                [goal, self.start]
            } else {
                [self.start, goal]
            };
        }
        // A light that stays has its wave in the card.
        [-1., 1.].map(|sign| [0, 1].map(|axis| goal[axis] + sign * self.way[axis] * self.stay))
    }

    pub fn advance(&mut self, grid: &Grid, elapsed: f32) {
        let near = |rate: f32| 1. - (-elapsed / rate).exp();
        let ring = !grid.ring.is_empty();
        if ring {
            self.circle(grid, elapsed);
        } else {
            self.fly(grid, elapsed);
        }
        let (energy, rate) = if self.landed { (0., 0.38) } else { (1., 0.03) };
        self.energy += (energy - self.energy) * near(rate);
        let on: Vec<_> = (0..self.cards.len())
            .map(|i| match ring {
                true => self.cards[i].here,
                false => self.landed && i == self.to,
            })
            .collect();
        for (i, card) in self.cards.iter_mut().enumerate() {
            if on[i] && !std::mem::replace(&mut card.on, on[i]) {
                card.burst = 1.;
                card.age = 0.;
            }
            card.on = on[i];
            // The wave of a ring always leaves from the first card.
            let hub = ring && i == 0;
            // The one of a ring waits for its wave.
            let used = on[i] || (i == self.to && !ring);
            let (lit, rate) = match (used, hub) {
                (true, _) => (1., 0.06),
                (_, true) => (self.hub, 0.06),
                _ => (0., 0.16),
            };
            card.lit += (lit - card.lit) * near(rate);
            card.burst *= (-elapsed / 0.22).exp();
            // A spring that swings past its goal once, in steps short enough
            // to be steady at any frame rate.
            let goal = f32::from(u8::from(on[i]));
            let (stiff, damp) = if goal > 0. { (24., 0.5) } else { (20., 1.) };
            for _ in 0..4 {
                let step = elapsed / 4.;
                let pull = stiff * stiff * (goal - card.grown) - 2. * damp * stiff * card.speed;
                card.speed += pull * step;
                card.grown += card.speed * step;
            }
            card.age += elapsed;
            // The light wakes the cards that it passes a little.
            let over = grid.holds(i, self.head, 0.5 * grid.gap);
            let dim = match (used || hub, over) {
                (true, _) => 0.,
                (false, true) => 0.3,
                (false, false) => 1.,
            };
            card.dim += (dim - card.dim) * near(0.11);
        }
    }

    /// Move the light between two cards.
    fn fly(&mut self, grid: &Grid, elapsed: f32) {
        let [_, goal] = grid.stops(self.to, self.to);
        // A critically damped spring, solved exactly for any frame rate.
        let w = 1. / REACH;
        let fade = (-w * elapsed).exp();
        for axis in 0..2 {
            let offset = self.head[axis] - goal[axis];
            let pull = self.speed[axis] + w * offset;
            self.head[axis] = goal[axis] + (offset + pull * elapsed) * fade;
            self.speed[axis] = (self.speed[axis] - w * pull * elapsed) * fade;
        }

        let near = |rate: f32| 1. - (-elapsed / rate).exp();
        let way = sub(goal, self.start);
        let long = length(way);
        if long > 1. {
            // The trail swings to its new way by the shorter turn. If that puts
            // it ahead of the light, it changes sides.
            let back = dot(way, self.way) < 0.;
            let sign = if back { -1. } else { 1. };
            let goal = way.map(|side| sign * side / long);
            let turned = mix(self.way, goal, near(TURN));
            let long = length(turned);
            self.way = turned.map(|side| side / long);
            let sides = if back { [0., 1.] } else { [1., 0.] };
            for (side, goal) in self.sides.iter_mut().zip(sides) {
                *side += (goal - *side) * near(TURN);
            }
        }
        let goals = self.goals(goal);
        for (tip, goal) in self.tips.iter_mut().zip(goals) {
            *tip = mix(*tip, goal, near(TURN));
        }
        self.landed |= grid.holds(self.to, self.head, 0.);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn switch(count: usize, page: f32, look: Look, size: u32) -> Switch {
        Switch {
            computers: vec![Default::default(); count],
            page: [page, 0.6 * page],
            margin: 14,
            look,
            size,
            ..Switch::default()
        }
    }

    fn go(switch: &Switch, from: usize, to: usize) -> Switch {
        Switch {
            from,
            to,
            ..switch.clone()
        }
    }

    #[test]
    fn the_light_lands_on_the_target_at_any_frame_rate() {
        let row = switch(3, 2560., Look::Glow, 100);
        let grid = Grid::new(&row);
        for rate in [30., 60., 119., 240.] {
            let mut flight = Flight::default();
            flight.launch(&go(&row, 0, 2), &grid, true);
            assert_eq!(flight.head, grid.middle(0));
            for _ in 0..(0.35 * rate) as usize {
                flight.advance(&grid, 1. / rate);
            }
            assert!(length(sub(flight.head, grid.middle(2))) < grid.card / 2.);
            for _ in 0..rate as usize {
                flight.advance(&grid, 1. / rate);
            }
            assert!(length(sub(flight.head, grid.middle(2))) < 1., "{rate} Hz");
            assert!(flight.cards[2].lit > 0.99 && flight.cards[0].lit < 0.01);
            assert!(flight.cards[2].dim < 0.01 && flight.cards[0].dim > 0.99);
        }
    }

    #[test]
    fn the_card_in_use_grows_and_beats_without_a_jump() {
        let row = switch(3, 2560., Look::Keywave, 130);
        let grid = Grid::new(&row);
        for highlight in [
            Highlight::Heartbeat,
            Highlight::Spotlight,
            Highlight::Beacon,
        ] {
            let mut flight = Flight::default();
            flight.launch(&go(&row, 0, 1), &grid, true);
            let mut before = [1.; 3];
            for frame in 0..400 {
                if frame == 200 {
                    flight.launch(&go(&row, 1, 2), &grid, false);
                }
                flight.advance(&grid, 1. / 120.);
                let busy = flight.busy();
                for (card, before) in flight.cards.iter().zip(&mut before) {
                    let scale = card.scale(highlight, busy);
                    assert!((scale - *before).abs() < 0.03, "{highlight:?} {frame}");
                    assert!((0.85..1.3).contains(&scale));
                    *before = scale;
                }
            }
            assert!(before[2] > 1.04 && before[1] < 1.01, "{highlight:?}");
        }
    }

    #[test]
    fn a_larger_popup_still_fits_its_screen() {
        let row = switch(3, 2560., Look::Keywave, 130);
        let grid = Grid::new(&row);
        assert!((grid.card - 1.3 * Grid::CARD).abs() < 0.01);
        assert!((grid.middle(1)[0] - 1280.).abs() < 0.01);
        let row = switch(6, 1000., Look::Keywave, 200);
        let grid = Grid::new(&row);
        assert!(grid.origin[0] > 0. && grid.middle(5)[0] + grid.card / 2. < 1000.);
    }

    #[test]
    fn a_switch_in_flight_turns_the_light_without_moving_it() {
        let row = switch(3, 2560., Look::Glow, 100);
        let grid = Grid::new(&row);
        let mut flight = Flight::default();
        flight.launch(&go(&row, 0, 2), &grid, true);
        for _ in 0..12 {
            flight.advance(&grid, 0.01);
        }
        let (head, cards, sides) = (flight.head, flight.cards.clone(), flight.sides);
        flight.launch(&go(&row, 2, 0), &grid, false);
        assert_eq!(
            (flight.head, &flight.cards, flight.sides),
            (head, &cards, sides)
        );
        for _ in 0..150 {
            let before = flight.head;
            flight.advance(&grid, 0.01);
            assert!(length(sub(flight.head, before)) < 45.);
        }
        assert!(length(sub(flight.head, grid.middle(0))) < 1.);
        assert!(flight.sides[1] > 0.95);
    }

    #[test]
    fn many_computers_fit_a_narrow_screen() {
        let row = switch(8, 1280., Look::Keywave, 100);
        let grid = Grid::new(&row);
        assert!(grid.origin[0] > 0. && grid.middle(7)[0] + grid.card / 2. < 1280.);
        let grid = Grid::new(&switch(3, 2560., Look::Glow, 100));
        assert_eq!(grid.card, Grid::CARD);
    }

    #[test]
    fn the_cards_are_where_the_computers_are() {
        let mut row = switch(3, 2560., Look::Keywave, 100);
        // Nobody is in the columns and rows between them.
        row.cells = vec![[-1, 4], [3, 0], [3, 4]];
        let grid = Grid::new(&row);
        let [first, second, third] = [0, 1, 2].map(|i| grid.middle(i));
        assert_eq!(sub(second, first), [218., -110.]);
        assert_eq!(sub(third, second), [0., 110.]);
        assert_eq!(grid.size(), [422., 206.]);

        // Many rows fit a low screen.
        let mut column = switch(8, 1280., Look::Keywave, 200);
        column.cells = (0..8).map(|i| [0, i]).collect();
        let grid = Grid::new(&column);
        assert!(grid.size()[1] + (HEIGHT - 96.) * grid.zoom <= column.page[1] + 0.1);
    }

    #[test]
    fn the_light_takes_the_straight_way_and_its_trail_follows() {
        let mut row = switch(3, 2560., Look::Keywave, 100);
        row.cells = vec![[0, 1], [1, 0], [1, 1]];
        let grid = Grid::new(&row);
        let mut flight = Flight::default();
        flight.launch(&go(&row, 0, 1), &grid, true);
        let way = sub(grid.middle(1), grid.middle(0));
        for _ in 0..200 {
            flight.advance(&grid, 0.01);
            let [x, y] = sub(flight.head, grid.middle(0));
            assert!((x * way[1] - y * way[0]).abs() < 1., "on the diagonal");
        }
        assert!((flight.way[1] / flight.way[0] - way[1] / way[0]).abs() < 0.01);
        // The wave goes from the middle of one card to the middle of the other.
        let [behind, ahead] = flight.ends();
        assert!((behind - length(way)).abs() < 1. && ahead < 1.);

        // Straight down, the trail swings around without a jump.
        flight.launch(&go(&row, 1, 2), &grid, false);
        for _ in 0..200 {
            let before = flight.way;
            flight.advance(&grid, 0.01);
            assert!(length(sub(flight.way, before)) < 0.3);
        }
        assert!(flight.way[0].abs() < 0.01 && flight.way[1].abs() > 0.99);
        // The trail took the shorter turn, so it is ahead of the light now.
        let near = |ends: [f32; 2], goal: [f32; 2]| length(sub(ends, goal)) < 1.;
        assert!(near(flight.ends(), [0., 110.]));
        // On the way back, the wave is on the other side of the light.
        let before = flight.ends();
        flight.launch(&go(&row, 2, 1), &grid, false);
        assert_eq!(flight.ends(), before);
        for _ in 0..200 {
            flight.advance(&grid, 0.01);
        }
        assert!(near(flight.ends(), [110., 0.]));
    }

    #[test]
    fn the_next_wave_starts_at_the_card_that_the_light_left() {
        let mut row = switch(3, 2560., Look::Keywave, 100);
        row.cells = vec![[0, 1], [1, 0], [2, 1]];
        let grid = Grid::new(&row);
        let mut flight = Flight::default();
        flight.launch(&go(&row, 0, 1), &grid, true);
        for to in [2, 0, 1, 2] {
            for _ in 0..200 {
                flight.advance(&grid, 0.01);
            }
            let left = flight.to;
            flight.launch(&go(&row, left, to), &grid, false);
            assert!(length(sub(flight.start, grid.middle(left))) < 1.);
        }
    }

    #[test]
    fn a_light_that_stays_has_a_wave_in_its_card() {
        let row = switch(2, 2560., Look::Keywave, 100);
        let grid = Grid::new(&row);
        let mut flight = Flight::default();
        flight.launch(&go(&row, 0, 0), &grid, true);
        flight.advance(&grid, 0.01);
        for end in flight.ends() {
            assert!((50. ..grid.card / 2.).contains(&end));
        }
    }

    #[test]
    fn the_margin_moves_the_cards_apart() {
        let gap = |look, margin| {
            let row = switch(2, 2560., look, 100);
            Grid::new(&Switch { margin, ..row }).gap
        };
        assert_eq!(gap(Look::Keywave, 0), 0.);
        assert_eq!(gap(Look::Keywave, 28), 28.);
        assert!((gap(Look::Glow, 28) - 44.).abs() < 0.01);
    }

    #[test]
    fn the_margin_never_changes_the_cards() {
        for look in [Look::Keywave, Look::Glow] {
            for (count, page) in [(2, 2560.), (4, 1280.), (8, 1280.)] {
                let row = switch(count, page, look, 130);
                let grid = |margin| {
                    Grid::new(&Switch {
                        margin,
                        ..row.clone()
                    })
                };
                let usual = grid(28);
                for margin in [0, 14, 60, 80] {
                    let other = grid(margin);
                    assert_eq!(
                        (other.card, other.height, other.zoom),
                        (usual.card, usual.height, usual.zoom)
                    );
                    assert!(other.size()[0] <= 0.941 * page, "{count} with {margin}");
                }
            }
        }
    }

    #[test]
    fn the_wave_of_a_card_on_its_own_fills_it() {
        let mut flight = Flight::default();
        let row = switch(3, 1280., Look::Keywave, 100);
        let mut grid = Grid::new(&row);
        flight.launch(&go(&row, 0, 2), &grid, true);
        for _ in 0..5 {
            flight.advance(&grid, 0.016);
        }
        // The popup of the switch before is still on screen.
        let home = switch(1, 1280., Look::Keywave, 100);
        grid = Grid::new(&home);
        let half = grid.half()[0];
        // Again before the first one is over.
        for _ in 0..2 {
            flight.launch(&home, &grid, false);
            for _ in 0..60 {
                flight.advance(&grid, 0.016);
                let [x, y] = sub(flight.head, grid.middle(0));
                assert!(x.abs() < half && y == 0., "{x} {y}");
                let [behind, ahead] = flight.ends();
                assert!(x - behind > -half && x + ahead < half);
            }
            assert!(flight.landed && flight.sides == [1., 0.]);
            assert!(flight.ends()[0] > 1.7 * half, "from side to side");
        }
    }

    fn ring(cards: usize, page: f32, size: u32) -> Switch {
        Switch {
            ring: true,
            to: 1,
            page: [page, 0.5625 * page],
            ..switch(cards, page, Look::Keywave, size)
        }
    }

    /// Space between the edges of two cards.
    fn space(grid: &Grid, a: usize, b: usize) -> f32 {
        let [x, y] = sub(grid.middle(a), grid.middle(b)).map(f32::abs);
        length([(x - grid.card).max(0.), (y - grid.height).max(0.)])
    }

    #[test]
    fn the_cards_of_a_ring_are_as_far_from_the_middle_one_on_any_screen() {
        let grid = Grid::new(&ring(5, 2560., 100));
        let at = |i| sub(grid.middle(i), grid.middle(0)).map(f32::round);
        // A square on its tip, clockwise from the top.
        assert_eq!(
            [1, 2, 3, 4].map(at),
            [[0., -190.], [232., 0.], [0., 190.], [-232., 0.]]
        );
        for count in 2..=crate::light::MOST_CARDS {
            for (page, size) in [(2560., 130), (1280., 200), (1920., 100)] {
                for look in [Look::Keywave, Look::Glow] {
                    let row = Switch {
                        look,
                        ..ring(count, page, size)
                    };
                    let grid = Grid::new(&row);
                    let [wide, high] = grid.size();
                    assert!(wide <= 0.941 * page, "{count}");
                    assert!(high + HEIGHT * grid.zoom - grid.height <= row.page[1] + 0.1);
                    let next = |i| length(sub(grid.middle(i % (count - 1) + 1), grid.middle(i)));
                    for i in 1..count {
                        assert!((next(i) - next(1)).abs() < 0.5, "{count}: {i}");
                        let [x, y] = sub(grid.middle(i), grid.middle(0)).map(f32::abs);
                        let ([w, h], [a, b]) = (grid.half(), grid.hub());
                        let far = length([(x - w - a).max(0.), (y - h - b).max(0.)]);
                        assert!((far - grid.reach()).abs() < 0.1, "{count}: {i}");
                        for j in 1..i {
                            assert!(space(&grid, i, j) > 39.9 * grid.zoom, "{count}: {i} {j}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_waves_of_a_ring_shoot_from_its_middle_to_one_card_or_all() {
        for rate in [30., 60., 240.] {
            let row = ring(5, 2560., 130);
            let grid = Grid::new(&row);
            let mut flight = Flight::default();
            let mut old = row.clone();
            for to in [0, 1, 2, 4, 0, 4] {
                let resting = flight.cards.is_empty();
                let new = go(&row, 0, to);
                let stays = |i| !resting && old.uses(i) && new.uses(i);
                flight.launch(&new, &grid, resting);
                flight.advance(&grid, 0.);
                let mut before = [0.; 5];
                for frame in 0..(1.4 * rate) as usize {
                    flight.advance(&grid, 1. / rate);
                    assert!((length(flight.way) - 1.).abs() < 0.001);
                    for i in 1..5 {
                        let [start, end] = flight.cards[i].beam();
                        if new.uses(i) {
                            assert!(start == 0. && end >= before[i]);
                            assert!(stays(i) || end - before[i] < 0.25);
                            before[i] = end;
                        } else if !resting && old.uses(i) && frame == (0.1 * rate) as usize {
                            // It leaves in the same direction as it came.
                            assert!(start > 0.3 && end == 1.);
                        }
                    }
                }
                assert!(flight.landed);
                assert!(length(sub(flight.head, grid.middle(to))) < 1., "{to}");
                for (i, card) in flight.cards.iter().enumerate().skip(1) {
                    let on = new.uses(i);
                    assert_eq!(on, to == 0 || i == to);
                    assert_eq!((card.lit > 0.9, card.grown > 0.9), (on, on), "{to} {i}");
                    assert_eq!(card.dim < 0.1, on, "{to} {i}");
                    assert_eq!(card.beam() == [0., 1.], on);
                }
                let hub = flight.cards[0];
                assert!(hub.dim < 0.01 && hub.lit > 0.7 && hub.grown == 0.);
                old = new;
            }
        }
    }
}
