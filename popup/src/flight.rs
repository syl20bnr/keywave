//! Where the light is, and how bright everything around it is.
use crate::protocol::{Highlight, Look, Switch};

/// Seconds for the light to come most of the way.
const REACH: f32 = 0.15;
/// Seconds for the light to turn its trail around.
const TURN: f32 = 0.07;

/// Places the cards in the middle of the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub count: usize,
    pub left: f32,
    pub card: f32,
    pub gap: f32,
    pub height: f32,
    /// How much larger than its plain size everything is.
    pub zoom: f32,
}

impl Row {
    pub const CARD: f32 = 204.;

    pub fn new(count: usize, page: f32, look: Look, size: u32) -> Self {
        let zoom = size as f32 / 100.;
        let n = count.max(1) as f32;
        let (height, gap) = match look {
            // As high as every other popup of the app.
            Look::Keywave => (96., 14.),
            Look::Glow => (124., 22.),
        };
        let wide = n * Self::CARD + (n - 1.) * gap;
        // Many computers share a narrow screen with smaller cards.
        let fit = (page * 0.94 / wide).min(zoom);
        Self {
            count,
            left: (page - wide * fit) / 2.,
            card: Self::CARD * fit,
            gap: gap * fit,
            height: height * zoom,
            zoom,
        }
    }

    pub fn middle(&self, card: usize) -> f32 {
        self.left + card as f32 * (self.card + self.gap) + self.card / 2.
    }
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
    pub head: f32,
    pub speed: f32,
    /// Shares of the trail to the left and to the right of the light.
    pub sides: [f32; 2],
    /// Brightness of the light on its own, without the sound.
    pub energy: f32,
    /// Where the light left.
    start: f32,
    /// The light is on the card of its target.
    pub landed: bool,
}

impl Flight {
    /// Head for another computer from wherever the light is.
    pub fn launch(&mut self, switch: &Switch, row: &Row, resting: bool) {
        let [from, to] = [switch.from, switch.to].map(|i| i.min(row.count.saturating_sub(1)));
        if resting || self.cards.len() != row.count {
            self.cards = vec![Glow::default(); row.count];
            if let Some(card) = self.cards.get_mut(from) {
                card.lit = 1.;
            }
            self.head = row.middle(from);
            self.start = self.head;
            self.speed = 0.;
            self.energy = 0.;
            self.sides = if to < from { [0., 1.] } else { [1., 0.] };
        }
        let way = row.middle(to) - self.head;
        if self.speed * way <= 0. {
            self.start = self.head;
        }
        // Leave at full speed, but never lose the speed of a light in flight.
        let kick = 0.6 * way / REACH;
        if self.speed * way < 0. || self.speed.abs() < kick.abs() {
            self.speed += (kick - self.speed) * if resting { 1. } else { 0.7 };
        }
        self.to = to;
        self.landed = false;
    }

    /// How far any card stands out.
    pub fn busy(&self) -> f32 {
        let grown = self.cards.iter().map(|card| card.grown);
        grown.fold(0., f32::max).min(1.)
    }

    /// How far the light is from where it left.
    pub fn flown(&self) -> f32 {
        (self.head - self.start).abs()
    }

    pub fn advance(&mut self, row: &Row, elapsed: f32) {
        let goal = row.middle(self.to);
        // A critically damped spring, solved exactly for any frame rate.
        let (w, offset) = (1. / REACH, self.head - goal);
        let pull = self.speed + w * offset;
        let fade = (-w * elapsed).exp();
        self.head = goal + (offset + pull * elapsed) * fade;
        self.speed = (self.speed - w * pull * elapsed) * fade;

        let near = |rate: f32| 1. - (-elapsed / rate).exp();
        if self.speed.abs() > 40. {
            let sides = if self.speed > 0. { [1., 0.] } else { [0., 1.] };
            for (side, goal) in self.sides.iter_mut().zip(sides) {
                *side += (goal - *side) * near(TURN);
            }
        }
        if !self.landed && (self.head - goal).abs() < 0.5 * row.card {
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
            let over = (self.head - row.middle(i)).abs() < 0.5 * (row.card + row.gap);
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
    use crate::protocol::Effect;

    fn switch(from: usize, to: usize) -> Switch {
        Switch {
            id: 1,
            computers: vec![],
            from,
            to,
            accent: [226, 37, 56],
            light: false,
            look: Look::Glow,
            size: 100,
            effect: Effect::Hop,
            highlight: Highlight::default(),
            hold_ms: 1350,
        }
    }

    #[test]
    fn the_light_lands_on_the_target_at_any_frame_rate() {
        let row = Row::new(3, 2560., Look::Glow, 100);
        for rate in [30., 60., 119., 240.] {
            let mut flight = Flight::default();
            flight.launch(&switch(0, 2), &row, true);
            assert_eq!(flight.head, row.middle(0));
            for _ in 0..(0.35 * rate) as usize {
                flight.advance(&row, 1. / rate);
            }
            assert!((flight.head - row.middle(2)).abs() < row.card / 2.);
            for _ in 0..rate as usize {
                flight.advance(&row, 1. / rate);
            }
            assert!((flight.head - row.middle(2)).abs() < 1., "{rate} Hz");
            assert!(flight.cards[2].lit > 0.99 && flight.cards[0].lit < 0.01);
            assert!(flight.cards[2].dim < 0.01 && flight.cards[0].dim > 0.99);
        }
    }

    #[test]
    fn the_card_in_use_grows_and_beats_without_a_jump() {
        let row = Row::new(3, 2560., Look::Keywave, 130);
        for highlight in [
            Highlight::Heartbeat,
            Highlight::Spotlight,
            Highlight::Beacon,
        ] {
            let mut flight = Flight::default();
            flight.launch(&switch(0, 1), &row, true);
            let mut before = [1.; 3];
            for frame in 0..400 {
                if frame == 200 {
                    flight.launch(&switch(1, 2), &row, false);
                }
                flight.advance(&row, 1. / 120.);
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
        let row = Row::new(3, 2560., Look::Keywave, 130);
        assert!((row.card - 1.3 * Row::CARD).abs() < 0.01);
        assert!((row.middle(1) - 1280.).abs() < 0.01);
        let row = Row::new(6, 1000., Look::Keywave, 200);
        assert!(row.left > 0. && row.middle(5) + row.card / 2. < 1000.);
    }

    #[test]
    fn a_switch_in_flight_turns_the_light_without_moving_it() {
        let row = Row::new(3, 2560., Look::Glow, 100);
        let mut flight = Flight::default();
        flight.launch(&switch(0, 2), &row, true);
        for _ in 0..12 {
            flight.advance(&row, 0.01);
        }
        let (head, cards, sides) = (flight.head, flight.cards.clone(), flight.sides);
        flight.launch(&switch(2, 0), &row, false);
        assert_eq!(
            (flight.head, &flight.cards, flight.sides),
            (head, &cards, sides)
        );
        for _ in 0..150 {
            let before = flight.head;
            flight.advance(&row, 0.01);
            assert!((flight.head - before).abs() < 45.);
        }
        assert!((flight.head - row.middle(0)).abs() < 1.);
        assert!(flight.sides[1] > 0.95);
    }

    #[test]
    fn many_computers_fit_a_narrow_screen() {
        let row = Row::new(8, 1280., Look::Keywave, 100);
        assert!(row.left > 0. && row.middle(7) + row.card / 2. < 1280.);
        assert_eq!(Row::new(3, 2560., Look::Glow, 100).card, Row::CARD);
    }
}
