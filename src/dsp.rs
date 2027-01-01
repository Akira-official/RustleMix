//! Audio processing for the sound lab: parametric EQ, tone shelves, noise gate
//! and levelling. Works on interleaved stereo `f32` samples.

use crate::clean::{Denoiser, Space};
use crate::eq::Equaliser;
use crate::studio::{Compressor, DeEsser, Leveller, Limiter, Loudness, Squeeze, VoiceCleaner};
use serde::{Deserialize, Serialize};
use std::f32::consts::{FRAC_1_SQRT_2, PI};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Peak,
    LowShelf,
    HighShelf,
    LowCut,
    HighCut,
    Notch,
}

impl Shape {
    pub const ALL: [Shape; 6] = [
        Shape::Peak,
        Shape::LowShelf,
        Shape::HighShelf,
        Shape::LowCut,
        Shape::HighCut,
        Shape::Notch,
    ];

    /// Cuts and notches have no height to set.
    pub fn has_gain(self) -> bool {
        matches!(self, Shape::Peak | Shape::LowShelf | Shape::HighShelf)
    }

    pub fn label(self) -> &'static str {
        match self {
            Shape::Peak => "Bell",
            Shape::LowShelf => "Low shelf",
            Shape::HighShelf => "High shelf",
            Shape::LowCut => "Low cut",
            Shape::HighCut => "High cut",
            Shape::Notch => "Notch",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Band {
    pub on: bool,
    pub shape: Shape,
    pub hz: f32,
    pub db: f32,
    pub q: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tone {
    pub eq_on: bool,
    /// Scales every boost and cut: 0 is none, 1 as drawn, 2 is double.
    pub eq_amount: f32,
    /// Bands react to the sound instead of staying fixed.
    pub eq_smart: bool,
    /// Undo the change in loudness, so louder is not mistaken for better.
    pub eq_match: bool,
    pub bands: Vec<Band>,
    pub bass_db: f32,
    pub voice_db: f32,
    pub treble_db: f32,
    pub output_db: f32,
    pub gate_on: bool,
    pub gate_db: f32,
    pub level_on: bool,
    pub level_target_db: f32,
    pub clean_on: bool,
    pub clean: f32,
    /// Use the speech network instead of the general noise remover.
    pub clean_voice: bool,
    pub ess_on: bool,
    pub ess_hz: f32,
    pub ess_db: f32,
    pub comp_on: bool,
    pub comp_threshold_db: f32,
    pub comp_ratio: f32,
    pub comp_attack_ms: f32,
    pub comp_release_ms: f32,
    pub comp_makeup_db: f32,
    pub space_on: bool,
    pub width: f32,
    pub room: f32,
    pub headphones: bool,
}

impl Default for Tone {
    fn default() -> Self {
        // Ten octave-spaced bands from 32 Hz to 16 kHz.
        let bands = (0..10)
            .map(|i| Band {
                on: true,
                shape: Shape::Peak,
                hz: 31.25 * 2f32.powi(i),
                db: 0.0,
                q: 1.41,
            })
            .collect();
        Tone {
            eq_on: true,
            eq_amount: 1.0,
            eq_smart: false,
            eq_match: true,
            bands,
            bass_db: 0.0,
            voice_db: 0.0,
            treble_db: 0.0,
            output_db: 0.0,
            gate_on: false,
            gate_db: -50.0,
            level_on: false,
            level_target_db: -20.0,
            clean_on: false,
            clean: 0.5,
            clean_voice: false,
            ess_on: false,
            ess_hz: 6000.0,
            ess_db: 6.0,
            comp_on: false,
            comp_threshold_db: -24.0,
            comp_ratio: 3.0,
            comp_attack_ms: 8.0,
            comp_release_ms: 120.0,
            comp_makeup_db: 0.0,
            space_on: false,
            width: 0.3,
            room: 0.15,
            headphones: true,
        }
    }
}

/// Ten bands, then bass, voice and treble.
pub const SLOTS: usize = 13;

impl Tone {
    /// Every filter that is switched on and would change the sound, each in its
    /// own fixed place.
    pub fn slots(&self) -> [Option<Band>; SLOTS] {
        let extra = [
            Band { on: true, shape: Shape::LowShelf, hz: 110.0, db: self.bass_db, q: FRAC_1_SQRT_2 },
            Band { on: true, shape: Shape::Peak, hz: 2200.0, db: self.voice_db, q: 0.8 },
            Band { on: true, shape: Shape::HighShelf, hz: 7000.0, db: self.treble_db, q: FRAC_1_SQRT_2 },
        ];
        let scaled = move |mut b: Band| {
            b.db = (b.db * self.eq_amount).clamp(-24.0, 24.0);
            b
        };
        let useful = |b: &Band| self.eq_on && b.on && (b.db.abs() > 0.01 || !b.shape.has_gain());
        std::array::from_fn(|i| if i < SLOTS - 3 { self.bands.get(i) } else { extra.get(i + 3 - SLOTS) }.copied().map(scaled).filter(useful))
    }

    fn active(&self) -> impl Iterator<Item = Band> {
        self.slots().into_iter().flatten()
    }

    /// Pull every value into its safe range, for settings that came from outside.
    pub fn tidy(mut self) -> Self {
        let fit = |v: &mut f32, low: f32, high: f32| *v = if v.is_finite() { v.clamp(low, high) } else { low.max(0.0).min(high) };
        self.bands.truncate(10);
        self.bands.extend(Tone::default().bands.into_iter().skip(self.bands.len()));
        for b in &mut self.bands {
            fit(&mut b.hz, 20.0, 20_000.0);
            fit(&mut b.db, -15.0, 15.0);
            fit(&mut b.q, 0.3, 10.0);
        }
        for v in [&mut self.bass_db, &mut self.voice_db, &mut self.treble_db, &mut self.output_db] {
            fit(v, -12.0, 12.0);
        }
        fit(&mut self.eq_amount, 0.0, 2.0);
        fit(&mut self.ess_hz, 4000.0, 9000.0);
        fit(&mut self.ess_db, 0.0, 12.0);
        fit(&mut self.comp_threshold_db, -50.0, 0.0);
        fit(&mut self.comp_ratio, 1.0, 10.0);
        fit(&mut self.comp_attack_ms, 0.5, 100.0);
        fit(&mut self.comp_release_ms, 20.0, 1000.0);
        fit(&mut self.comp_makeup_db, 0.0, 18.0);
        fit(&mut self.gate_db, -80.0, -20.0);
        fit(&mut self.level_target_db, -36.0, -12.0);
        for v in [&mut self.clean, &mut self.width, &mut self.room] {
            fit(v, 0.0, 1.0);
        }
        self
    }

    /// Combined filter gain in dB at one frequency, for drawing the curve.
    pub fn response_db(&self, hz: f32, rate: f32) -> f32 {
        self.output_db + self.active().map(|b| Biquad::new(b, rate).gain_db(hz, rate)).sum::<f32>()
    }
}

pub fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn gain_to_db(gain: f32) -> f32 {
    20.0 * gain.max(1e-9).log10()
}

/// Second-order filter, using the public Audio EQ Cookbook formulas.
#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    state: [[f32; 2]; 2],
}

impl Biquad {
    pub fn new(band: Band, rate: f32) -> Self {
        let w = 2.0 * PI * band.hz.clamp(10.0, rate * 0.49) / rate;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * band.q.clamp(0.1, 20.0));
        let amp = 10f32.powf(band.db / 40.0);
        let root = 2.0 * amp.sqrt() * alpha;
        let (b, a) = match band.shape {
            Shape::Peak => (
                [1.0 + alpha * amp, -2.0 * cos, 1.0 - alpha * amp],
                [1.0 + alpha / amp, -2.0 * cos, 1.0 - alpha / amp],
            ),
            Shape::LowShelf => (
                [
                    amp * ((amp + 1.0) - (amp - 1.0) * cos + root),
                    2.0 * amp * ((amp - 1.0) - (amp + 1.0) * cos),
                    amp * ((amp + 1.0) - (amp - 1.0) * cos - root),
                ],
                [
                    (amp + 1.0) + (amp - 1.0) * cos + root,
                    -2.0 * ((amp - 1.0) + (amp + 1.0) * cos),
                    (amp + 1.0) + (amp - 1.0) * cos - root,
                ],
            ),
            Shape::HighShelf => (
                [
                    amp * ((amp + 1.0) + (amp - 1.0) * cos + root),
                    -2.0 * amp * ((amp - 1.0) + (amp + 1.0) * cos),
                    amp * ((amp + 1.0) + (amp - 1.0) * cos - root),
                ],
                [
                    (amp + 1.0) - (amp - 1.0) * cos + root,
                    2.0 * ((amp - 1.0) - (amp + 1.0) * cos),
                    (amp + 1.0) - (amp - 1.0) * cos - root,
                ],
            ),
            Shape::LowCut => (
                [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0],
                [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
            ),
            Shape::HighCut => (
                [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0],
                [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
            ),
            Shape::Notch => ([1.0, -2.0 * cos, 1.0], [1.0 + alpha, -2.0 * cos, 1.0 - alpha]),
        };
        Biquad {
            b: b.map(|v| v / a[0]),
            a: [a[1] / a[0], a[2] / a[0]],
            state: [[0.0; 2]; 2],
        }
    }

    /// Lets through only what is near `hz`.
    pub fn band_pass(hz: f32, q: f32, rate: f32) -> Self {
        let (sin, cos) = (2.0 * PI * hz.clamp(10.0, rate * 0.49) / rate).sin_cos();
        let alpha = sin / (2.0 * q.clamp(0.1, 20.0));
        let a0 = 1.0 + alpha;
        Biquad { b: [alpha / a0, 0.0, -alpha / a0], a: [-2.0 * cos / a0, (1.0 - alpha) / a0], state: [[0.0; 2]; 2] }
    }

    /// Carry on from where another filter was.
    pub fn keeping(mut self, old: &Biquad) -> Self {
        self.state = old.state;
        self
    }

    /// The two loudness filters of ITU-R BS.1770, worked out for any sample rate.
    pub fn k_weighting(rate: f32) -> [Biquad; 2] {
        let build = |hz: f64, q: f64, shelf: Option<f64>| {
            let k = (std::f64::consts::PI * hz / f64::from(rate)).tan();
            let a0 = 1.0 + k / q + k * k;
            let b = match shelf {
                Some(db) => {
                    let high = 10f64.powf(db / 20.0);
                    let mid = high.powf(0.499_666_774_154_541_6);
                    [(high + mid * k / q + k * k) / a0, 2.0 * (k * k - high) / a0, (high - mid * k / q + k * k) / a0]
                }
                None => [1.0, -2.0, 1.0],
            };
            let a = [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0];
            Biquad { b: b.map(|v| v as f32), a: a.map(|v| v as f32), state: [[0.0; 2]; 2] }
        };
        [
            build(1_681.974_450_955_533, 0.707_175_236_955_419_6, Some(3.999_843_853_973_347)),
            build(38.135_470_876_024_44, 0.500_327_037_323_877_3, None),
        ]
    }

    pub fn run(&mut self, x: f32, side: usize) -> f32 {
        let s = &mut self.state[side];
        let y = self.b[0] * x + s[0];
        s[0] = self.b[1] * x - self.a[0] * y + s[1];
        s[1] = self.b[2] * x - self.a[1] * y;
        y
    }

    fn gain_db(&self, hz: f32, rate: f32) -> f32 {
        let w = 2.0 * PI * hz / rate;
        let mag = |c0: f32, c1: f32, c2: f32| {
            let re = c0 + c1 * w.cos() + c2 * (2.0 * w).cos();
            let im = c1 * w.sin() + c2 * (2.0 * w).sin();
            (re * re + im * im).sqrt()
        };
        gain_to_db(mag(self.b[0], self.b[1], self.b[2]) / mag(1.0, self.a[0], self.a[1]))
    }
}

/// Runs a [`Tone`] over a live stream.
pub struct Chain {
    tone: Tone,
    rate: f32,
    eq: Equaliser,
    envelope: f32,
    gate: f32,
    cleaner: Denoiser,
    voice: VoiceCleaner,
    ess: DeEsser,
    comp: Compressor,
    space: Space,
    level: Leveller,
    trim: Leveller,
    limiter: Limiter,
    meter: Loudness,
}

impl Chain {
    pub fn new(tone: Tone, rate: f32) -> Self {
        let eq = Equaliser::new(&tone, rate);
        Chain {
            tone,
            rate,
            eq,
            envelope: 0.0,
            gate: 1.0,
            cleaner: Denoiser::new(),
            voice: VoiceCleaner::new(),
            ess: DeEsser::new(rate),
            comp: Compressor::new(),
            space: Space::new(rate),
            level: Leveller::new(rate, 20.0),
            trim: Leveller::new(rate, 10.0),
            limiter: Limiter::new(rate),
            meter: Loudness::new(rate, 1500.0),
        }
    }

    /// Swap settings while playing. The equaliser glides to its new curve.
    pub fn set_tone(&mut self, tone: &Tone) {
        if *tone == self.tone {
            return;
        }
        if tone.clean_on && (!self.tone.clean_on || tone.clean_voice != self.tone.clean_voice) {
            self.cleaner = Denoiser::new();
            self.voice = VoiceCleaner::new();
        }
        if tone.level_on && !self.tone.level_on {
            self.level = Leveller::new(self.rate, 20.0);
            self.trim = Leveller::new(self.rate, 10.0);
        }
        self.eq.set(tone);
        self.tone = tone.clone();
    }

    /// Loudness of the result in LUFS, and how hard the compressor is working in dB.
    pub fn meters(&self) -> (f32, f32) {
        (self.meter.lufs(), if self.tone.comp_on { self.comp.reduction_db() } else { 0.0 })
    }

    pub fn process(&mut self, samples: &mut [f32]) {
        let glide = |ms: f32| 1.0 - (-1.0 / (self.rate * ms / 1000.0)).exp();
        let (fast, slow, release) = (glide(2.0), glide(120.0), glide(60.0));
        let threshold = db_to_gain(self.tone.gate_db);
        let squeeze = Squeeze {
            threshold_db: self.tone.comp_threshold_db,
            ratio: self.tone.comp_ratio,
            attack_ms: self.tone.comp_attack_ms,
            release_ms: self.tone.comp_release_ms,
            makeup_db: self.tone.comp_makeup_db,
        };
        // The network was trained at 48 kHz; 44.1 kHz is close enough, other rates are not.
        let speech = self.tone.clean_voice && (44_000.0..=48_100.0).contains(&self.rate);
        let output = db_to_gain(self.tone.output_db);

        for frame in samples.as_chunks_mut::<2>().0 {
            if self.tone.clean_on {
                *frame = if speech { self.voice.run(*frame, self.tone.clean) } else { self.cleaner.run(*frame, self.tone.clean) };
            }
            let peak = frame[0].abs().max(frame[1].abs());
            self.envelope += (peak - self.envelope) * if peak > self.envelope { fast } else { release };
            let open = if !self.tone.gate_on || self.envelope > threshold { 1.0 } else { 0.0 };
            self.gate += (open - self.gate) * if open > self.gate { fast } else { slow };

            *frame = self.eq.run(frame.map(|v| v * self.gate));

            if self.tone.ess_on {
                *frame = self.ess.run(*frame, self.tone.ess_hz, self.tone.ess_db);
            }
            if self.tone.level_on {
                *frame = self.level.run(*frame, self.tone.level_target_db, true);
            }
            if self.tone.comp_on {
                *frame = self.comp.run(*frame, self.rate, &squeeze);
            }
            if self.tone.space_on {
                *frame = self.space.run(*frame, self.tone.width, self.tone.room, self.tone.headphones);
            }
            if self.tone.level_on {
                *frame = self.trim.run(*frame, self.tone.level_target_db, self.level.hears_speech());
            }
            *frame = self.limiter.run(frame.map(|v| v * output));
            self.meter.run(*frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn sine(hz: f32, amp: f32, frames: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| [amp * (2.0 * PI * hz * i as f32 / RATE).sin(); 2])
            .collect()
    }

    fn rms_db(s: &[f32]) -> f32 {
        gain_to_db((s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).sqrt())
    }

    #[test]
    fn default_tone_is_transparent() {
        let mut out = sine(1000.0, 0.5, 4800);
        let input = out.clone();
        Chain::new(Tone::default(), RATE).process(&mut out);
        // Identical apart from the limiter looking 71 frames ahead.
        assert!(out[142..].iter().zip(&input).all(|(a, b)| (a - b).abs() < 1e-4));
    }

    #[test]
    fn measured_boost_matches_drawn_curve() {
        let mut tone = Tone { eq_match: false, ..Tone::default() };
        tone.bands[5].db = 6.0; // 1 kHz
        let mut out = sine(1000.0, 0.1, 48_000);
        let before = rms_db(&out[48_000..]);
        Chain::new(tone.clone(), RATE).process(&mut out);
        let measured = rms_db(&out[48_000..]) - before;
        assert!((measured - 6.0).abs() < 0.1, "measured {measured}");
        assert!((measured - tone.response_db(1000.0, RATE)).abs() < 0.1);
    }

    /// The whole voice chain must not undo what the equaliser does: two tones
    /// played together must end up as far apart as the drawn curve says.
    #[test]
    fn equaliser_survives_the_voice_chain() {
        let mut tone = crate::presets::list(crate::presets::Strip::Mic).into_iter().find(|p| p.name == "Deep voice").unwrap().tone;
        // Steady tones are noise to the speech network, so leave it out here.
        tone.clean_on = false;
        let flat = Tone { eq_on: false, ..tone.clone() };
        for v in [&mut tone.bass_db, &mut tone.voice_db, &mut tone.treble_db] {
            *v = 12.0;
        }
        let part = |tone: &Tone, hz: f32| {
            let mut s: Vec<f32> = sine(250.0, 0.05, 480_000).iter().zip(sine(2200.0, 0.05, 480_000)).map(|(a, b)| a + b).collect();
            Chain::new(tone.clone(), RATE).process(&mut s);
            let tail = s[480_000..].as_chunks::<2>().0;
            let (mut a, mut b) = (0.0f64, 0.0f64);
            for (i, f) in tail.iter().enumerate() {
                let w = f64::from(2.0 * PI * hz / RATE) * i as f64;
                a += f64::from(f[0]) * w.sin();
                b += f64::from(f[0]) * w.cos();
            }
            gain_to_db((a.hypot(b) * 2.0 / tail.len() as f64) as f32)
        };
        let moved = (part(&tone, 2200.0) - part(&tone, 250.0)) - (part(&flat, 2200.0) - part(&flat, 250.0));
        let drawn = tone.response_db(2200.0, RATE) - tone.response_db(250.0, RATE);
        println!("drawn {drawn:.1} dB, heard {moved:.1} dB");
        assert!((moved - drawn).abs() < 1.5, "drawn {drawn}, heard {moved}");
    }

    #[test]
    fn strength_scales_the_curve() {
        let mut tone = Tone { eq_match: false, ..Tone::default() };
        tone.bands[5].db = 5.0;
        for (amount, want) in [(0.0, 0.0), (0.5, 2.5), (2.0, 10.0)] {
            tone.eq_amount = amount;
            assert!((tone.response_db(1000.0, RATE) - want).abs() < 0.1);
        }
    }

    #[test]
    fn loudness_filters_match_the_published_table() {
        let [shelf, cut] = Biquad::k_weighting(RATE);
        let near = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5);
        assert!(near(&shelf.b, &[1.535_124_9, -2.691_696_2, 1.198_392_8]) && near(&shelf.a, &[-1.690_659_3, 0.732_480_8]));
        assert!(near(&cut.b, &[1.0, -2.0, 1.0]) && near(&cut.a, &[-1.990_047_5, 0.990_072_3]));
    }

    #[test]
    fn cuts_reach_their_far_side() {
        let mut tone = Tone { eq_match: false, ..Tone::default() };
        tone.bands[0] = Band { on: true, shape: Shape::LowCut, hz: 200.0, db: 0.0, q: 0.707 };
        assert!(tone.response_db(20.0, RATE) < -35.0);
        assert!(tone.response_db(5000.0, RATE).abs() < 0.1);
    }

    #[test]
    fn gate_silences_quiet_and_passes_loud() {
        let tone = Tone { gate_on: true, gate_db: -40.0, ..Tone::default() };
        let mut quiet = sine(500.0, 0.002, 48_000);
        Chain::new(tone.clone(), RATE).process(&mut quiet);
        assert!(rms_db(&quiet[72_000..]) < -90.0);
        let mut loud = sine(500.0, 0.3, 48_000);
        let before = rms_db(&loud[48_000..]);
        Chain::new(tone, RATE).process(&mut loud);
        assert!((rms_db(&loud[48_000..]) - before).abs() < 0.2);
    }

    #[test]
    fn levelling_moves_towards_target() {
        let tone = Tone { level_on: true, level_target_db: -20.0, ..Tone::default() };
        let mut out = sine(500.0, 0.05, 48_000 * 8);
        let mut chain = Chain::new(tone, RATE);
        chain.process(&mut out);
        let end = chain.meters().0;
        assert!((end + 20.0).abs() < 1.0, "ended at {end}");
    }

    #[test]
    fn output_never_clips() {
        let tone = Tone { output_db: 24.0, bass_db: 12.0, ..Tone::default() };
        let mut out = sine(80.0, 1.0, 48_000);
        Chain::new(tone, RATE).process(&mut out);
        assert!(out.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
    }
}
