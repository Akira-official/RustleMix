//! RustleMix's own starting points, written and measured for this app. They
//! follow common mixing practice: footstep detail sits near 3 kHz, rumble below
//! 100 Hz hides speech and steps, mud lives around 250-400 Hz, and sharp "s"
//! sounds around 5-8 kHz. Voice presets run low cut, noise removal, de-esser,
//! loudness and compressor. Podcast ones aim at -16 LUFS with a -1 dB ceiling.

use crate::dsp::{Band, Shape, Tone};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Strip {
    Play,
    Talk,
    Mic,
}

impl Strip {
    pub const ALL: [Strip; 3] = [Strip::Play, Strip::Talk, Strip::Mic];

    pub fn label(self) -> &'static str {
        match self {
            Strip::Play => "Play",
            Strip::Talk => "Talk",
            Strip::Mic => "Mic",
        }
    }
}

pub struct Preset {
    pub name: &'static str,
    pub about: &'static str,
    pub tone: Tone,
}

/// Gains for the ten octave bands, 31 Hz to 16 kHz.
fn make(name: &'static str, about: &'static str, gains: [f32; 10], extra: impl FnOnce(&mut Tone)) -> Preset {
    let mut tone = Tone::default();
    for (band, db) in tone.bands.iter_mut().zip(gains) {
        band.db = db;
    }
    extra(&mut tone);
    // Pull the output down by most of the largest boost, so louder never means clipped.
    let peak = (0..=60).map(|i| tone.response_db(20.0 * 10f32.powf(i as f32 / 20.0), 48_000.0)).fold(0.0, f32::max);
    // Levelled presets already land on their own loudness target.
    if !tone.level_on {
        tone.output_db -= (peak * 0.7 * 10.0).round() / 10.0;
    }
    Preset { name, about, tone }
}

fn low_cut(t: &mut Tone, hz: f32) {
    t.bands[0].shape = Shape::LowCut;
    t.bands[0].hz = hz;
    t.bands[0].q = 0.7;
}

fn space(t: &mut Tone, width: f32, room: f32) {
    t.space_on = true;
    t.width = width;
    t.room = room;
}

fn level(t: &mut Tone, target: f32) {
    t.level_on = true;
    t.level_target_db = target;
}

fn clean(t: &mut Tone, strength: f32) {
    t.clean_on = true;
    t.clean = strength;
}

/// Noise removal that knows speech, for voices only.
fn clean_voice(t: &mut Tone, strength: f32) {
    clean(t, strength);
    t.clean_voice = true;
}

fn de_ess(t: &mut Tone, hz: f32, most_db: f32) {
    t.ess_on = true;
    t.ess_hz = hz;
    t.ess_db = most_db;
}

fn squeeze(t: &mut Tone, threshold: f32, ratio: f32, attack: f32, release: f32) {
    t.comp_on = true;
    t.comp_threshold_db = threshold;
    t.comp_ratio = ratio;
    t.comp_attack_ms = attack;
    t.comp_release_ms = release;
}

pub fn list(strip: Strip) -> Vec<Preset> {
    let mut all = built_in(strip);
    if strip == Strip::Mic {
        // Voices change all the time, so their curves should follow.
        all.iter_mut().filter(|p| p.name != "Flat").for_each(|p| p.tone.eq_smart = true);
    }
    all
}

