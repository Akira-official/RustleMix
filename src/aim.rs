//! Sensitivity maths and the dot range, a small original 2D practice mode.

use serde::{Deserialize, Serialize};

/// Degrees the view turns per mouse count at sensitivity 1.0.
pub const GAMES: [(&str, f64); 5] = [
    ("Counter-Strike 2", 0.022),
    ("Apex Legends", 0.022),
    ("VALORANT", 0.07),
    ("Overwatch 2", 0.0066),
    ("Fortnite (percent)", 0.005555),
];

/// Centimetres of mouse travel for a full turn.
pub fn cm_per_turn(yaw: f64, sens: f64, dpi: f64) -> Option<f64> {
    let per_inch = yaw * sens * dpi;
    (per_inch > 0.0 && per_inch.is_finite()).then(|| 360.0 / per_inch * 2.54)
}

/// The sensitivity in the second game that needs the same mouse travel.
pub fn convert(from_yaw: f64, sens: f64, from_dpi: f64, to_yaw: f64, to_dpi: f64) -> Option<f64> {
    let below = to_yaw * to_dpi;
    (below > 0.0 && sens > 0.0 && from_dpi > 0.0).then(|| from_yaw * sens * from_dpi / below)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Drill {
    Pop,
    Follow,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Score {
    pub drill: Drill,
    pub points: u32,
    /// Share of clicks (Pop) or time (Follow) on the dot, 0.0 to 1.0.
    pub accuracy: f32,
}

pub const ROUND_SECS: f32 = 30.0;

/// Positions are fractions of the play area, so window size does not matter.
pub struct Range {
    pub drill: Drill,
    pub dot: [f32; 2],
    pub radius: f32,
    pub left: f32,
    hits: u32,
    clicks: u32,
    on_time: f32,
    clock: f32,
    phase: [f32; 2],
    seed: u32,
}

impl Range {
    pub fn new(drill: Drill, radius: f32, seed: u32) -> Self {
        let mut r = Range {
            drill,
            dot: [0.5; 2],
            radius,
            left: ROUND_SECS,
            hits: 0,
            clicks: 0,
            on_time: 0.0,
            clock: 0.0,
            phase: [0.0; 2],
            seed: seed | 1,
        };
        r.phase = [r.random() * std::f32::consts::TAU, r.random() * std::f32::consts::TAU];
        r.place();
        r
    }

    fn random(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32
    }

    fn place(&mut self) {
        self.dot = [0.08 + 0.84 * self.random(), 0.1 + 0.8 * self.random()];
    }

    /// `on` says whether the pointer is over the dot. Returns the score when time is up.
    pub fn step(&mut self, dt: f32, on: bool, clicked: bool) -> Option<Score> {
        let dt = dt.min(self.left);
        self.left -= dt;
        self.clock += dt;
        match self.drill {
            Drill::Pop => {
                if clicked {
                    self.clicks += 1;
                    if on {
                        self.hits += 1;
                        self.place();
                    }
                }
            }
            Drill::Follow => {
                if on {
                    self.on_time += dt;
                }
                let t = self.clock;
                self.dot = [
                    0.5 + 0.27 * (t * 0.9 + self.phase[0]).sin() + 0.13 * (t * 2.1).sin(),
                    0.5 + 0.24 * (t * 1.1 + self.phase[1]).sin() + 0.12 * (t * 1.7).cos(),
                ];
            }
        }
        (self.left <= 0.0).then(|| self.score())
    }

    pub fn score(&self) -> Score {
        let (points, accuracy) = match self.drill {
            Drill::Pop => (self.hits * 10, self.hits as f32 / self.clicks.max(1) as f32),
            Drill::Follow => ((self.on_time * 20.0) as u32, self.on_time / self.clock.max(0.001)),
        };
        Score { drill: self.drill, points, accuracy }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    /// Hold still until this time.
    Wait(f64),
    /// The signal has been showing since this time.
    Go(f64),
    /// Pressed before the signal; carry on at this time.
    Early(f64),
    /// Milliseconds for the last try; carry on at this time.
    Shown(f32, f64),
}

pub const TRIES: usize = 5;

/// Average and best of one reaction test, in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReactionScore {
    pub average: f32,
    pub best: f32,
}

/// Five waits of a random length, each followed by a signal to press.
pub struct Reaction {
    pub phase: Phase,
    pub times: Vec<f32>,
    seed: u32,
}

impl Reaction {
    pub fn new(now: f64, seed: u32) -> Self {
        let mut r = Reaction { phase: Phase::Wait(0.0), times: vec![], seed: seed | 1 };
        r.phase = r.wait(now);
        r
    }

    fn wait(&mut self, now: f64) -> Phase {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        Phase::Wait(now + 1.2 + 2.6 * f64::from(self.seed) / f64::from(u32::MAX))
    }

    /// Call once per frame with the time in seconds. Returns the score at the end.
    pub fn step(&mut self, now: f64, pressed: bool) -> Option<ReactionScore> {
        match self.phase {
            Phase::Wait(_) if pressed => self.phase = Phase::Early(now + 1.2),
            Phase::Wait(until) if now >= until => self.phase = Phase::Go(now),
            Phase::Go(since) if pressed => {
                let ms = ((now - since) * 1000.0) as f32;
                self.times.push(ms);
                self.phase = Phase::Shown(ms, now + 0.9);
            }
            Phase::Early(until) if now >= until => self.phase = self.wait(now),
            Phase::Shown(_, until) if now >= until => {
                if self.times.len() == TRIES {
                    let average = self.times.iter().sum::<f32>() / TRIES as f32;
                    return Some(ReactionScore { average, best: self.times.iter().copied().fold(f32::MAX, f32::min) });
                }
                self.phase = self.wait(now);
            }
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reaction_times_are_exact_and_early_presses_do_not_count() {
        let mut r = Reaction::new(0.0, 42);
        r.step(0.5, true);
        assert!(matches!(r.phase, Phase::Early(_)) && r.times.is_empty());
        let (mut now, mut went) = (0.5, None);
        let score = loop {
            now += 0.01;
            let press = went.is_some_and(|at: f64| now >= at + 0.2);
            if let Some(s) = r.step(now, press) {
                break s;
            }
            went = if let Phase::Go(at) = r.phase { Some(at) } else { None };
            assert!(now < 60.0);
        };
        assert_eq!(r.times.len(), TRIES);
        assert!((score.average - 205.0).abs() < 7.0 && score.best <= score.average);
    }

    #[test]
    fn known_distance_and_round_trip() {
        // 360 / (0.022 * 1 * 800) inches is 51.95 cm.
        assert!((cm_per_turn(0.022, 1.0, 800.0).unwrap() - 51.95).abs() < 0.01);
        let there = convert(0.022, 1.5, 800.0, 0.07, 1600.0).unwrap();
        let before = cm_per_turn(0.022, 1.5, 800.0).unwrap();
        assert!((cm_per_turn(0.07, there, 1600.0).unwrap() - before).abs() < 1e-9);
        assert_eq!(cm_per_turn(0.022, 0.0, 800.0), None);
        assert_eq!(convert(0.022, 1.0, 800.0, 0.07, 0.0), None);
    }

    #[test]
    fn pop_counts_hits_and_misses() {
        let mut r = Range::new(Drill::Pop, 0.03, 7);
        let first = r.dot;
        r.step(0.1, true, true);
        assert_ne!(r.dot, first);
        r.step(0.1, false, true);
        assert_eq!(r.score(), Score { drill: Drill::Pop, points: 10, accuracy: 0.5 });
    }

    #[test]
    fn follow_stays_on_screen_and_ends_on_time() {
        let mut r = Range::new(Drill::Follow, 0.03, 99);
        let mut steps = 0;
        let score = loop {
            steps += 1;
            if let Some(s) = r.step(0.01, true, false) {
                break s;
            }
            assert!(r.dot.iter().all(|v| (0.0..=1.0).contains(v)));
        };
        assert!((2999..=3002).contains(&steps));
        assert!((score.accuracy - 1.0).abs() < 0.01);
    }
}
