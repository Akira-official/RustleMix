//! Live sound: listen to one device, shape it, play it on another. Also plays
//! test sounds and microphone checks through the same processing.

use crate::clean::fft;
pub use crate::feed::Resampler;
use crate::feed::Feed;
use crate::dsp::{Chain, Tone, db_to_gain, gain_to_db};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SPECTRUM: usize = 4096;
pub const TEST_RATE: u32 = 48_000;
const MIC_SECS: u32 = 4;

pub fn device_name(device: &cpal::Device) -> String {
    device.description().map(|d| d.name().to_owned()).unwrap_or_default()
}

/// Names of (playback devices, microphones).
pub fn device_names() -> (Vec<String>, Vec<String>) {
    let host = host();
    let outputs = host.output_devices().map(|d| d.map(|d| device_name(&d)).collect()).unwrap_or_default();
    let inputs = host.input_devices().map(|d| d.map(|d| device_name(&d)).collect()).unwrap_or_default();
    (outputs, inputs)
}

/// The sound system. On Linux, PulseAudio and PipeWire both answer to the same one.
fn host() -> cpal::Host {
    #[cfg(target_os = "linux")]
    if let Ok(host) = cpal::host_from_id(cpal::HostId::PulseAudio) {
        return host;
    }
    cpal::default_host()
}

/// An empty name means the system default.
fn find(name: &str, playback: bool) -> Option<cpal::Device> {
    let host = host();
    match (name.is_empty(), playback) {
        (true, true) => host.default_output_device(),
        (true, false) => host.default_input_device(),
        (false, true) => host.output_devices().ok()?.find(|d| device_name(d) == name),
        (false, false) => host.input_devices().ok()?.find(|d| device_name(d) == name),
    }
}

/// Linux converts between formats itself and waits seconds unless told how
/// much to send at once. Windows picks a good size, but its format must fit.
fn shape(cfg: cpal::SupportedStreamConfig) -> Result<cpal::StreamConfig, String> {
    if cfg!(target_os = "linux") {
        let buffer_size = cpal::BufferSize::Fixed(cfg.sample_rate() / 100);
        return Ok(cpal::StreamConfig { buffer_size, ..cfg.config() });
    }
    if cfg.sample_format() != cpal::SampleFormat::F32 {
        return Err("This device uses a sample format RustleMix does not support yet.".into());
    }
    Ok(cfg.config())
}

/// A device to listen to: a microphone, or what an output is playing.
pub fn source(name: &str, playback: bool) -> Result<(cpal::Device, cpal::StreamConfig), String> {
    let device = find(name, playback).ok_or("The source device is not connected.")?;
    #[cfg(target_os = "linux")]
    if playback {
        // An output is heard through its "monitor", which is listed as an input.
        let monitor = device.id().map_err(text)?.id().to_owned() + ".monitor";
        let heard = host().input_devices().ok().and_then(|mut all| all.find(|d| d.id().is_ok_and(|i| i.id() == monitor)));
        let device = heard.ok_or("That output cannot be listened to.")?;
        let cfg = shape(device.default_input_config().map_err(text)?)?;
        return Ok((device, cfg));
    }
    let cfg = if playback { device.default_output_config() } else { device.default_input_config() }.map_err(text)?;
    Ok((device, shape(cfg)?))
}

/// Fold any channel layout into stereo, keeping centre and surround sound.
pub fn to_stereo(data: &[f32], channels: usize, mut push: impl FnMut([f32; 2])) {
    for f in data.chunks_exact(channels.max(1)) {
        push(match f {
            [m] => [*m, *m],
            [l, r, c, _, bl, br] => [l + 0.7 * (c + bl), r + 0.7 * (c + br)],
            [l, r, c, _, bl, br, sl, sr] => [l + 0.7 * (c + sl) + 0.5 * bl, r + 0.7 * (c + sr) + 0.5 * br],
            [l, r, ..] => [*l, *r],
            [] => return,
        });
    }
}

