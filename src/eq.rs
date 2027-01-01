//! Runs the equaliser on live sound: settings glide instead of jumping, smart
//! bands react to what they hear, and the volume can be kept the same.

use crate::dsp::{Band, Biquad, SLOTS, Shape, Tone, db_to_gain};
use crate::studio::Loudness;

/// Settings move, and filters are worked out again, once per this many frames.
const STEP: u32 = 32;

struct Slot {
    want: Option<Band>,
    now: Band,
    /// How much of the filter is heard, so switching it never clicks.
    mix: f32,
    filter: Biquad,
    /// Hears only this band's part of the sound.
    ear: Biquad,
    fast: f32,
    usual: f32,
    heard: f32,
    /// The filter was last worked out by smart bands.
    bent: bool,
}

pub struct Equaliser {
    rate: f32,
    slots: [Slot; SLOTS],
    smart: bool,
    matched: bool,
    before: Loudness,
    after: Loudness,
    gain_db: f32,
    gain: f32,
    tick: u32,
}

impl Equaliser {
    pub fn new(tone: &Tone, rate: f32) -> Self {
        let slots = tone.slots().map(|want| {
            let now = want.unwrap_or(Band { on: true, shape: Shape::Peak, hz: 1000.0, db: 0.0, q: 1.0 });
            Slot {
                want,
                now,
                mix: if want.is_some() { 1.0 } else { 0.0 },
                filter: Biquad::new(now, rate),
                ear: Biquad::band_pass(now.hz, now.q, rate),
                fast: 0.0,
                usual: 0.0,
                heard: 0.0,
                bent: false,
            }
        });
        Equaliser {
            rate,
            slots,
            smart: tone.eq_smart,
            matched: tone.eq_match,
            before: Loudness::new(rate, 1000.0),
            after: Loudness::new(rate, 1000.0),
            gain_db: 0.0,
            gain: 1.0,
            tick: 0,
        }
    }

    pub fn set(&mut self, tone: &Tone) {
        for (slot, want) in self.slots.iter_mut().zip(tone.slots()) {
            slot.want = want;
        }
        (self.smart, self.matched) = (tone.eq_smart, tone.eq_match);
    }

    pub fn run(&mut self, frame: [f32; 2]) -> [f32; 2] {
        if self.tick == 0 {
            self.step();
        }
        self.tick = (self.tick + 1) % STEP;
        let fast = 1.0 / (self.rate * 0.015);
        let mut out = frame;
        for s in self.slots.iter_mut().filter(|s| s.mix > 0.0) {
            if self.smart {
                let power: f32 = (0..2).map(|side| s.ear.run(frame[side], side).powi(2)).sum();
                s.fast += (power - s.fast) * fast;
                if s.fast > 1e-8 {
                    // A plain average at first, then the last few seconds.
                    s.heard = (s.heard + 1.0).min(self.rate * 3.0);
                    s.usual += (power - s.usual) / s.heard;
                }
            }
            for (side, v) in out.iter_mut().enumerate() {
                *v += (s.filter.run(*v, side) - *v) * s.mix;
            }
        }
        self.before.run(frame);
        self.after.run(out);
        self.gain += (db_to_gain_fast(self.gain_db) - self.gain) * 0.002;
        out.map(|v| v * self.gain)
    }

    fn step(&mut self) {
        let part = |ms: f32| 1.0 - (-(STEP as f32) / (self.rate * ms / 1000.0)).exp();
        let (glide, slow) = (part(25.0), part(300.0));
        for s in &mut self.slots {
            let same = s.want.is_some_and(|w| w.shape == s.now.shape);
            if s.mix == 0.0 {
                let Some(w) = s.want else { continue };
                s.now = w;
                (s.fast, s.usual, s.heard) = (0.0, 0.0, 0.0);
                s.filter = Biquad::new(w, self.rate);
                s.ear = Biquad::band_pass(w.hz, w.q, self.rate);
                s.mix = glide;
                continue;
            }
            let full = if same { 1.0 } else { 0.0 };
            s.mix += (full - s.mix) * glide;
            if (full - s.mix).abs() < 0.001 {
                s.mix = full;
            }
            let mut moved = false;
            if let Some(w) = s.want.filter(|w| same && *w != s.now) {
                moved = true;
                let near = (w.hz / s.now.hz).ln().abs() < 0.001 && (w.q / s.now.q).ln().abs() < 0.001 && (w.db - s.now.db).abs() < 0.01;
                if near {
                    s.now = w;
                } else {
                    s.now.hz *= (w.hz / s.now.hz).powf(glide);
                    s.now.q *= (w.q / s.now.q).powf(glide);
                    s.now.db += (w.db - s.now.db) * glide;
                }
                s.ear = Biquad::band_pass(s.now.hz, s.now.q, self.rate).keeping(&s.ear);
            }
            if moved || self.smart {
                let bend = if self.smart { s.bend() } else { 1.0 };
                s.filter = Biquad::new(Band { db: s.now.db * bend, ..s.now }, self.rate).keeping(&s.filter);
                s.bent = self.smart;
            } else if s.bent {
                s.filter = Biquad::new(s.now, self.rate).keeping(&s.filter);
                (s.bent, s.fast, s.usual, s.heard) = (false, 0.0, 0.0, 0.0);
            }
        }
        let busy = self.matched && self.slots.iter().any(|s| s.mix > 0.0);
        if !busy {
            self.gain_db += (0.0 - self.gain_db) * slow;
        } else if self.before.lufs() > -55.0 {
            self.gain_db += ((self.before.lufs() - self.after.lufs()).clamp(-15.0, 15.0) - self.gain_db) * slow;
        }
    }
}

