//! Replay buffer. ffmpeg writes short segments in a loop; saving joins the
//! newest ones without re-encoding.

use crate::lab::{Resampler, to_stereo};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SEGMENT_SECS: u32 = 2;
const MIN_FREE_BYTES: u64 = 1 << 30;
const SOUND_RATE: u32 = 48_000;
const NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipSettings {
    pub seconds: u32,
    pub fps: u32,
    pub height: u32,
    pub mbps: u32,
    pub monitor: u32,
    pub sound: bool,
    pub mic: bool,
    pub folder: PathBuf,
}

impl Default for ClipSettings {
    fn default() -> Self {
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
        ClipSettings {
            seconds: 30,
            fps: 30,
            height: 1080,
            mbps: 12,
            monitor: 0,
            sound: true,
            mic: false,
            folder: home.join("Videos").join("RustleMix"),
        }
    }
}

impl ClipSettings {
    pub fn estimated_mb(&self) -> u32 {
        self.seconds * self.mbps / 8
    }
}

fn ffmpeg() -> Command {
    let mut c = Command::new("ffmpeg");
    c.creation_flags(NO_WINDOW).args(["-hide_banner", "-loglevel", "error", "-y"]);
    c
}

fn run(mut command: Command) -> Result<(), String> {
    let out = command.stdin(Stdio::null()).output().map_err(|_| "ffmpeg was not found. Install it and add it to PATH.")?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("ffmpeg stopped with an error").to_owned())
    }
}

/// Use the graphics card if one of its encoders works, otherwise the CPU.
fn pick_encoder() -> &'static str {
    ["h264_nvenc", "h264_amf", "h264_qsv"]
        .into_iter()
        .find(|name| {
            let mut c = ffmpeg();
            c.args(["-f", "lavfi", "-i", "color=black:s=640x360:r=30", "-frames:v", "5", "-c:v", name, "-f", "null", "-"]);
            run(c).is_ok()
        })
        .unwrap_or("libx264")
}

pub fn free_bytes(folder: &Path) -> Option<u64> {
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut free = 0;
    unsafe { GetDiskFreeSpaceExW(&windows::core::HSTRING::from(folder), Some(&mut free), None, None).ok()? };
    Some(free)
}

pub struct Recorder {
    child: Child,
    buffer: PathBuf,
    settings: ClipSettings,
    running: Arc<AtomicBool>,
    mic_peak: Arc<AtomicU32>,
    _sources: Vec<cpal::Stream>,
}

impl Recorder {
    /// Can take a moment while encoders are tested.
    pub fn start(settings: &ClipSettings) -> Result<Recorder, String> {
        // A private folder per run, so clearing it can only remove our own segments.
        let buffer = settings.folder.join(format!(".buffer-{}", std::process::id()));
        fs::create_dir_all(&buffer).map_err(|e| format!("Cannot use the clip folder: {e}"))?;
        if free_bytes(&buffer).is_some_and(|b| b < MIN_FREE_BYTES) {
            let _ = fs::remove_dir(&buffer);
            return Err("Less than 1 GB is free on the clip drive. Free some space or choose another folder.".into());
        }

        let mic_peak = Arc::new(AtomicU32::new(0));
        let mut streams = Vec::new();
        let mut feeds = Vec::new();
        for (wanted, mic) in [(settings.sound, false), (settings.mic, true)] {
            if let Some((stream, feed)) = wanted.then(|| listen(mic, mic_peak.clone())).flatten() {
                streams.push(stream);
                feeds.push(feed);
            }
        }
        let mut c = ffmpeg();
        c.args(["-f", "lavfi", "-i"]).arg(format!(
            "ddagrab=output_idx={}:framerate={},hwdownload,format=bgra",
            settings.monitor, settings.fps
        ));
        if !feeds.is_empty() {
            c.args(["-thread_queue_size", "512", "-f", "f32le", "-ar", &SOUND_RATE.to_string(), "-ac", "2", "-i", "pipe:0"]);
            c.args(["-c:a", "aac", "-b:a", "160k"]);
        }
        let encoder = pick_encoder();
        c.args(["-vf", &format!("scale=-2:{},format=yuv420p", settings.height), "-c:v", encoder]);
        if encoder == "libx264" {
            c.args(["-preset", "veryfast"]);
        }
        let rate = format!("{}M", settings.mbps);
        c.args(["-b:v", &rate, "-maxrate", &rate, "-bufsize", &rate]);
        c.args(["-g", &(settings.fps * SEGMENT_SECS).to_string()]);
        let keep = settings.seconds.div_ceil(SEGMENT_SECS) + 3;
        c.args(["-f", "segment", "-segment_format", "mpegts", "-segment_time", &SEGMENT_SECS.to_string()]);
        c.args(["-segment_wrap", &keep.to_string()]).arg(buffer.join("part%04d.ts"));
        c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
        let mut child = c.spawn().map_err(|_| "ffmpeg was not found. Install it and add it to PATH.")?;

        let running = Arc::new(AtomicBool::new(true));
        if let Some(pipe) = child.stdin.take().filter(|_| !feeds.is_empty()) {
            let flag = running.clone();
            std::thread::spawn(move || feed_sound(pipe, feeds, flag));
        }
        Ok(Recorder { child, buffer, settings: settings.clone(), running, mic_peak, _sources: streams })
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Loudest microphone level since the last call, 0.0 to 1.0.
    pub fn take_mic_peak(&self) -> f32 {
        f32::from_bits(self.mic_peak.swap(0, Ordering::Relaxed))
    }

    /// Joining can take a moment, so this hands back work to run on another thread.
    pub fn save_job(&self, label: &str) -> impl FnOnce() -> Result<PathBuf, String> + Send + 'static {
        let (buffer, folder) = (self.buffer.clone(), self.settings.folder.clone());
        let count = self.settings.seconds.div_ceil(SEGMENT_SECS) as usize;
        let label = safe_name(label);
        move || {
            let parts = newest_parts(&buffer, count);
            if parts.is_empty() {
                return Err("Nothing recorded yet. Give it a few seconds.".into());
            }
            let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
            let list = buffer.join(format!("join-{stamp}.txt"));
            let text: String =
                parts.iter().map(|p| format!("file '{}'\n", p.file_name().unwrap().to_string_lossy())).collect();
            fs::write(&list, text).map_err(|e| e.to_string())?;
            let target = folder.join(format!("{label} {stamp}.mp4"));
            let mut c = ffmpeg();
            c.args(["-f", "concat", "-safe", "0", "-i"]).arg(&list);
            c.args(["-c", "copy", "-movflags", "+faststart"]).arg(&target);
            let result = run(c);
            let _ = fs::remove_file(&list);
            result.map(|()| target)
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.buffer);
    }
}

