//! Noise removal and stereo space effects. Both work on stereo frames.

use std::f32::consts::PI;

const SIZE: usize = 512;
const HOP: usize = SIZE / 4;
/// Hops per slice of the noise search, about half a second at 48 kHz.
const SLICE: usize = 188;

type Complex = [f32; 2];

/// In-place radix-2 transform. The length must be a power of two.
pub fn fft(data: &mut [Complex], inverse: bool) {
    let n = data.len();
    assert!(n.is_power_of_two());
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            data.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let turn = if inverse { 2.0 } else { -2.0 } * PI / len as f32;
        for k in 0..len / 2 {
            let (sin, cos) = (turn * k as f32).sin_cos();
            for start in (k..n).step_by(len) {
                let (a, b) = (data[start], data[start + len / 2]);
                let t = [b[0] * cos - b[1] * sin, b[0] * sin + b[1] * cos];
                data[start] = [a[0] + t[0], a[1] + t[1]];
                data[start + len / 2] = [a[0] - t[0], a[1] - t[1]];
            }
        }
        len *= 2;
    }
}

/// Learns the steady background in each frequency band and turns it down.
/// Adds 512 samples of delay, about 11 ms at 48 kHz.
pub struct Denoiser {
    window: Vec<f32>,
    input: Vec<Complex>,
    work: Vec<Complex>,
    output: Vec<Complex>,
    at: usize,
    power: Vec<f32>,
    /// Slower average, so its minimum sits close to the true noise level.
    slow: Vec<f32>,
    current: Vec<f32>,
    history: [Vec<f32>; 3],
    gain: Vec<f32>,
    hops: usize,
}

impl Denoiser {
    pub fn new() -> Self {
        let bins = SIZE / 2 + 1;
        Denoiser {
            window: (0..SIZE).map(|i| (PI * i as f32 / SIZE as f32).sin()).collect(),
            input: vec![[0.0; 2]; SIZE],
            work: vec![[0.0; 2]; SIZE],
            output: vec![[0.0; 2]; SIZE],
            at: 0,
            power: vec![0.0; bins],
            slow: vec![0.0; bins],
            current: vec![f32::MAX; bins],
            history: std::array::from_fn(|_| vec![f32::MAX; bins]),
            gain: vec![1.0; bins],
            hops: 0,
        }
    }

    /// `strength` runs from 0.0 (gentle) to 1.0 (heavy).
    pub fn run(&mut self, frame: [f32; 2], strength: f32) -> [f32; 2] {
        self.input[SIZE - HOP + self.at] = frame;
        let out = self.output[self.at];
        self.at += 1;
        if self.at == HOP {
            self.at = 0;
            self.hop(strength.clamp(0.0, 1.0));
        }
        out
    }

    fn hop(&mut self, strength: f32) {
        // Left and right travel together as the two halves of one complex signal.
        for ((w, x), k) in self.work.iter_mut().zip(&self.input).zip(&self.window) {
            *w = [x[0] * k, x[1] * k];
        }
        fft(&mut self.work, false);

        self.hops += 1;
        if self.hops.is_multiple_of(SLICE) {
            self.history.rotate_left(1);
            std::mem::swap(&mut self.history[2], &mut self.current);
            self.current.fill(f32::MAX);
        }
        let floor = 10f32.powf(-(6.0 + 24.0 * strength) / 20.0);
        let over = 3.5 + 4.0 * strength;
        for k in 0..=SIZE / 2 {
            let mirror = (SIZE - k) % SIZE;
            let size = |c: Complex| c[0] * c[0] + c[1] * c[1];
            let now = size(self.work[k]) + size(self.work[mirror]);
            self.power[k] = 0.7 * self.power[k] + 0.3 * now;
            self.slow[k] = 0.85 * self.slow[k] + 0.15 * now;
            self.current[k] = self.current[k].min(self.slow[k]);
            // Speech pauses often, noise does not, so recent minimums show the noise.
            let noise = self.history.iter().fold(self.current[k], |m, h| m.min(h[k]));
            let wanted = (1.0 - over * noise / self.power[k].max(1e-12)).clamp(floor, 1.0);
            let speed = if wanted > self.gain[k] { 0.6 } else { 0.2 };
            self.gain[k] += (wanted - self.gain[k]) * speed;
            let g = self.gain[k];
            self.work[k] = self.work[k].map(|v| v * g);
            if mirror != k {
                self.work[mirror] = self.work[mirror].map(|v| v * g);
            }
        }
        fft(&mut self.work, true);

        self.output.copy_within(HOP.., 0);
        self.output[SIZE - HOP..].fill([0.0; 2]);
        // The squared windows of four overlapping blocks add up to 2.
        let scale = 0.5 / SIZE as f32;
        for ((o, w), k) in self.output.iter_mut().zip(&self.work).zip(&self.window) {
            o[0] += w[0] * k * scale;
            o[1] += w[1] * k * scale;
        }
        self.input.copy_within(HOP.., 0);
    }
}

