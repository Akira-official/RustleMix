//! Carries sound between two devices that run on different clocks.

use std::collections::VecDeque;
use std::f32::consts::PI;

const TAPS: usize = 32;
const PHASES: usize = 256;

/// Changes the sample rate with a windowed-sinc filter, which keeps the highs.
pub struct Resampler {
    step: f64,
    speed: f64,
    at: f64,
    recent: VecDeque<[f32; 2]>,
    /// One set of weights for each fraction of a sample.
    table: Vec<[f32; TAPS]>,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        let step = f64::from(from) / f64::from(to);
        // Going down in rate, remove what the lower rate cannot hold.
        let cut = (1.0 / step).min(1.0) as f32 * if from == to { 1.0 } else { 0.96 };
        let table = (0..=PHASES)
            .map(|p| {
                let weights: [f32; TAPS] = std::array::from_fn(|i| {
                    let x = i as f32 - (TAPS / 2 - 1) as f32 - p as f32 / PHASES as f32;
                    let sinc = if x.abs() < 1e-6 { cut } else { (PI * x * cut).sin() / (PI * x) };
                    let turn = PI * x / (TAPS / 2) as f32;
                    sinc * if x.abs() < (TAPS / 2) as f32 { 0.42 + 0.5 * turn.cos() + 0.08 * (2.0 * turn).cos() } else { 0.0 }
                });
                let sum: f32 = weights.iter().sum();
                weights.map(|w| w / sum)
            })
            .collect();
        Resampler { step, speed: 1.0, at: 1.0, recent: VecDeque::from(vec![[0.0; 2]; TAPS]), table }
    }

    /// Run slightly faster or slower than the two rates say.
    fn set_speed(&mut self, speed: f64) {
        self.speed = speed;
    }

    pub fn next(&mut self, mut pull: impl FnMut() -> [f32; 2]) -> [f32; 2] {
        while self.at >= 1.0 {
            self.recent.pop_front();
            self.recent.push_back(pull());
            self.at -= 1.0;
        }
        let place = self.at as f32 * PHASES as f32;
        let low = (place as usize).min(PHASES - 1);
        let part = place - low as f32;
        let (a, b) = (&self.table[low], &self.table[low + 1]);
        let mut out = [0.0; 2];
        for (i, frame) in self.recent.iter().enumerate() {
            let w = a[i] + (b[i] - a[i]) * part;
            out[0] += frame[0] * w;
            out[1] += frame[1] * w;
        }
        self.at += self.step * self.speed;
        out
    }
}

/// Keeps a small, steady reserve of sound, so clocks that drift apart never
/// leave gaps. It nudges the speed by at most 0.3%, which cannot be heard.
pub struct Feed {
    want: f64,
    level: f64,
    waiting: bool,
    fade: f32,
    /// Frames of silence since the sound ran out.
    silent: usize,
    rate: f64,
    pub dropouts: u32,
}

impl Feed {
    pub fn new(rate: u32) -> Self {
        Feed { want: f64::from(rate) * 0.025, level: 0.0, waiting: true, fade: 0.0, silent: usize::MAX, rate: f64::from(rate), dropouts: 0 }
    }