/// The newest finished segments, oldest first. The very newest is still being written.
fn newest_parts(folder: &Path, count: usize) -> Vec<PathBuf> {
    let mut parts: Vec<_> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "ts"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    parts.sort();
    parts.pop();
    let skip = parts.len().saturating_sub(count);
    parts.into_iter().skip(skip).map(|p| p.1).collect()
}

fn safe_name(label: &str) -> String {
    let clean: String = label.chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).take(60).collect();
    let clean = clean.trim();
    if clean.is_empty() { "Clip".into() } else { clean.into() }
}

type Queue = Arc<Mutex<VecDeque<[f32; 2]>>>;

struct Feed {
    queue: Queue,
    resampler: Resampler,
}

fn listen(mic: bool, peak: Arc<AtomicU32>) -> Option<(cpal::Stream, Feed)> {
    let host = cpal::default_host();
    let (device, cfg) = if mic {
        let d = host.default_input_device()?;
        let c = d.default_input_config().ok()?;
        (d, c)
    } else {
        let d = host.default_output_device()?;
        let c = d.default_output_config().ok()?;
        (d, c)
    };
    if cfg.sample_format() != cpal::SampleFormat::F32 {
        return None;
    }
    let queue = Queue::default();
    let (q, channels, rate) = (queue.clone(), cfg.channels() as usize, cfg.sample_rate());
    let stream = device
        .build_input_stream(
            cfg.config(),
            move |data: &[f32], _: &cpal::InputCallbackInfo| {
                if mic {
                    let loudest = data.iter().fold(f32::from_bits(peak.load(Ordering::Relaxed)), |m, v| m.max(v.abs()));
                    peak.store(loudest.to_bits(), Ordering::Relaxed);
                }
                let mut q = q.lock().unwrap();
                to_stereo(data, channels, |f| q.push_back(f));
                // At most a quarter second may wait, which keeps sound and picture together.
                let extra = q.len().saturating_sub(rate as usize / 4);
                q.drain(..extra);
            },
            |_| {},
            None,
        )
        .ok()?;
    stream.play().ok()?;
    Some((stream, Feed { queue, resampler: Resampler::new(rate, SOUND_RATE) }))
}

