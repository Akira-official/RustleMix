//! Fits the equaliser to one voice, and remembers equaliser changes for undo.

use crate::dsp::{Band, Chain, Shape, Tone, gain_to_db};
use std::f32::consts::{FRAC_1_SQRT_2, TAU};

/// (band number, centre in Hz, usual level in dB, most change in dB).
/// Levels are rounded from published averages of normal speech by octave, with a
/// little extra at 2 and 4 kHz because that is where words are told apart.
const SPEECH: [(usize, f32, f32, f32); 7] = [
    (2, 125.0, 54.0, 3.0),
    (3, 250.0, 57.0, 6.0),
    (4, 500.0, 59.0, 6.0),
    (5, 1000.0, 53.5, 6.0),
    (6, 2000.0, 50.0, 6.0),
    (7, 4000.0, 45.5, 6.0),
    (8, 8000.0, 39.0, 4.0),
];

/// Settings that bring a recorded voice close to a clear, balanced one.
pub fn fit_voice(take: &[[f32; 2]], rate: f32, tone: &Tone) -> Result<Tone, String> {
    // Judge the voice, not the fan behind it.
    let mut sound = take.as_flattened().to_vec();
    let clean = Tone { eq_on: false, clean_on: true, clean_voice: true, clean: 0.9, ..Tone::default() };
    Chain::new(clean, rate).process(&mut sound);
    let voice: Vec<f32> = sound.as_chunks::<2>().0.iter().map(|f| (f[0] + f[1]) / 2.0).collect();
    let change = correction(&voice, rate)?;
    let mut next = tone.clone();
    next.eq_on = true;
    next.eq_amount = 1.0;
    next.eq_smart = true;
    (next.bass_db, next.voice_db, next.treble_db) = (0.0, 0.0, 0.0);
    next.bands = Tone::default().bands;
    next.bands[0] = Band { on: true, shape: Shape::LowCut, hz: 80.0, db: 0.0, q: FRAC_1_SQRT_2 };
    for ((band, ..), db) in SPEECH.into_iter().zip(change) {
        next.bands[band].db = (db * 2.0).round() / 2.0;
        next.bands[band].q = 1.0;
    }
    Ok(next)
}

fn correction(voice: &[f32], rate: f32) -> Result<[f32; 7], String> {
    let block = (rate * 0.05) as usize;
    let power = |s: &[f32]| s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32;
    let loudness: Vec<f32> = voice.chunks_exact(block).map(power).collect();
    let loudest = loudness.iter().copied().fold(0.0, f32::max);
    // Pauses say nothing about the voice, so count only blocks within 25 dB of the loudest.
    let talking: Vec<bool> = loudness.iter().map(|p| *p > loudest * 0.003).collect();
    if loudest < 1e-6 || talking.iter().filter(|t| **t).count() < 20 {
        return Err("I could not hear enough talking. Speak normally for the whole recording.".into());
    }
    let gap = SPEECH.map(|(_, hz, usual, _)| {
        // Twice, so loud low tones do not leak into the quiet high bands.
        let out = octave(&octave(voice, hz, rate), hz, rate);
        let (sum, n) = out.chunks_exact(block).zip(&talking).filter(|(_, t)| **t).fold((0.0, 0), |(s, n), (b, _)| (s + power(b), n + 1));
        usual - gain_to_db((sum / n as f32).sqrt())
    });
    // Only the balance matters, not how loud the recording is.
    let middle = gap[1..6].iter().sum::<f32>() / 5.0;
    let mut change = [0.0; 7];
    for (i, (.., most)) in SPEECH.into_iter().enumerate() {
        // Correct most of the gap, so it still sounds like the same person.
        change[i] = ((gap[i] - middle) * 0.7).clamp(-most, most);
    }
    Ok(change)
}

/// One octave around `hz`.
fn octave(input: &[f32], hz: f32, rate: f32) -> Vec<f32> {
    let w = TAU * hz / rate;
    // Q of 1.41 makes the band one octave wide.
    let a = w.sin() * FRAC_1_SQRT_2 / 2.0;
    let (b0, a1, a2) = (a / (1.0 + a), -2.0 * w.cos() / (1.0 + a), (1.0 - a) / (1.0 + a));
    let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
    (input.iter())
        .map(|&x| {
            let y = b0 * (x - x2) - a1 * y1 - a2 * y2;
            (x2, x1, y2, y1) = (x1, x, y1, y);
            y
        })
        .collect()
}