/// What the audio thread and the window share.
struct Shared {
    tone: Mutex<Tone>,
    failed: AtomicBool,
    /// The latest sound before and after processing.
    recent: [Mutex<VecDeque<f32>>; 2],
    /// Loudness and compression as f32 bits.
    meters: [AtomicU32; 2],
    /// Gain in dB (as bits) added before processing.
    boost: AtomicU32,
    /// Sample rate of the output.
    rate: AtomicU32,
    dropouts: AtomicU32,
}

fn share(tone: Tone) -> Arc<Shared> {
    Arc::new(Shared { tone: Mutex::new(tone), failed: AtomicBool::new(false), recent: Default::default(), meters: Default::default(), boost: AtomicU32::default(), rate: AtomicU32::new(TEST_RATE), dropouts: AtomicU32::default() })
}

type Queue = Arc<Mutex<VecDeque<[f32; 2]>>>;

/// Short glitches, and Windows moving a default device, do not end a stream.
fn is_fatal(kind: cpal::ErrorKind) -> bool {
    use cpal::ErrorKind::*;
    !matches!(kind, Xrun | DeviceChanged | RealtimeDenied)
}

fn text(e: cpal::Error) -> String {
    e.to_string()
}

fn capture(
    device: &cpal::Device,
    cfg: cpal::StreamConfig,
    queue: Queue,
    limit_ms: usize,
    shared: Arc<Shared>,
) -> Result<(cpal::Stream, u32), String> {
    let (channels, rate) = (cfg.channels as usize, cfg.sample_rate);
    let limit = rate as usize * limit_ms / 1000;
    let stream = device
        .build_input_stream(
            cfg,
            move |data: &[f32], _: &cpal::InputCallbackInfo| {
                let mut q = queue.lock().unwrap();
                to_stereo(data, channels, |f| q.push_back(f));
                let extra = q.len().saturating_sub(limit);
                q.drain(..extra);
            },
            move |e| {
                if is_fatal(e.kind()) {
                    shared.failed.store(true, Ordering::Relaxed);
                }
            },
            None,
        )
        .map_err(text)?;
    stream.play().map_err(text)?;
    Ok((stream, rate))
}

fn keep(recent: &Mutex<VecDeque<f32>>, block: &[f32]) {
    if let Ok(mut recent) = recent.try_lock() {
        recent.extend(block.as_chunks::<2>().0.iter().map(|s| (s[0] + s[1]) / 2.0));
        let extra = recent.len().saturating_sub(SPECTRUM);
        recent.drain(..extra);
    }
}

/// `pull` adds the asked-for number of stereo frames to the block.
fn playback(
    device: &cpal::Device,
    from_rate: u32,
    shared: Arc<Shared>,
    mut pull: impl FnMut(&mut Vec<f32>, usize, &mut Resampler) + Send + 'static,
) -> Result<cpal::Stream, String> {
    let cfg = shape(device.default_output_config().map_err(text)?)?;
    let (channels, rate) = (cfg.channels as usize, cfg.sample_rate);
    let mut resampler = Resampler::new(from_rate, rate);
    shared.rate.store(rate, Ordering::Relaxed);
    let mut chain = Chain::new(shared.tone.lock().unwrap().clone(), rate as f32);
    let mut block = Vec::new();
    let failing = shared.clone();
    let stream = device
        .build_output_stream(
            cfg,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                // Never wait on the window here; pick changes up next time.
                if let Ok(t) = shared.tone.try_lock() {
                    chain.set_tone(&t);
                }
                block.clear();
                pull(&mut block, data.len() / channels, &mut resampler);
                let boost = db_to_gain(f32::from_bits(shared.boost.load(Ordering::Relaxed)));
                if boost != 1.0 {
                    block.iter_mut().for_each(|v| *v *= boost);
                }
                keep(&shared.recent[0], &block);
                chain.process(&mut block);
                let (loudness, reduction) = chain.meters();
                shared.meters[0].store(loudness.to_bits(), Ordering::Relaxed);
                shared.meters[1].store(reduction.to_bits(), Ordering::Relaxed);
                for (frame, s) in data.chunks_exact_mut(channels).zip(block.as_chunks::<2>().0) {
                    frame.fill(0.0);
                    if channels == 1 {
                        frame[0] = (s[0] + s[1]) / 2.0;
                    } else {
                        frame[..2].copy_from_slice(s);
                    }
                }
                keep(&shared.recent[1], &block);
            },
            move |e| {
                if is_fatal(e.kind()) {
                    failing.failed.store(true, Ordering::Relaxed);
                }
            },
            None,
        )
        .map_err(text)?;
    stream.play().map_err(text)?;
    Ok(stream)
}

