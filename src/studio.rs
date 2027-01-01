//! Voice studio tools: speech-trained noise removal, de-esser, compressor,
//! loudness measurement and a look-ahead limiter. All work on stereo frames.

use crate::dsp::{Band, Biquad, Shape, db_to_gain};
use nnnoiseless::DenoiseState;
use std::collections::VecDeque;

const FRAME: usize = DenoiseState::FRAME_SIZE;

fn glide(rate: f32, ms: f32) -> f32 {
    1.0 - (-1000.0 / (rate * ms.max(0.01))).exp()
}

/// A small neural network (RNNoise) that keeps speech and drops the rest,
/// including sudden sounds such as key clicks. Speech is treated as mono.
/// It was trained at 48 kHz and adds 20 ms of delay there.
pub struct VoiceCleaner {
    net: Box<DenoiseState<'static>>,
    input: Vec<f32>,
    /// The frame before `input`; the network answers one frame late.
    last: Vec<f32>,
    output: Vec<f32>,
    ready: Vec<f32>,
    at: usize,
}

impl VoiceCleaner {
    pub fn new() -> Self {
        VoiceCleaner {
            net: DenoiseState::new(),
            input: vec![0.0; FRAME],
            last: vec![0.0; FRAME],
            output: vec![0.0; FRAME],
            ready: vec![0.0; FRAME],
            at: 0,
        }
    }

    /// `strength` sets how far noise may drop: 6 dB at 0.0, 46 dB at 1.0.
    pub fn run(&mut self, frame: [f32; 2], strength: f32) -> [f32; 2] {
        let out = self.ready[self.at];
        self.input[self.at] = (frame[0] + frame[1]) / 2.0 * 32_767.0;
        self.at += 1;
        if self.at == FRAME {
            self.at = 0;
            self.net.process_frame(&mut self.output, &self.input);
            let keep = db_to_gain(-6.0 - 40.0 * strength.clamp(0.0, 1.0));
            for ((r, wet), dry) in self.ready.iter_mut().zip(&self.output).zip(&self.last) {
                *r = (wet + (dry - wet) * keep) / 32_767.0;
            }
            std::mem::swap(&mut self.input, &mut self.last);
        }
        [out; 2]
    }
}

/// Turns down the top end only while "s" and "sh" sounds dominate.
pub struct DeEsser {
    low: [f32; 2],
    ear: Biquad,
    hz: f32,
    rate: f32,
    high: f32,
    full: f32,
    gain: f32,
}

impl DeEsser {
    pub fn new(rate: f32) -> Self {
        DeEsser { low: [0.0; 2], ear: Self::filter(6000.0, rate), hz: 6000.0, rate, high: 0.0, full: 0.0, gain: 1.0 }
    }

    fn filter(hz: f32, rate: f32) -> Biquad {
        Biquad::new(Band { on: true, shape: Shape::LowCut, hz, db: 0.0, q: 0.707 }, rate)
    }

    pub fn run(&mut self, frame: [f32; 2], hz: f32, most_db: f32) -> [f32; 2] {
        if hz != self.hz {
            self.hz = hz;
            self.ear = Self::filter(hz, self.rate);
        }
        // A gentle first-order split adds back to exactly the input.
        let step = 1.0 - (-std::f32::consts::TAU * hz * 0.5 / self.rate).exp();
        let high = [0, 1].map(|i| {
            self.low[i] += (frame[i] - self.low[i]) * step;
            frame[i] - self.low[i]
        });
        let level = |f: [f32; 2]| (f[0] * f[0] + f[1] * f[1]) / 2.0;
        let quick = glide(self.rate, 3.0);
        // Listen through a steep filter, act through the gentle one.
        let sharp = [self.ear.run(frame[0], 0), self.ear.run(frame[1], 1)];
        self.high += (level(sharp) - self.high) * quick;
        self.full += (level(frame) - self.full) * quick;
        // Plain speech keeps the top band 9 dB or more below the whole.
        let over = 10.0 * (self.high.max(1e-12) / self.full.max(1e-10)).log10() + 9.0;
        let wanted = db_to_gain(-(over * 0.8).clamp(0.0, most_db));
        self.gain += (wanted - self.gain) * glide(self.rate, if wanted < self.gain { 1.0 } else { 40.0 });
        [0, 1].map(|i| frame[i] - high[i] * (1.0 - self.gain))
    }
}