/// One-click changes: what the button says, what it does, and by how much
/// (in dB) it moves the curve at each frequency.
pub struct Fix(pub &'static str, pub &'static str, &'static [(f32, f32)]);

pub const VOICE_FIXES: [Fix; 6] = [
    Fix("Warmer", "Fuller and closer", &[(125.0, 1.5), (250.0, 2.0), (4000.0, -0.5)]),
    Fix("Clearer", "Words are easier to follow", &[(250.0, -1.0), (2000.0, 1.5), (4000.0, 2.0)]),
    Fix("Less boomy", "Removes rumble and mud", &[(125.0, -2.5), (250.0, -2.0)]),
    Fix("Less nasal", "Removes a boxy, honking sound", &[(500.0, -1.5), (1000.0, -2.5)]),
    Fix("Less harsh", "Softens sharp, tiring sound", &[(4000.0, -2.5), (8000.0, -1.5)]),
    Fix("More air", "Open and bright", &[(8000.0, 1.5), (16_000.0, 2.5)]),
];

pub const PLAY_FIXES: [Fix; 6] = [
    Fix("More bass", "Deeper low end", &[(62.5, 2.5), (125.0, 1.5)]),
    Fix("Clearer speech", "Brings voices forward", &[(250.0, -1.0), (2000.0, 2.0), (4000.0, 1.0)]),
    Fix("Louder steps", "Brings out footsteps and movement", &[(62.5, -1.5), (2000.0, 1.5), (4000.0, 2.5)]),
    Fix("Less boomy", "Tightens the low end", &[(125.0, -2.5), (250.0, -1.5)]),
    Fix("Less harsh", "Softens sharp, tiring sound", &[(4000.0, -2.5), (8000.0, -1.5)]),
    Fix("More air", "Open and bright", &[(8000.0, 1.5), (16_000.0, 2.5)]),
];

impl Fix {
    pub fn apply(&self, tone: &mut Tone) {
        tone.eq_on = true;
        for &(hz, db) in self.2 {
            let bends = |b: &&mut Band| b.shape.has_gain();
            let far = |b: &Band| (b.hz / hz).ln().abs();
            if let Some(b) = tone.bands.iter_mut().filter(bends).min_by(|a, b| far(a).total_cmp(&far(b))) {
                b.on = true;
                b.db = (b.db + db).clamp(-12.0, 12.0);
            }
        }
    }
}

/// Undo and redo for one channel.
#[derive(Default)]
pub struct History {
    now: Option<Tone>,
    past: Vec<Tone>,
    next: Vec<Tone>,
}

impl History {
    /// Call when nothing is being dragged, so one drag is one step.
    pub fn note(&mut self, tone: &Tone) {
        if self.now.as_ref() == Some(tone) {
            return;
        }
        if let Some(old) = self.now.replace(tone.clone()) {
            self.past.push(old);
            self.next.clear();
            if self.past.len() > 100 {
                self.past.remove(0);
            }
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.next.is_empty()
    }

    pub fn undo(&mut self, tone: &mut Tone) {
        if let Some(old) = self.past.pop() {
            self.next.push(std::mem::replace(tone, old));
            self.now = Some(tone.clone());
        }
    }

    pub fn redo(&mut self, tone: &mut Tone) {
        if let Some(new) = self.next.pop() {
            self.past.push(std::mem::replace(tone, new));
            self.now = Some(tone.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    /// A tone in every band at its usual level, with one band changed.
    fn voice(odd: usize, db: f32) -> Vec<f32> {
        (0..96_000)
            .map(|i| {
                (SPEECH.iter().enumerate())
                    .map(|(n, (_, hz, usual, _))| {
                        let level = usual - 80.0 + if n == odd { db } else { 0.0 };
                        10f32.powf(level / 20.0) * (TAU * hz * i as f32 / RATE).sin()
                    })
                    .sum()
            })
            .collect()
    }

    #[test]
    fn leaves_a_balanced_voice_alone_and_corrects_a_boxy_one() {
        let fine = correction(&voice(0, 0.0), RATE).unwrap();
        assert!(fine.iter().all(|d| d.abs() < 2.0), "{fine:?}");
        let boxy = correction(&voice(2, 10.0), RATE).unwrap();
        assert!(boxy[2] < fine[2] - 3.0 && boxy[4] > fine[4], "{boxy:?}");
        let dull = correction(&voice(5, -10.0), RATE).unwrap();
        assert!(dull[5] > fine[5] + 3.0, "{dull:?}");
    }

    #[test]
    fn every_fix_moves_the_curve_where_it_says() {
        for fix in VOICE_FIXES.iter().chain(&PLAY_FIXES) {
            let mut tone = Tone::default();
            fix.apply(&mut tone);
            for (hz, db) in fix.2 {
                let moved = tone.response_db(*hz, RATE);
                assert!(moved * db.signum() > 0.3, "{} moved {hz} Hz by {moved}", fix.0);
            }
            (0..20).for_each(|_| fix.apply(&mut tone));
            assert!(tone.clone().tidy() == tone);
        }
    }

    #[test]
    fn silence_is_refused() {
        assert!(correction(&vec![0.0; 96_000], RATE).is_err());
        assert!(fit_voice(&vec![[0.0; 2]; 96_000], RATE, &Tone::default()).is_err());
    }

    #[test]
    fn undo_and_redo_walk_the_same_steps() {
        let mut h = History::default();
        let mut tone = Tone::default();
        h.note(&tone);
        for db in [3.0, 6.0] {
            tone.bands[4].db = db;
            h.note(&tone);
        }
        h.undo(&mut tone);
        h.note(&tone);
        assert_eq!(tone.bands[4].db, 3.0);
        h.undo(&mut tone);
        assert!(tone == Tone::default() && !h.can_undo());
        h.redo(&mut tone);
        h.redo(&mut tone);
        assert!(tone.bands[4].db == 6.0 && !h.can_redo());
    }
}