pub struct Lab {
    _streams: Vec<cpal::Stream>,
    shared: Arc<Shared>,
    /// For test sounds: frames played so far and the total.
    progress: Option<(Arc<AtomicUsize>, usize)>,
    /// Source, whether that is a playback device, and output.
    path: (String, bool, String),
}

impl Lab {
    /// `from_playback` means "listen to what that output device is playing".
    pub fn start(source: &str, from_playback: bool, output: &str, tone: Tone) -> Result<Lab, String> {
        let from = find(source, from_playback).ok_or("The source device is not connected.")?;
        let (heard, cfg) = self::source(source, from_playback)?;
        let to = find(output, true).ok_or("The output device is not connected.")?;
        if from_playback && device_name(&from) == device_name(&to) {
            return Err("Pick two different devices. Using one for both would feed the sound back into itself.".into());
        }
        let shared = share(tone);
        let queue = Queue::default();
        // Keep at most 120 ms waiting so the delay cannot build up.
        let (input, rate) = capture(&heard, cfg, queue.clone(), 120, shared.clone())?;
        let mut feed = Feed::new(rate);
        let count = shared.clone();
        let out = playback(&to, rate, shared.clone(), move |block, frames, resampler| {
            feed.fill(&mut queue.lock().unwrap(), block, frames, resampler);
            count.dropouts.store(feed.dropouts, Ordering::Relaxed);
        })?;
        Ok(Lab { _streams: vec![input, out], shared, progress: None, path: (source.into(), from_playback, output.into()) })
    }

    /// Play a 48 kHz sound once through the current settings.
    pub fn play(sound: Vec<[f32; 2]>, output: &str, tone: Tone) -> Result<Lab, String> {
        let to = find(output, true).ok_or("The output device is not connected.")?;
        let shared = share(tone);
        let at = Arc::new(AtomicUsize::new(0));
        // A short tail lets the effects ring out.
        let total = sound.len() + TEST_RATE as usize / 4;
        let place = at.clone();
        let out = playback(&to, TEST_RATE, shared.clone(), move |block, frames, resampler| {
            for _ in 0..frames {
                let frame = || sound.get(place.fetch_add(1, Ordering::Relaxed)).copied().unwrap_or_default();
                block.extend(resampler.next(frame));
            }
        })?;
        Ok(Lab { _streams: vec![out], shared, progress: Some((at, total)), path: Default::default() })
    }

    /// Open the same path again after a device hiccup.
    pub fn again(&self) -> Result<Lab, String> {
        let tone = self.shared.tone.lock().unwrap().clone();
        let next = Lab::start(&self.path.0, self.path.1, &self.path.2, tone)?;
        next.shared.boost.store(self.shared.boost.load(Ordering::Relaxed), Ordering::Relaxed);
        Ok(next)
    }

    /// How often sound arrived too late since this started.
    pub fn dropouts(&self) -> u32 {
        self.shared.dropouts.load(Ordering::Relaxed)
    }

    /// Loudest recent sample, in dB.
    pub fn level_db(&self) -> f32 {
        gain_to_db(self.shared.recent[1].lock().unwrap().iter().fold(0.0, |m, v| m.max(v.abs())))
    }

    pub fn finished(&self) -> bool {
        self.progress.as_ref().is_some_and(|(at, total)| at.load(Ordering::Relaxed) >= *total)
    }

    pub fn set_tone(&self, tone: &Tone) {
        let mut held = self.shared.tone.lock().unwrap();
        if *held != *tone {
            *held = tone.clone();
        }
    }

    pub fn failed(&self) -> bool {
        self.shared.failed.load(Ordering::Relaxed)
    }