    pub fn fill(&mut self, queue: &mut VecDeque<[f32; 2]>, block: &mut Vec<f32>, frames: usize, resampler: &mut Resampler) {
        if self.waiting {
            if (queue.len() as f64) < self.want {
                block.resize(block.len() + frames * 2, 0.0);
                self.silent = self.silent.saturating_add(frames);
                return;
            }
            // Back almost at once means the sound was late, not stopped, so keep more in reserve.
            if (self.silent as f64) < self.rate * 0.15 {
                self.dropouts += 1;
                self.want = (self.want * 1.4).min(self.rate * 0.06);
            }
            self.silent = 0;
            (self.waiting, self.level, self.fade) = (false, queue.len() as f64, 0.0);
        }
        self.level += (queue.len() as f64 - self.level) * 0.02;
        resampler.set_speed(1.0 + ((self.level - self.want) / self.want * 0.003).clamp(-0.003, 0.003));
        for _ in 0..frames {
            let frame = resampler.next(|| {
                queue.pop_front().unwrap_or_else(|| {
                    // The source stopped. Build the reserve again before going on.
                    self.waiting = true;
                    [0.0; 2]
                })
            });
            self.fade = (self.fade + 0.004).min(1.0);
            block.extend(frame.map(|v| v * self.fade));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn level_db(s: &[f32]) -> f32 {
        10.0 * (s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32 * 2.0).log10()
    }

    #[test]
    fn highs_survive_a_rate_change() {
        for (from, to, hz) in [(44_100, 48_000, 1000.0), (44_100, 48_000, 15_000.0), (48_000, 44_100, 15_000.0), (16_000, 48_000, 6000.0)] {
            let mut r = Resampler::new(from, to);
            let mut i = 0;
            let out: Vec<f32> = (0..48_000)
                .map(|_| {
                    r.next(|| {
                        i += 1;
                        [(TAU * hz * i as f32 / from as f32).sin(); 2]
                    })[0]
                })
                .collect();
            let loss = level_db(&out[1000..]);
            assert!(loss.abs() < 0.3, "{from} to {to}: {hz} Hz changed by {loss} dB");
        }
    }

    #[test]
    fn equal_rates_change_nothing() {
        let mut r = Resampler::new(48_000, 48_000);
        let input: Vec<f32> = (0..500).map(|i| ((i * i) as f32 * 0.37).sin()).collect();
        let mut it = input.iter();
        let out: Vec<f32> = (0..500).map(|_| r.next(|| [it.next().copied().unwrap(); 2])[0]).collect();
        let late = TAPS / 2;
        assert!(out[late..].iter().zip(&input).all(|(a, b)| (a - b).abs() < 1e-5));
    }

    #[test]
    fn late_sound_grows_the_reserve_but_silence_does_not() {
        let (mut queue, mut feed, mut r) = (VecDeque::new(), Feed::new(48_000), Resampler::new(48_000, 48_000));
        let mut block = vec![];
        let mut play = |feed: &mut Feed, arrives: usize| {
            queue.extend(std::iter::repeat_n([0.5; 2], arrives));
            block.clear();
            feed.fill(&mut queue, &mut block, 480, &mut r);
        };
        (0..100).for_each(|_| play(&mut feed, 480));
        // Every so often nothing comes for 40 ms, then all of it at once.
        for _ in 0..20 {
            (0..4).for_each(|_| play(&mut feed, 0));
            play(&mut feed, 2400);
            (0..50).for_each(|_| play(&mut feed, 480));
        }
        let late = feed.dropouts;
        assert!((1..5).contains(&late), "{late} dropouts");
        // The source pauses for a second. That is not a dropout.
        (0..100).for_each(|_| play(&mut feed, 0));
        (0..100).for_each(|_| play(&mut feed, 480));
        assert_eq!(feed.dropouts, late);
    }

    #[test]
    fn drifting_clocks_leave_no_gaps() {
        // The source runs 0.1% slow, then 0.1% fast, for two minutes each.
        for drift in [0.999, 1.001] {
            let (mut queue, mut feed, mut r) = (VecDeque::new(), Feed::new(48_000), Resampler::new(48_000, 48_000));
            let (mut owed, mut started, mut most) = (0.0f64, false, 0);
            let mut block = vec![];
            for _ in 0..12_000 {
                owed += 480.0 * drift;
                for _ in 0..owed as usize {
                    queue.push_back([0.5; 2]);
                }
                owed = owed.fract();
                block.clear();
                feed.fill(&mut queue, &mut block, 480, &mut r);
                if started {
                    assert!(block.iter().all(|v| (v - 0.5).abs() < 0.01), "a gap with drift {drift}");
                }
                started |= block.iter().all(|v| (v - 0.5).abs() < 0.01);
                most = most.max(queue.len());
            }
            assert!(started && most < 48_000 * 60 / 1000, "{most} frames waiting");
        }
    }
}