/// Widens the stereo image and can add the ear-to-ear bleed that speakers
/// have and headphones lack, plus a few soft early reflections.
pub struct Space {
    line: Vec<[f32; 2]>,
    at: usize,
    low: [f32; 2],
    rate: f32,
}

impl Space {
    pub fn new(rate: f32) -> Self {
        Space { line: vec![[0.0; 2]; (rate * 0.05) as usize + 1], at: 0, low: [0.0; 2], rate }
    }

    pub fn run(&mut self, frame: [f32; 2], width: f32, room: f32, headphones: bool) -> [f32; 2] {
        let mid = (frame[0] + frame[1]) / 2.0;
        let side = (frame[0] - frame[1]) / 2.0 * (1.0 + width);
        let wide = [mid + side, mid - side];
        self.at = (self.at + 1) % self.line.len();
        self.line[self.at] = wide;
        let past = |ms: f32| {
            let back = (self.rate * ms / 1000.0) as usize;
            self.line[(self.at + self.line.len() - back) % self.line.len()]
        };

        let mut out = wide;
        if headphones {
            let late = past(0.28);
            let smooth = 1.0 - (-2.0 * PI * 700.0 / self.rate).exp();
            for side in 0..2 {
                self.low[side] += (late[1 - side] - self.low[side]) * smooth;
                out[side] = (out[side] + 0.35 * self.low[side]) / 1.25;
            }
        }
        let (a, b, c, d) = (past(13.0), past(17.0), past(23.0), past(31.0));
        out[0] += room * (0.28 * a[1] + 0.2 * c[0]);
        out[1] += room * (0.28 * b[0] + 0.2 * d[1]);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn noise(frames: usize, amp: f32) -> Vec<f32> {
        let mut seed = 12345u32;
        (0..frames)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * amp
            })
            .collect()
    }

    fn db(s: &[f32]) -> f32 {
        10.0 * (s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).max(1e-20).log10()
    }

    #[test]
    fn transform_round_trip() {
        let start: Vec<Complex> = noise(64, 1.0).into_iter().map(|v| [v, -v]).collect();
        let mut data = start.clone();
        fft(&mut data, false);
        fft(&mut data, true);
        assert!(data.iter().zip(&start).all(|(a, b)| (a[0] / 64.0 - b[0]).abs() < 1e-5));
    }

    #[test]
    fn steady_noise_drops_a_lot() {
        let input = noise(48_000 * 4, 0.05);
        let mut d = Denoiser::new();
        let out: Vec<f32> = input.iter().map(|&v| d.run([v, v], 0.8)[0]).collect();
        let drop = db(&input[144_000..]) - db(&out[144_000..]);
        assert!(drop > 12.0, "only {drop} dB");
    }

    #[test]
    fn speech_like_bursts_survive() {
        // 1 kHz bursts, 150 ms on and 100 ms off, over quiet noise.
        let hiss = noise(48_000 * 4, 0.01);
        let on = |i: usize| i % 12_000 < 7_200;
        let clean = |i: usize| if on(i) { 0.3 * (2.0 * PI * 1000.0 * i as f32 / RATE).sin() } else { 0.0 };
        let mut d = Denoiser::new();
        let out: Vec<f32> = hiss.iter().enumerate().map(|(i, n)| d.run([clean(i) + n; 2], 0.8)[0]).collect();
        // Middle of a late burst, allowing for the 512-sample delay.
        let start = 12_000 * 14 + 2_400;
        let want: Vec<f32> = (start..start + 3_600).map(clean).collect();
        let lost = db(&want) - db(&out[start + 512..start + 512 + 3_600]);
        assert!(lost.abs() < 1.5, "changed by {lost} dB");
    }

    #[test]
    fn headphone_mode_reaches_the_other_ear() {
        let mut s = Space::new(RATE);
        let out: Vec<[f32; 2]> =
            (0..4800).map(|i| s.run([(2.0 * PI * 200.0 * i as f32 / RATE).sin(), 0.0], 0.0, 0.0, true)).collect();
        let right = db(&out[2400..].iter().map(|f| f[1]).collect::<Vec<_>>());
        let left = db(&out[2400..].iter().map(|f| f[0]).collect::<Vec<_>>());
        assert!(right > -25.0 && right < left - 3.0, "left {left}, right {right}");
    }

    #[test]
    fn zero_space_changes_nothing() {
        let mut s = Space::new(RATE);
        let out = s.run([0.4, -0.2], 0.0, 0.0, false);
        assert!((out[0] - 0.4).abs() < 1e-6 && (out[1] + 0.2).abs() < 1e-6);
    }
}