/// Windows sends nothing while the PC is silent, so fill gaps to stay in sync.
fn feed_sound(mut pipe: impl Write, mut feeds: Vec<Feed>, running: Arc<AtomicBool>) {
    let start = Instant::now();
    let mut sent = 0u64;
    let mut mix: Vec<[f32; 2]> = Vec::new();
    while running.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(20));
        let due = (start.elapsed().as_secs_f64() * f64::from(SOUND_RATE)) as u64;
        mix.clear();
        mix.resize((due - sent) as usize, [0.0; 2]);
        for feed in &mut feeds {
            let mut q = feed.queue.lock().unwrap();
            for out in &mut mix {
                let frame = feed.resampler.next(|| q.pop_front().unwrap_or_default());
                out[0] += frame[0];
                out[1] += frame[1];
            }
        }
        sent = due;
        let bytes: Vec<u8> = mix.iter().flatten().flat_map(|v| v.clamp(-1.0, 1.0).to_le_bytes()).collect();
        if pipe.write_all(&bytes).is_err() {
            return;
        }
    }
}

#[derive(Clone, Debug)]
pub struct Clip {
    pub path: PathBuf,
    pub name: String,
    pub bytes: u64,
    pub saved: SystemTime,
}

pub fn gallery(folder: &Path) -> Vec<Clip> {
    let mut clips: Vec<Clip> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "mp4"))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            let path = e.path();
            let name = path.file_stem()?.to_string_lossy().into_owned();
            Some(Clip { name, bytes: meta.len(), saved: meta.modified().ok()?, path })
        })
        .collect();
    clips.sort_by_key(|c| std::cmp::Reverse(c.saved));
    clips
}

/// Writes a trimmed copy beside the original, which is left as it was.
pub fn trim(clip: &Path, from: f32, to: f32) -> Result<PathBuf, String> {
    if !(from >= 0.0 && to > from) {
        return Err("The end has to come after the start.".into());
    }
    let stem = clip.file_stem().unwrap_or_default().to_string_lossy();
    let target = (1..)
        .map(|n| clip.with_file_name(format!("{stem} trim {n}.mp4")))
        .find(|p| !p.exists())
        .expect("an unused name exists");
    let mut c = ffmpeg();
    c.args(["-ss", &from.to_string(), "-i"]).arg(clip).args(["-t", &(to - from).to_string()]);
    c.args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-c:a", "aac"]).arg(&target);
    run(c).map(|()| target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rustlemix-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn labels_cannot_escape_the_folder() {
        assert_eq!(safe_name("..\\..\\evil: win?"), "evil win");
        assert_eq!(safe_name("***"), "Clip");
    }

    #[test]
    fn newest_segments_come_back_in_order_without_the_open_one() {
        let dir = temp("parts");
        for i in [3, 4, 0, 1, 2] {
            fs::write(dir.join(format!("part{i:04}.ts")), "x").unwrap();
            std::thread::sleep(Duration::from_millis(15));
        }
        let names: Vec<_> =
            newest_parts(&dir, 3).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(names, ["part0004.ts", "part0000.ts", "part0001.ts"]);
    }

    #[test]
    fn trim_keeps_the_original() {
        let dir = temp("trim");
        let source = dir.join("a.mp4");
        let mut c = ffmpeg();
        c.args(["-f", "lavfi", "-i", "testsrc=d=3:s=320x240:r=30"]).arg(&source);
        run(c).unwrap();
        let before = fs::read(&source).unwrap();
        let cut = trim(&source, 0.5, 1.5).unwrap();
        assert!(cut.exists() && cut != source);
        assert_eq!(fs::read(&source).unwrap(), before);
        assert!(trim(&source, 2.0, 1.0).is_err());
        assert_eq!(gallery(&dir).len(), 2);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Records the real screen, so it only runs when asked for: cargo test -- --ignored
    #[test]
    #[ignore]
    fn records_and_saves_the_screen() {
        let dir = temp("live");
        let settings = ClipSettings { seconds: 10, folder: dir.clone(), ..Default::default() };
        let mut recorder = Recorder::start(&settings).unwrap();
        std::thread::sleep(Duration::from_secs(16));
        assert!(recorder.alive(), "ffmpeg stopped early");
        let clip = recorder.save_job("Live test")().unwrap();
        let buffer = recorder.buffer.clone();
        drop(recorder);
        let probe = Command::new("ffprobe")
            .args(["-v", "error", "-show_entries", "stream=codec_name,height:format=duration", "-of", "csv=p=0"])
            .arg(&clip)
            .output()
            .unwrap();
        let info = String::from_utf8_lossy(&probe.stdout).into_owned();
        println!("encoder {} -> {info}", pick_encoder());
        let secs: f32 = info.lines().last().unwrap().trim().parse().unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert!(!buffer.exists());
        assert!(info.contains("h264,1080") && info.contains("aac"), "{info}");
        assert!((8.0..=12.0).contains(&secs), "{info}");
    }
}
