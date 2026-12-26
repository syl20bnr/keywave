//! Where the light is, and how bright everything around it is.
use super::switch::{HEIGHT, Highlight, Look, Switch};

/// Seconds for the light to come most of the way.
const REACH: f32 = 0.15;
/// Seconds for the light to turn its trail around.
const TURN: f32 = 0.07;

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
}

impl Grid {
    pub const CARD: f32 = 204.;
    /// The margin that the size of the cards allows for.
    const USUAL: f32 = 28.;

    /// In the middle of the page.
    pub fn new(switch: &Switch) -> Self {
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
        let (height, share) = match switch.look {
            // As high as every other popup of the app.
            Look::Keywave => (96., 1.),
            Look::Glow => (124., 22. / 14.),
        };
        let mut grid = Self {
            cells,
            origin: [0.; 2],
            card: Self::CARD,
            gap: share * Self::USUAL,
            height,
            zoom: 1.,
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

    /// Of all the cards together.
    pub fn size(&self) -> Point {
        let half = self.half();
        [0, 1].map(|axis| {
            let last = self.cells.iter().map(|cell| cell[axis]).max();
            let last = last.unwrap_or(0) as f32;
            2. * half[axis] + last * (2. * half[axis] + self.gap)
        })
    }

    pub fn middle(&self, card: usize) -> Point {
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
}

/// Seconds between two beats of the card in use.
pub const BEAT: f32 = 0.52;

impl Glow {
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
}

impl Flight {
    /// Head for another computer from wherever the light is.
    pub fn launch(&mut self, switch: &Switch, grid: &Grid, resting: bool) {
        let count = switch.computers.len();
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
        if dot(self.speed, way) <= 0. {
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
        if !self.landed && grid.holds(self.to, self.head, 0.) {
            self.landed = true;
            if let Some(card) = self.cards.get_mut(self.to) {
                card.burst = 1.;
                card.age = 0.;
            }
        }
        let (energy, rate) = if self.landed { (0., 0.38) } else { (1., 0.03) };
        self.energy += (energy - self.energy) * near(rate);
        for (i, card) in self.cards.iter_mut().enumerate() {
            let (lit, rate) = if i == self.to { (1., 0.06) } else { (0., 0.16) };
            card.lit += (lit - card.lit) * near(rate);
            card.burst *= (-elapsed / 0.22).exp();
            // A spring that swings past its goal once, in steps short enough
            // to be steady at any frame rate.
            let goal = f32::from(u8::from(self.landed && i == self.to));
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
            let dim = match (i == self.to, over) {
                (true, _) => 0.,
                (false, true) => 0.3,
                (false, false) => 1.,
            };
            card.dim += (dim - card.dim) * near(0.11);
        }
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
}