fn db_to_gain_fast(db: f32) -> f32 {
    if db == 0.0 { 1.0 } else { db_to_gain(db) }
}

impl Slot {
    /// A boost eases off where the sound is already strong, and a cut works
    /// harder there. Steady sound gets exactly the curve as drawn.
    fn bend(&self) -> f32 {
        if self.heard < 1.0 || self.fast < 1e-8 {
            return 1.0;
        }
        let over = 10.0 * (self.fast / self.usual.max(1e-12)).log10();
        if self.now.db > 0.0 { (1.0 - over * 0.06).clamp(0.4, 1.0) } else { (1.0 + over * 0.05).clamp(0.7, 1.5) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::gain_to_db;
    use std::f32::consts::TAU;

    const RATE: f32 = 48_000.0;

    fn tone() -> Tone {
        Tone { eq_match: false, ..Tone::default() }
    }

    fn sine(hz: f32, amp: f32, i: usize) -> [f32; 2] {
        [amp * (TAU * hz * i as f32 / RATE).sin(); 2]
    }

    fn rms_db(s: &[f32]) -> f32 {
        gain_to_db((s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).sqrt())
    }

    #[test]
    fn big_changes_do_not_click() {
        let mut t = tone();
        let mut eq = Equaliser::new(&t, RATE);
        let mut out = vec![];
        for i in 0..96_000 {
            match i {
                20_000 => t.bands[3].db = 12.0,
                40_000 => t.bands[3].db = 0.0,
                50_000 => t.bands[3] = Band { on: true, shape: Shape::LowCut, hz: 2000.0, db: 0.0, q: 0.7 },
                70_000 => t.bands[3].on = false,
                _ => {}
            }
            eq.set(&t);
            out.push(eq.run(sine(250.0, 0.1, i))[0]);
        }
        // The steepest a clean 250 Hz wave can be when boosted by 12 dB.
        let steepest = 0.1 * 4.0 * TAU * 250.0 / RATE;
        let worst = out.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(worst < steepest * 1.1, "step of {worst}, clean is {steepest}");
        assert!((rms_db(&out[90_000..]) - rms_db(&out[..9_600])).abs() < 0.1);
    }

    #[test]
    fn smart_bands_follow_the_curve_but_tame_bursts() {
        let run = |smart: bool| {
            let mut t = Tone { eq_smart: smart, ..tone() };
            t.bands[6].db = 8.0;
            let mut eq = Equaliser::new(&t, RATE);
            let out: Vec<f32> = (0..192_000).map(|i| eq.run(sine(2000.0, if i < 168_000 { 0.02 } else { 0.1 }, i))[0]).collect();
            (rms_db(&out[144_000..168_000]), rms_db(&out[172_800..177_600]))
        };
        let ((steady, burst), (smart_steady, smart_burst)) = (run(false), run(true));
        assert!((steady - smart_steady).abs() < 0.3, "steady {steady} against {smart_steady}");
        assert!(smart_burst < burst - 2.0, "burst {burst} against {smart_burst}");
    }

    #[test]
    fn even_volume_cancels_the_loudness_of_a_boost() {
        let mut t = Tone { eq_match: true, ..tone() };
        (t.bands[4].db, t.bands[5].db, t.bands[6].db) = (9.0, 9.0, 9.0);
        let mut eq = Equaliser::new(&t, RATE);
        let (mut a, mut b) = (Loudness::new(RATE, 400.0), Loudness::new(RATE, 400.0));
        for i in 0..288_000 {
            let frame = [0, 1].map(|s| sine(1000.0, 0.03, i)[s] + sine(120.0, 0.03, i)[s]);
            a.run(frame);
            b.run(eq.run(frame));
        }
        assert!((a.lufs() - b.lufs()).abs() < 0.5, "{} became {}", a.lufs(), b.lufs());
    }
}