fn built_in(strip: Strip) -> Vec<Preset> {
    match strip {
        Strip::Play => vec![
            make("Flat", "No change to the sound", [0.0; 10], |_| {}),
            make("Step finder", "Footsteps and reloads first", [-8.0, -6.0, -3.5, -1.0, 0.0, 0.5, 2.0, 5.0, 1.5, 0.0], |t| {
                low_cut(t, 45.0);
                // Aim the main lift at footstep detail instead of the harsher 4 kHz.
                t.bands[7].hz = 3000.0;
                squeeze(t, -18.0, 2.0, 10.0, 150.0);
            }),
            make("Tactical shooter", "Clear steps without thin gunfire", [-4.0, -3.0, -1.5, -0.5, 0.0, 0.5, 1.5, 4.0, 1.0, 0.5], |t| t.bands[7].hz = 3000.0),
            make("Battle royale", "Distance cues and a wider field", [-3.0, -2.0, -1.0, -1.0, 0.0, 1.0, 2.5, 3.5, 2.5, 1.0], |t| space(t, 0.3, 0.0)),
            make("Hero brawl", "Ability cues over a busy fight", [-2.0, -1.0, 0.0, -1.5, -1.0, 1.5, 2.5, 2.0, 1.0, 1.0], |_| {}),
            make("Big battles", "Heavy hits, evened-out loudness", [2.0, 3.0, 2.0, 0.0, -1.0, 0.0, 1.0, 2.0, 1.0, 1.0], |t| level(t, -18.0)),
            make("Open world", "Wide, warm and roomy", [2.0, 2.5, 1.0, -1.0, -1.0, 0.0, 0.5, 1.5, 2.0, 2.5], |t| space(t, 0.4, 0.25)),
            make("Dark corridors", "Creaks and whispers for horror", [1.5, 1.0, 0.0, -1.0, 0.0, 0.5, 1.5, 2.5, 3.0, 2.0], |t| space(t, 0.35, 0.4)),
            make("Engines", "Low growl with tyre detail", [2.5, 3.5, 2.5, 0.0, -1.5, 0.0, 1.0, 2.0, 1.0, 0.0], |_| {}),
            make("Match day", "Commentary above the crowd", [-2.0, -1.0, 0.0, -1.0, 0.5, 2.0, 2.5, 1.0, 0.0, 0.0], |_| {}),
            make("Pixel classics", "Softens sharp chip sounds", [0.0, 1.0, 2.0, 1.0, 0.0, 0.0, -1.0, -2.5, -3.5, -4.0], |_| {}),
            make("Music", "Gentle lift at both ends", [2.5, 2.0, 1.0, -0.5, -1.0, 0.0, 0.5, 1.0, 2.0, 2.5], |_| {}),
            make("Bass party", "Big low end that stays tidy", [5.0, 5.5, 3.0, -1.0, -1.5, 0.0, 0.0, 1.0, 1.5, 1.5], |_| {}),
            make("Movie night", "Dialogue forward, explosions tamed", [0.0, 1.0, 0.0, -1.0, 0.5, 2.0, 2.5, 1.0, 0.5, 0.5], |t| {
                level(t, -20.0);
                squeeze(t, -22.0, 2.0, 20.0, 300.0);
                space(t, 0.25, 0.15);
            }),
            make("Late and quiet", "Less thump through the wall", [-9.0, -7.0, -4.0, -1.0, 0.5, 1.5, 2.0, 1.0, 0.0, 0.0], |t| {
                level(t, -24.0);
                squeeze(t, -30.0, 3.0, 10.0, 250.0);
            }),
            make("Podcasts and audiobooks", "Every voice close and even", [-6.0, -4.0, -0.5, -1.5, 0.0, 1.0, 2.0, 1.5, 0.0, -0.5], |t| {
                low_cut(t, 70.0);
                de_ess(t, 6500.0, 5.0);
                level(t, -16.0);
                squeeze(t, -20.0, 2.0, 15.0, 200.0);
            }),
            make("Rock", "Guitars up front, tight drums", [1.5, 2.5, 1.0, -1.5, -1.0, 0.5, 2.0, 1.5, 1.0, 1.5], |_| {}),
            make("Electronic", "Deep sub and crisp top", [4.0, 3.5, 1.0, -1.5, -1.0, 0.0, 0.5, 1.5, 2.5, 2.5], |_| {}),
            make("Hip-hop", "Weighty bass, clear vocals", [3.5, 4.0, 1.5, -1.5, -0.5, 0.5, 1.5, 1.5, 1.0, 1.0], |_| {}),
            make("Acoustic", "Natural strings and breath", [0.0, 1.0, 1.0, 0.0, -0.5, 0.0, 1.0, 1.5, 1.5, 2.0], |_| {}),
            make("Orchestra", "Open, airy and unforced", [1.0, 1.0, 0.0, 0.0, -0.5, 0.0, 0.0, 0.5, 1.5, 2.0], |t| space(t, 0.15, 0.1)),
            make("Small speakers", "Skips bass they cannot play", [0.0, -4.0, 2.0, 3.0, 1.0, 0.0, 0.5, 1.0, 0.5, 1.0], |t| {
                low_cut(t, 90.0);
                space(t, 0.4, 0.0);
                t.headphones = false;
            }),
            make("Gentle ears", "Less glare for long sessions", [0.5, 0.5, 0.5, 0.0, 0.0, -0.5, -2.0, -3.5, -3.0, -2.0], |_| {}),
        ],
        Strip::Talk => vec![
            make("Flat", "No change to the sound", [0.0; 10], |_| {}),
            make("Clear voices", "Everyday calls, easier to follow", [-9.0, -6.0, -2.0, -1.5, 0.0, 1.0, 3.0, 2.5, 0.5, -1.0], |t| low_cut(t, 90.0)),
            make("Even squad", "Quiet and loud friends match", [-6.0, -4.0, -1.0, -1.0, 0.0, 1.0, 2.0, 1.5, 0.0, -1.0], |t| level(t, -18.0)),
            make("Noisy friend", "Cuts fans, hiss and room noise", [-12.0, -8.0, -3.0, -1.0, 0.0, 1.0, 2.5, 1.5, -1.0, -4.0], |t| {
                low_cut(t, 100.0);
                clean_voice(t, 0.75);
            }),
            make("Harsh mic fix", "Takes the edge off sharp mics", [-4.0, -2.0, 0.0, 1.5, 1.0, 0.0, -1.0, -3.0, -3.0, -2.5], |t| de_ess(t, 5500.0, 8.0)),
            make("Muffled mic fix", "Opens up dull voices", [-8.0, -5.0, -3.0, -4.0, -1.5, 1.0, 3.5, 4.5, 3.0, 1.0], |_| {}),
            make("Over the action", "Speech that cuts through a game", [-12.0, -9.0, -5.0, -3.0, 0.0, 2.5, 4.5, 3.0, 0.0, -2.0], |t| {
                low_cut(t, 140.0);
                level(t, -16.0);
                squeeze(t, -22.0, 3.0, 5.0, 120.0);
            }),
            make("Warm chat", "Relaxed and full", [-2.0, 0.0, 1.5, 2.0, 0.5, 0.0, 0.5, 0.0, -1.5, -2.0], |_| {}),
        ],
        Strip::Mic => vec![
            make("Flat", "No change to the sound", [0.0; 10], |_| {}),
            make("Clear speech", "A safe first choice", [0.0, -3.0, -1.0, -2.0, -0.5, 0.5, 2.0, 2.5, 1.0, 0.0], |t| {
                low_cut(t, 80.0);
                clean_voice(t, 0.75);
                de_ess(t, 6000.0, 5.0);
                level(t, -18.0);
                squeeze(t, -20.0, 2.0, 10.0, 150.0);
            }),
            make("Podcast studio", "Close, full and even at -16 LUFS", [0.0, 0.5, 2.0, -2.5, -1.5, 0.0, 1.5, 2.5, 1.5, 1.0], |t| {
                low_cut(t, 80.0);
                t.bands[3].hz = 300.0;
                clean_voice(t, 0.85);
                de_ess(t, 6000.0, 6.0);
                level(t, -16.0);
                squeeze(t, -22.0, 3.0, 10.0, 120.0);
            }),
            make("Podcast interview", "Relaxed and natural for long talks", [0.0, 0.0, 1.5, -1.5, -1.0, 0.0, 1.0, 1.5, 0.5, 0.5], |t| {
                low_cut(t, 80.0);
                t.bands[3].hz = 320.0;
                clean_voice(t, 0.75);
                de_ess(t, 6500.0, 5.0);
                level(t, -16.0);
                squeeze(t, -20.0, 2.0, 20.0, 200.0);
            }),
            make("Newsroom", "Neutral, crisp and steady", [0.0, -1.0, 0.5, -2.0, -1.0, 0.5, 2.0, 2.5, 1.0, 0.5], |t| {
                low_cut(t, 90.0);
                clean_voice(t, 0.85);
                de_ess(t, 6000.0, 6.0);
                level(t, -16.0);
                squeeze(t, -23.0, 4.0, 5.0, 100.0);
            }),
            make("Radio host", "Big, warm and tightly controlled", [0.0, 2.0, 3.0, -2.5, -1.5, 0.0, 2.0, 3.0, 1.5, 1.5], |t| {
                low_cut(t, 65.0);
                t.bands[3].hz = 320.0;
                clean_voice(t, 0.85);
                de_ess(t, 6000.0, 8.0);
                level(t, -16.0);
                squeeze(t, -26.0, 4.0, 4.0, 90.0);
            }),
            make("Audiobook", "Gentle dynamics, very low noise", [0.0, -0.5, 1.0, -1.5, -0.5, 0.0, 1.0, 1.5, 0.5, 0.0], |t| {
                low_cut(t, 80.0);
                clean_voice(t, 0.8);
                de_ess(t, 6500.0, 5.0);
                level(t, -20.0);
                squeeze(t, -24.0, 2.0, 20.0, 250.0);
            }),
            make("Trailer voice", "Deep and dramatic", [0.0, 3.0, 3.5, -1.0, -2.0, 0.0, 1.5, 3.0, 1.0, 0.5], |t| {
                low_cut(t, 50.0);
                clean_voice(t, 0.85);
                de_ess(t, 6000.0, 7.0);
                level(t, -16.0);
                squeeze(t, -26.0, 5.0, 8.0, 150.0);
            }),
            make("Singing", "Keeps tone and air, light control", [0.0, -0.5, 0.5, -1.5, -0.5, 0.0, 1.0, 2.0, 1.5, 2.5], |t| {
                low_cut(t, 90.0);
                clean(t, 0.15);
                level(t, -18.0);
                de_ess(t, 7000.0, 5.0);
                squeeze(t, -20.0, 2.5, 15.0, 180.0);
            }),
            make("Soft and close", "For quiet, intimate talking", [0.0, 0.0, 1.5, -0.5, 0.0, 0.0, 0.5, 1.0, 1.5, 2.0], |t| {
                low_cut(t, 60.0);
                clean(t, 0.5);
                de_ess(t, 6500.0, 7.0);
                level(t, -20.0);
                squeeze(t, -26.0, 2.0, 25.0, 300.0);
            }),
            make("Streamer", "Bright, present and level", [0.0, 0.0, 1.5, -2.5, -1.0, 0.5, 2.0, 3.0, 1.5, 2.0], |t| {
                low_cut(t, 80.0);
                clean_voice(t, 0.8);
                de_ess(t, 6000.0, 7.0);
                level(t, -16.0);
                squeeze(t, -24.0, 3.5, 6.0, 100.0);
            }),
            make("Team callouts", "Cuts through gunfire", [0.0, -8.0, -4.0, -2.0, 0.0, 1.5, 4.0, 3.0, 0.0, -2.0], |t| {
                low_cut(t, 130.0);
                clean_voice(t, 0.85);
                level(t, -16.0);
                squeeze(t, -26.0, 4.0, 3.0, 80.0);
            }),
            make("Work calls", "Plain, clear and quiet behind", [0.0, -4.0, -1.0, -1.5, 0.0, 0.5, 1.5, 2.0, 0.5, -0.5], |t| {
                low_cut(t, 90.0);
                clean_voice(t, 0.85);
                de_ess(t, 6000.0, 5.0);
                level(t, -18.0);
                squeeze(t, -22.0, 2.5, 8.0, 140.0);
            }),
            make("USB mic rescue", "Fuller body, less hiss and fizz", [0.0, 0.0, 2.5, 1.0, -1.5, 0.0, 1.5, 1.5, -1.5, -3.0], |t| {
                low_cut(t, 85.0);
                clean_voice(t, 0.8);
                de_ess(t, 5500.0, 7.0);
                level(t, -18.0);
                squeeze(t, -22.0, 3.0, 8.0, 120.0);
            }),
            make("Headset mic lift", "Adds warmth to thin boom mics", [0.0, 1.0, 3.5, 2.5, 0.0, -1.5, 0.5, 1.0, 0.0, -1.0], |t| {
                low_cut(t, 75.0);
                clean_voice(t, 0.85);
                de_ess(t, 5500.0, 6.0);
                level(t, -18.0);
                squeeze(t, -22.0, 2.5, 8.0, 130.0);
            }),
            make("Loud keyboard", "Removes clicks, even while talking", [0.0, -5.0, -1.0, -0.5, 0.0, 0.5, 1.5, 1.0, -1.5, -3.0], |t| {
                low_cut(t, 100.0);
                clean_voice(t, 1.0);
                level(t, -18.0);
                squeeze(t, -20.0, 2.0, 8.0, 140.0);
            }),
            make("Fan and hum", "Heavy cleaning for noisy rooms", [0.0, -8.0, -3.0, 0.0, 0.5, 0.5, 1.5, 1.5, 0.0, -1.5], |t| {
                low_cut(t, 120.0);
                clean_voice(t, 0.95);
                level(t, -18.0);
                squeeze(t, -20.0, 2.0, 8.0, 140.0);
            }),
            make("Deep voice", "Clears mud, keeps weight", [0.0, 0.5, -0.5, -3.0, -2.0, 0.5, 2.0, 3.0, 1.5, 0.5], |t| {
                low_cut(t, 60.0);
                t.bands[3].hz = 280.0;
                clean_voice(t, 0.75);
                de_ess(t, 5500.0, 5.0);
                level(t, -18.0);
                squeeze(t, -22.0, 3.0, 10.0, 140.0);
            }),
            make("Light voice", "Adds body, eases sharp S sounds", [0.0, 0.0, 1.5, 2.5, 0.5, -0.5, 1.0, 1.0, -1.0, 0.0], |t| {
                low_cut(t, 110.0);
                clean_voice(t, 0.75);
                de_ess(t, 7000.0, 8.0);
                level(t, -18.0);
                squeeze(t, -22.0, 2.5, 10.0, 140.0);
            }),
            make("Walkie-talkie", "Obvious radio effect, good for testing", [0.0, 0.0, 0.0, -12.0, -6.0, 6.0, 12.0, 6.0, 0.0, 0.0], |t| {
                low_cut(t, 450.0);
                t.bands[9] = Band { on: true, shape: Shape::HighCut, hz: 3200.0, db: 0.0, q: 1.0 };
                clean_voice(t, 0.8);
                level(t, -16.0);
                squeeze(t, -32.0, 8.0, 1.0, 60.0);
            }),
            make("Next room", "Muffled, as if behind a door", [0.0, 2.0, 5.0, 3.0, 0.0, -8.0, -15.0, -15.0, -15.0, 0.0], |t| {
                low_cut(t, 60.0);
                t.bands[9] = Band { on: true, shape: Shape::HighCut, hz: 900.0, db: 0.0, q: 0.707 };
                clean_voice(t, 0.8);
                level(t, -18.0);
            }),
            make("Huge bass", "Very heavy low end, easy to notice", [0.0, 9.0, 12.0, 6.0, -3.0, -2.0, 0.0, 2.0, 0.0, 0.0], |t| {
                low_cut(t, 50.0);
                clean_voice(t, 0.8);
                level(t, -16.0);
                squeeze(t, -26.0, 4.0, 8.0, 120.0);
            }),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::Chain;

    #[test]
    fn names_are_unique_and_settings_are_in_range() {
        for strip in Strip::ALL {
            let all = list(strip);
            for (i, p) in all.iter().enumerate() {
                assert!(all[..i].iter().all(|o| o.name != p.name), "{} repeats", p.name);
                assert_eq!(p.tone.clone().tidy(), p.tone, "{} is out of range", p.name);
            }
        }
    }

    #[test]
    fn every_preset_handles_loud_sound_cleanly() {
        for p in Strip::ALL.into_iter().flat_map(list) {
            let mut sound: Vec<f32> = (0..24_000)
                .flat_map(|i| {
                    let t = i as f32 / 48_000.0 * std::f32::consts::TAU;
                    let v = 0.3 * ((60.0 * t).sin() + (1000.0 * t).sin() + (4000.0 * t).sin());
                    [v, -v]
                })
                .collect();
            Chain::new(p.tone, 48_000.0).process(&mut sound);
            assert!(sound.iter().all(|v| v.is_finite() && v.abs() <= 1.0), "{}", p.name);
        }
    }

    /// Measures every Mic preset on real speech with a fan and key clicks:
    /// put 48 kHz mono files in target/tmp/speech, then cargo test -- --ignored
    #[test]
    #[ignore]
    fn measure_voice_presets() {
        for file in ["v1.wav", "v2.wav"] {
            let bytes = std::fs::read(format!("target/tmp/speech/{file}")).unwrap();
            let start = bytes.windows(4).position(|w| w == b"data").unwrap() + 8;
            let speech: Vec<f32> = bytes[start..].as_chunks::<2>().0.iter().map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0).collect();
            for level in [0.12, 0.5] {
                let mut seed = 77u32;
                let mut fan = 0.0;
                // One second of noise alone, the speech, then noise alone again.
                let lead = 48_000;
                let total = speech.len() + 3 * lead;
                let mut input = Vec::with_capacity(total * 2);
                for i in 0..total {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    let hiss = seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
                    fan += (hiss - fan) * 0.08;
                    let click = hiss * (-((i % 14_000) as f32) / 150.0).exp() * 0.1;
                    let voice = i.checked_sub(lead).and_then(|n| speech.get(n)).copied().unwrap_or(0.0);
                    let v = level * (voice + 0.06 * fan + 0.004 * hiss + click);
                    input.extend([v, v]);
                }
                let loud = |s: &[f32]| {
                    let mut blocks = vec![];
                    for b in s.as_chunks::<38_400>().0 {
                        let mut m = crate::studio::Loudness::new(48_000.0, 100.0);
                        b.as_chunks::<2>().0.iter().for_each(|f| m.run(*f));
                        blocks.push(m.lufs());
                    }
                    let mean = |v: &[f32]| 10.0 * (v.iter().map(|l| 10f32.powf(l / 10.0)).sum::<f32>() / v.len().max(1) as f32).log10();
                    let gate = mean(&blocks) - 10.0;
                    mean(&blocks.into_iter().filter(|l| *l > gate).collect::<Vec<_>>())
                };
                // Skip the first five seconds, while the leveller settles.
                let talk = (lead + 240_000) * 2..(lead + speech.len()) * 2;
                let tail = (total - 60_000) * 2..total * 2;
                println!("{file} x{level}: in {:.1} LUFS, noise {:.1}", loud(&input[talk.clone()]), loud(&input[tail.clone()]));
                for p in list(Strip::Mic) {
                    let mut s = input.clone();
                    let mut chain = Chain::new(p.tone.clone(), 48_000.0);
                    chain.process(&mut s);
                    let (out, noise) = (loud(&s[talk.clone()]), loud(&s[tail.clone()]));
                    let peak = crate::dsp::gain_to_db(s.iter().fold(0.0, |m, v| m.max(v.abs())));
                    println!("  {:18} {out:6.1} LUFS  noise {noise:6.1}  peak {peak:5.1}", p.name);
                    assert!(peak <= -0.99, "{} peaks at {peak}", p.name);
                    if p.tone.level_on {
                        assert!((out - p.tone.level_target_db).abs() < 1.5, "{} landed at {out}", p.name);
                    }
                    if p.tone.clean_voice {
                        assert!(out - noise > 40.0, "{} leaves noise", p.name);
                    }
                }
            }
        }
    }

    #[test]
    fn step_presets_do_what_they_say() {
        for name in ["Step finder", "Tactical shooter", "Battle royale"] {
            let p = list(Strip::Play).into_iter().find(|p| p.name == name).unwrap();
            let at = |hz| p.tone.response_db(hz, 48_000.0);
            assert!(at(3500.0) > at(60.0) + 5.0, "{name}");
        }
    }
}