/// Feed-forward compressor with a 6 dB soft knee. Both sides move together.
pub struct Compressor {
    power: f32,
    reduction: f32,
}

impl Compressor {
    pub fn new() -> Self {
        Compressor { power: 0.0, reduction: 0.0 }
    }

    pub fn reduction_db(&self) -> f32 {
        self.reduction
    }

    pub fn run(&mut self, frame: [f32; 2], rate: f32, s: &Squeeze) -> [f32; 2] {
        let loudest = frame[0].abs().max(frame[1].abs());
        self.power += (loudest * loudest - self.power) * glide(rate, 5.0);
        let over = 10.0 * self.power.max(1e-12).log10() - s.threshold_db;
        let slope = 1.0 - 1.0 / s.ratio.max(1.0);
        let wanted = slope
            * if over <= -3.0 {
                0.0
            } else if over < 3.0 {
                (over + 3.0).powi(2) / 12.0
            } else {
                over
            };
        let ms = if wanted > self.reduction { s.attack_ms } else { s.release_ms };
        self.reduction += (wanted - self.reduction) * glide(rate, ms);
        frame.map(|v| v * db_to_gain(s.makeup_db - self.reduction))
    }
}

pub struct Squeeze {
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
}

/// Loudness in LUFS with the K-weighting curve of ITU-R BS.1770.
pub struct Loudness {
    weight: [Biquad; 2],
    power: f32,
    speed: f32,
}

impl Loudness {
    pub fn new(rate: f32, ms: f32) -> Self {
        Loudness { weight: Biquad::k_weighting(rate), power: 0.0, speed: glide(rate, ms) }
    }

    pub fn run(&mut self, frame: [f32; 2]) {
        let mut sum = 0.0;
        for (side, mut v) in frame.into_iter().enumerate() {
            for w in &mut self.weight {
                v = w.run(v, side);
            }
            sum += v * v;
        }
        self.power += (sum - self.power) * self.speed;
    }

    pub fn lufs(&self) -> f32 {
        -0.691 + 10.0 * self.power.max(1e-12).log10()
    }
}

/// Rides the volume towards a loudness target, holding still in pauses. One
/// runs before the compressor, so quiet and loud microphones are treated the
/// same, and one after it to land on the final target.
pub struct Leveller {
    meter: Loudness,
    speech: f32,
    gain_db: f32,
    most_db: f32,
    rate: f32,
}

impl Leveller {
    pub fn new(rate: f32, most_db: f32) -> Self {
        Leveller { meter: Loudness::new(rate, 400.0), speech: -70.0, gain_db: 0.0, most_db, rate }
    }

    /// Is someone talking? The same idea as the standard's gates: skip silence,
    /// and anything well below the recent level, so breaths are not pumped up.
    pub fn hears_speech(&self) -> bool {
        self.meter.lufs() > (self.speech - 10.0).max(-55.0)
    }

    pub fn run(&mut self, frame: [f32; 2], target: f32, learn: bool) -> [f32; 2] {
        self.meter.run(frame);
        let now = self.meter.lufs();
        self.speech += (now - self.speech) * glide(self.rate, if now > self.speech { 100.0 } else { 8000.0 });
        if learn && self.hears_speech() {
            let wanted = (target - now).clamp(-self.most_db, self.most_db);
            self.gain_db += (wanted - self.gain_db) * glide(self.rate, if wanted < self.gain_db { 500.0 } else { 1500.0 });
        }
        let gain = db_to_gain(self.gain_db);
        frame.map(|v| v * gain)
    }
}

pub const CEILING_DB: f32 = -1.0;

/// Looks 1.5 ms ahead so peaks are turned down smoothly before they arrive.
pub struct Limiter {
    waiting: VecDeque<([f32; 2], f32)>,
    lows: VecDeque<f32>,
    sum: f64,
    size: usize,
}

impl Limiter {
    pub fn new(rate: f32) -> Self {
        let size = (rate * 0.0015) as usize;
        Limiter { waiting: vec![([0.0; 2], 1.0); size].into(), lows: vec![1.0; size].into(), sum: size as f64, size }
    }

    #[cfg(test)]
    pub fn delay(&self) -> usize {
        self.size - 1
    }

