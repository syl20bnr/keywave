//! Spread remote pointer movement over the gaps between network bursts.
//!
//! Wi-Fi often holds packets back, then delivers several at once. Applying each
//! burst immediately makes the pointer stop and jump. A steady link needs no
//! smoothing and gets no added delay.
use std::time::{Duration, Instant};

/// Arrivals this close together already look continuous on a 120 Hz display.
const STEADY: Duration = Duration::from_millis(4);
/// Longest time a movement can take to finish. Beyond this, the lag is felt.
const MAX_SPREAD: Duration = Duration::from_millis(24);
/// A longer gap means that the hand stopped, not that the network did.
const IDLE: Duration = Duration::from_millis(100);
/// How quickly one late burst is forgotten, in seconds.
const MEMORY: f64 = 0.4;

#[derive(Debug, Default)]
pub struct Smoother {
    pending: [i64; 2],
    /// Recent worst gap between arrivals.
    spread: Duration,
    arrived: Option<Instant>,
    /// Last movement of the pointer, and when the pending one must be complete.
    window: Option<(Instant, Instant)>,
}

impl Smoother {
    pub fn push(&mut self, now: Instant, dx: i32, dy: i32) {
        if let Some(gap) = self.arrived.map(|last| now.duration_since(last))
            && gap < IDLE
        {
            let decayed = self.spread.mul_f64((-gap.as_secs_f64() / MEMORY).exp());
            self.spread = decayed.max(gap).min(MAX_SPREAD);
        }
        self.arrived = Some(now);
        self.pending[0] += i64::from(dx);
        self.pending[1] += i64::from(dy);
        // After a pause, start moving at once.
        let moved = self.window.map_or_else(
            || now.checked_sub(STEADY).unwrap_or(now),
            |(moved, _)| moved,
        );
        self.window = Some((moved, now + self.spread));
    }

    /// Whether a movement still has steps to come.
    pub fn is_moving(&self) -> bool {
        self.window.is_some()
    }

    /// The part of the pending movement that is due now.
    pub fn step(&mut self, now: Instant) -> Option<(i32, i32)> {
        let (moved, end) = self.window?;
        if self.spread <= STEADY || now >= end {
            return self.flush();
        }
        let share =
            now.duration_since(moved).as_secs_f64() / end.duration_since(moved).as_secs_f64();
        let due = self
            .pending
            .map(|units| (units as f64 * share).round() as i64);
        // Wait for a whole unit rather than losing slow movement.
        if due == [0; 2] {
            return None;
        }
        self.window = Some((now, end));
        Some(self.take(due))
    }

    /// Finish the movement, so that a click lands where the pointer was sent.
    pub fn flush(&mut self) -> Option<(i32, i32)> {
        self.window = None;
        let due = self.pending;
        (due != [0; 2]).then(|| self.take(due))
    }

    fn take(&mut self, due: [i64; 2]) -> (i32, i32) {
        let [dx, dy] = due.map(|units| units.clamp(i32::MIN.into(), i32::MAX.into()) as i32);
        self.pending[0] -= i64::from(dx);
        self.pending[1] -= i64::from(dy);
        (dx, dy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    /// Move 2 units per ms, delivered every `period` ms and polled every 3 ms.
    /// Returns every step once the first quarter of the movement has passed.
    fn play(period: u64) -> (Vec<i32>, i32, u64) {
        let start = Instant::now();
        let mut smoother = Smoother::default();
        let (mut steps, mut total, mut worst) = (vec![], 0, 0);
        for t in 0..400 {
            let now = start + ms(t);
            if t % period == 0 {
                for _ in 0..period {
                    smoother.push(now, 2, 0);
                }
            }
            if t % 3 == 0 || t % period == 0 {
                let dx = smoother.step(now).map_or(0, |(dx, _)| dx);
                total += dx;
                if t >= 100 {
                    steps.push(dx);
                    worst = worst.max((t as i32 * 2 - total).unsigned_abs().into());
                }
            }
        }
        total += smoother.flush().map_or(0, |(dx, _)| dx);
        (steps, total, worst / 2)
    }

    #[test]
    fn steady_arrivals_pass_through_without_delay() {
        let start = Instant::now();
        let mut smoother = Smoother::default();
        for t in 0..50 {
            smoother.push(start + ms(t), 3, -1);
            assert!(smoother.is_moving());
            assert_eq!(smoother.step(start + ms(t)), Some((3, -1)));
            assert!(!smoother.is_moving());
            assert_eq!(smoother.step(start + ms(t)), None);
        }
    }

    #[test]
    fn bursts_become_small_steps_without_losing_distance_or_lagging() {
        let (steps, total, lag) = play(20);
        assert_eq!(total, 2 * 400);
        // Unsmoothed, every burst is a 40-unit jump followed by a 20 ms stop.
        assert!(steps.iter().all(|&dx| dx <= 16), "{steps:?}");
        assert!(steps.iter().filter(|&&dx| dx == 0).count() * 10 < steps.len());
        assert!(lag <= 24, "{lag} ms");
    }

    #[test]
    fn a_click_completes_the_movement_and_slow_units_are_not_lost() {
        let start = Instant::now();
        let mut smoother = Smoother::default();
        smoother.push(start, 1, 0);
        smoother.step(start);
        smoother.push(start + ms(20), 100, -100);
        let (dx, dy) = smoother.step(start + ms(20)).unwrap();
        assert!(dx < 100);
        assert_eq!(smoother.flush(), Some((100 - dx, -100 - dy)));
        assert_eq!(smoother.flush(), None);
        smoother.push(start + ms(40), 0, 1);
        assert!((40..70).any(|t| smoother.step(start + ms(t)) == Some((0, 1))));
    }

    #[test]
    fn a_pause_is_not_mistaken_for_a_slow_network() {
        let start = Instant::now();
        let mut smoother = Smoother::default();
        for t in [0, 500, 1000] {
            smoother.push(start + ms(t), 5, 5);
            assert_eq!(smoother.step(start + ms(t)), Some((5, 5)));
        }
    }
}