    /// Make up for a source that is turned down, by at most 60 dB.
    pub fn set_boost(&self, db: f32) {
        self.shared.boost.store(db.clamp(0.0, 60.0).to_bits(), Ordering::Relaxed);
    }

    /// (loudness in LUFS, compression in dB)
    pub fn meters(&self) -> (f32, f32) {
        let read = |i: usize| f32::from_bits(self.shared.meters[i].load(Ordering::Relaxed));
        (read(0), read(1))
    }

    /// Loudest level in dB between each frequency and the next.
    pub fn spectrum(&self, after: bool, frequencies: &[f32]) -> Vec<f32> {
        let recent: Vec<f32> = self.shared.recent[usize::from(after)].lock().unwrap().iter().copied().collect();
        if recent.len() < SPECTRUM {
            return vec![-120.0; frequencies.len().saturating_sub(1)];
        }
        let mut data: Vec<[f32; 2]> = recent
            .iter()
            .enumerate()
            .map(|(i, v)| [v * (0.5 - 0.5 * (TAU * i as f32 / SPECTRUM as f32).cos()), 0.0])
            .collect();
        fft(&mut data, false);
        let level: Vec<f32> = data[..=SPECTRUM / 2].iter().map(|c| c[0].hypot(c[1])).collect();
        let per_hz = SPECTRUM as f32 / self.shared.rate.load(Ordering::Relaxed) as f32;
        let place = |hz: f32| (hz * per_hz).clamp(1.0, (SPECTRUM / 2 - 1) as f32);
        // Between two measured points, blend, so the low end is smooth.
        let at = |p: f32| level[p as usize] + (level[p as usize + 1] - level[p as usize]) * p.fract();
        frequencies
            .windows(2)
            .map(|w| {
                let (from, to) = (place(w[0]), place(w[1]));
                let inside = level[(from.ceil() as usize).min(to as usize + 1)..=to as usize].iter().copied().fold(0.0, f32::max);
                gain_to_db(inside.max(at(from)) * 4.0 / SPECTRUM as f32)
            })
            .collect()
    }
}

/// Records a few seconds from a microphone so it can be played back.
pub struct MicCheck {
    _stream: cpal::Stream,
    queue: Queue,
    rate: u32,
    started: Instant,
}

impl MicCheck {
    pub fn start(source: &str) -> Result<MicCheck, String> {
        let (from, cfg) = self::source(source, false)?;
        let queue = Queue::default();
        let (stream, rate) = capture(&from, cfg, queue.clone(), MIC_SECS as usize * 1000, share(Tone::default()))?;
        Ok(MicCheck { _stream: stream, queue, rate, started: Instant::now() })
    }

    pub fn left(&self) -> Duration {
        Duration::from_secs(u64::from(MIC_SECS)).saturating_sub(self.started.elapsed())
    }