    pub fn run(&mut self, frame: [f32; 2]) -> [f32; 2] {
        let ceiling = db_to_gain(CEILING_DB);
        let need = (ceiling / frame[0].abs().max(frame[1].abs()).max(1e-6)).min(1.0);
        self.waiting.pop_front();
        self.waiting.push_back((frame, need));
        // Averaging the window's lowest gain never exceeds what any peak needs.
        let low = self.waiting.iter().map(|w| w.1).fold(1.0, f32::min);
        self.sum += f64::from(low) - f64::from(self.lows.pop_front().unwrap_or(1.0));
        self.lows.push_back(low);
        let gain = (self.sum / self.size as f64) as f32;
        self.waiting[0].0.map(|v| (v * gain).clamp(-ceiling, ceiling))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::gain_to_db;
    use std::f32::consts::TAU;

    const RATE: f32 = 48_000.0;

    fn tone(hz: f32, amp: f32, secs: f32) -> impl Iterator<Item = [f32; 2]> {
        (0..(RATE * secs) as usize).map(move |i| [amp * (TAU * hz * i as f32 / RATE).sin(); 2])
    }

    fn peak_db(s: &[[f32; 2]]) -> f32 {
        gain_to_db(s.iter().fold(0.0, |m, f| m.max(f[0].abs())))
    }

    #[test]
    fn loudness_matches_the_standard() {
        // BS.1770: a 997 Hz sine at 0 dBFS in one channel reads -3.01 LKFS.
        let mut m = Loudness::new(RATE, 400.0);
        tone(997.0, 1.0, 5.0).for_each(|f| m.run([f[0], 0.0]));
        assert!((m.lufs() + 3.01).abs() < 0.15, "{}", m.lufs());
    }

    #[test]
    fn compressor_follows_its_ratio() {
        let s = Squeeze { threshold_db: -30.0, ratio: 3.0, attack_ms: 5.0, release_ms: 100.0, makeup_db: 0.0 };
        let mut c = Compressor::new();
        let level = |db: f32, c: &mut Compressor| {
            let out: Vec<_> = tone(1000.0, db_to_gain(db), 1.0).map(|f| c.run(f, RATE, &s)).collect();
            peak_db(&out[40_000..])
        };
        let (quiet, loud) = (level(-18.0, &mut c), level(-6.0, &mut c));
        // 12 dB more in should be 4 dB more out at 3:1.
        assert!((loud - quiet - 4.0).abs() < 0.3, "rose {}", loud - quiet);
    }

    #[test]
    fn de_esser_only_touches_sharp_sounds() {
        let mut d = DeEsser::new(RATE);
        let voice: Vec<_> = tone(300.0, 0.3, 0.5).map(|f| d.run(f, 6000.0, 8.0)).collect();
        assert!((peak_db(&voice[12_000..]) - gain_to_db(0.3)).abs() < 0.2);
        let ess: Vec<_> = tone(8000.0, 0.3, 0.5).map(|f| d.run(f, 6000.0, 8.0)).collect();
        let drop = gain_to_db(0.3) - peak_db(&ess[12_000..]);
        assert!(drop > 3.5, "dropped {drop} dB");
    }

    #[test]
    fn limiter_holds_the_ceiling_and_leaves_quiet_sound_alone() {
        let mut l = Limiter::new(RATE);
        let input: Vec<_> = tone(440.0, 0.5, 0.1).collect();
        let out: Vec<_> = input.iter().map(|f| l.run(*f)).collect();
        for i in 0..4000 {
            assert!((out[i + l.delay()][0] - input[i][0]).abs() < 1e-4);
        }
        let loud: Vec<_> = tone(90.0, 3.0, 0.2).map(|f| l.run(f)).collect();
        assert!(peak_db(&loud) <= CEILING_DB + 0.01);
        assert!(peak_db(&loud[4000..]) > CEILING_DB - 1.0);
    }

    #[test]
    fn leveller_reaches_the_target_and_ignores_pauses() {
        let (mut l, mut check) = (Leveller::new(RATE, 20.0), Loudness::new(RATE, 400.0));
        tone(1000.0, 0.03, 8.0).for_each(|f| {
            check.run(l.run(f, -16.0, true));
        });
        assert!((check.lufs() + 16.0).abs() < 1.0, "{}", check.lufs());
        let before = l.gain_db;
        for f in tone(1000.0, 0.0005, 10.0) {
            l.run(f, -16.0, true);
        }
        assert!((l.gain_db - before).abs() < 2.5, "gain moved to {}", l.gain_db);
    }
}