    pub fn finish(self) -> Vec<[f32; 2]> {
        let mut q = self.queue.lock().unwrap();
        let mut resampler = Resampler::new(self.rate, TEST_RATE);
        let frames = q.len() as u64 * u64::from(TEST_RATE) / u64::from(self.rate);
        (0..frames).map(|_| resampler.next(|| q.pop_front().unwrap_or_default())).collect()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TestSound {
    Steps,
    Voice,
    Tune,
    Sweep,
}

impl TestSound {
    pub const ALL: [(TestSound, &str); 4] =
        [(TestSound::Steps, "Steps"), (TestSound::Voice, "Voice"), (TestSound::Tune, "Tune"), (TestSound::Sweep, "Sweep")];

    /// Four seconds, generated on the spot, so there are no sound files to ship.
    pub fn make(self) -> Vec<[f32; 2]> {
        let rate = TEST_RATE as f32;
        let mut seed = 0x9E37_79B9u32;
        let mut hiss = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32 * 2.0 - 1.0
        };
        let mut low = 0.0f32;
        (0..TEST_RATE * 4)
            .map(|i| {
                let t = i as f32 / rate;
                let ends = (t * 50.0).min((4.0 - t) * 50.0).clamp(0.0, 1.0);
                let (v, pan) = match self {
                    // Soft thuds with a scrape, walking from left to right.
                    TestSound::Steps => {
                        let since = t % 0.45;
                        low += (hiss() - low) * 0.35;
                        let thud = (TAU * 85.0 * since).sin() * (-since * 38.0).exp();
                        let scrape = low * (-(since - 0.02).abs() * 45.0).exp();
                        (0.35 * thud + 0.5 * scrape, t / 4.0 * 1.6 - 0.8)
                    }
                    // A buzz shaped by two alternating vowels.
                    TestSound::Voice => {
                        let beat = t * 3.2;
                        let speaking = if t % 1.6 < 1.25 { 1.0 } else { 0.0 };
                        let vowel = if (beat as u32).is_multiple_of(2) { [650.0, 1100.0, 2500.0] } else { [350.0, 2000.0, 2800.0] };
                        let buzz: f32 = (1..28)
                            .map(|n| {
                                let hz = 125.0 * n as f32;
                                let shape: f32 = vowel.iter().map(|f: &f32| (-((hz - f) / 160.0).powi(2)).exp()).sum();
                                (TAU * hz * t).sin() * (shape + 0.08) / (n as f32).sqrt()
                            })
                            .sum();
                        (0.3 * buzz * (PI * beat.fract()).sin().powf(0.6) * speaking, 0.0)
                    }
                    // Plucked notes from a simple chord pattern, with bass and ticks.
                    TestSound::Tune => {
                        let step = (t * 4.0) as usize;
                        let since = (t * 4.0).fract() / 4.0;
                        let root = [110.0, 146.83, 130.81, 164.81][step / 4 % 4];
                        let note = root * [2.0, 3.0, 4.0, 2.5][step % 4];
                        let pluck = ((TAU * note * t).sin() + 0.3 * (TAU * note * 2.0 * t).sin()) * (-since * 7.0).exp();
                        let bass = (TAU * root / 2.0 * t).sin() * 0.6;
                        let tick = hiss() * (-since * 160.0).exp() * 0.25;
                        (0.28 * (pluck + bass + tick), if step.is_multiple_of(2) { -0.35 } else { 0.35 })
                    }
                    // 20 Hz to 20 kHz.
                    TestSound::Sweep => {
                        let span = 1000f32.ln();
                        ((TAU * 80.0 / span * ((t / 4.0 * span).exp() - 1.0)).sin() * 0.25, 0.0)
                    }
                };
                let v = v * ends;
                [v * (1.0 - pan).min(1.0), v * (1.0 + pan).min(1.0)]
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_layouts_become_stereo() {
        let mut out = vec![];
        to_stereo(&[0.1, 0.2], 1, |f| out.push(f));
        assert_eq!(out, [[0.1, 0.1], [0.2, 0.2]]);
        out.clear();
        // Centre reaches both sides, rear-left only the left.
        to_stereo(&[0.0, 0.0, 0.5, 0.0, 0.2, 0.0], 6, |f| out.push(f));
        assert!((out[0][0] - 0.49).abs() < 1e-6 && (out[0][1] - 0.35).abs() < 1e-6);
    }

    #[test]
    fn resampler_uses_input_at_the_right_speed() {
        let mut input = (0..48_000).map(|i| [i as f32; 2]);
        let mut r = Resampler::new(48_000, 44_100);
        let last = (0..22_050).map(|_| r.next(|| input.next().unwrap_or_default())).last().unwrap();
        assert!((last[0] - 24_000.0).abs() < 30.0, "{last:?}");
    }

    #[test]
    fn test_sounds_are_audible_and_safe() {
        for (sound, name) in TestSound::ALL {
            let peak = sound.make().iter().flatten().fold(0.0f32, |m, v| m.max(v.abs()));
            assert!((0.1..1.0).contains(&peak), "{name} peaks at {peak}");
        }
    }

    /// Does sound really travel through a virtual output, and does that
    /// output's own volume change what is picked up? Plays only on outputs
    /// with nothing connected.
    #[test]
    #[ignore]
    fn carrier_passes_real_sound() {
        let mixer = crate::mixer::Mixer::new().unwrap();
        let outputs = mixer.list(false);
        let named = |part: &str| outputs.iter().find(|d| d.name.contains(part)).expect(part);
        let (carrier, end) = (named("Steam Streaming Speakers"), named("Realtek Digital Output"));
        let before = mixer.device_level(&carrier.id).unwrap();
        let mut heard = vec![];
        for volume in [1.0, 0.25] {
            mixer.set_device_level(&carrier.id, crate::mixer::Fader { volume, muted: false }).unwrap();
            let path = Lab::start(&carrier.name, true, &end.name, Tone::default()).unwrap();
            path.set_boost(-mixer.device_db(&carrier.id).unwrap());
            let _play = Lab::play(TestSound::Tune.make(), &carrier.name, Tone::default()).unwrap();
            std::thread::sleep(Duration::from_millis(2800));
            heard.push(path.meters().0);
        }
        mixer.set_device_level(&carrier.id, before).unwrap();
        println!("heard {heard:?} LUFS at full and quarter volume");
        assert!(heard[0] > -40.0, "nothing came through");
        assert!((heard[0] - heard[1]).abs() < 1.0, "the volume was not made up");
    }

    #[test]
    fn harmless_audio_warnings_do_not_stop_a_channel() {
        use cpal::ErrorKind::*;
        assert!(![Xrun, DeviceChanged, RealtimeDenied].into_iter().any(is_fatal));
        assert!([DeviceNotAvailable, StreamInvalidated].into_iter().all(is_fatal));
    }

    /// Needs two playback devices: cargo test -- --ignored
    #[test]
    #[ignore]
    fn runs_between_two_real_devices() {
        let (outputs, _) = device_names();
        let source = outputs.iter().find(|n| n.contains("Steam Streaming")).expect("an idle virtual output");
        assert!(Lab::start("", true, "", Tone::default()).is_err(), "one device for both must be refused");
        let lab = Lab::start(source, true, "", Tone::default()).unwrap();
        let mut tone = Tone { clean_on: true, space_on: true, ..Tone::default() };
        for db in [3.0, -3.0, 0.0] {
            tone.bass_db = db;
            lab.set_tone(&tone);
            std::thread::sleep(Duration::from_millis(500));
        }
        assert!(!lab.failed());
        drop(lab);
        // Nobody hears the virtual device, so a test sound can run there.
        let play = Lab::play(TestSound::Sweep.make(), source, Tone::default()).unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        let peak = play.spectrum(true, &[20.0, 200.0, 2000.0, 20_000.0]).into_iter().fold(-120.0, f32::max);
        assert!(peak > -40.0 && !play.failed(), "spectrum peaked at {peak} dB");
        std::thread::sleep(Duration::from_millis(3500));
        assert!(play.finished());
    }

    /// Listens to a real microphone (RUSTLEMIX_NAME) and counts dropouts. Nothing is saved.
    #[test]
    #[ignore]
    fn live_microphone_has_no_gaps() {
        let name = std::env::var("RUSTLEMIX_NAME").unwrap_or_default();
        let (mut gaps, mut frames) = (0, 0);
        for _ in 0..3 {
            let check = MicCheck::start(&name).unwrap();
            std::thread::sleep(check.left());
            let take = check.finish();
            let first = take.iter().position(|f| f[0] != 0.0).unwrap_or(take.len());
            let end = take.iter().rposition(|f| f[0] != 0.0).unwrap_or(first);
            frames += end - first;
            let mut run = 0;
            for (i, f) in take.iter().enumerate().take(end).skip(first) {
                run = if f[0] == 0.0 { run + 1 } else { 0 };
                if run == 9 {
                    println!("gap at {:.3} s, sound began at {:.3} s", i as f32 / TEST_RATE as f32, first as f32 / TEST_RATE as f32);
                    gaps += 1;
                }
            }
        }
        println!("{name}: {gaps} gaps in {:.1} s", frames as f32 / TEST_RATE as f32);
        assert!(frames > 0, "only silence");
    }
}
