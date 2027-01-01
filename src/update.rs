//! Finds, checks and installs new versions from the project's GitHub releases.
//! Nothing about the computer or the user is sent: the only requests are for a
//! small public file that names the newest version, and then the program itself.

use crate::system::{self, ASSET, get, sha256};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const HOME: &str = "https://github.com/Akira-official/RustleMix";
/// A small file attached to every release. GitHub limits how often its API may
/// be asked from one internet connection, but not how often this may be read.
const LATEST: &str = "https://github.com/Akira-official/RustleMix/releases/latest/download/update.json";
const BIGGEST: usize = 200 << 20;

/// A newer version that is ready to download.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub size: usize,
    url: String,
    sha256: String,
}

#[derive(Deserialize)]
struct Listing {
    version: String,
    #[serde(default)]
    notes: String,
    files: BTreeMap<String, Entry>,
}

#[derive(Deserialize)]
struct Entry {
    size: usize,
    sha256: String,
}

/// "1.2.3" as numbers. Test versions such as "1.2.3-beta" are not offered.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.split('.').map(|p| p.parse().ok());
    let all = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(all)
}

/// Look for a version newer than this one.
pub fn check() -> Result<Option<Release>, String> {
    match get(LATEST, 2 << 20, |_| {}) {
        Ok(text) => read(&text, VERSION),
        // Nothing has been published yet.
        Err(Problem::Status(404)) => Ok(None),
        Err(e) => Err(e.say()),
    }
}

fn read(text: &[u8], mine: &str) -> Result<Option<Release>, String> {
    let odd = |_| "GitHub sent an answer RustleMix could not read.".to_owned();
    let listing: Listing = serde_json::from_slice(text).map_err(odd)?;
    if numbers(&listing.version) <= numbers(mine) {
        return Ok(None);
    }
    // A version may come out for one system only.
    let Some(file) = listing.files.get(ASSET) else { return Ok(None) };
    if file.sha256.len() != 64 || file.size > BIGGEST {
        return Err("The new version could not be checked, so it was not offered.".into());
    }
    Ok(Some(Release {
        url: format!("{HOME}/releases/download/v{}/{ASSET}", listing.version),
        notes: plain(&listing.notes),
        size: file.size,
        sha256: file.sha256.to_lowercase(),
        version: listing.version,
    }))
}

/// Release notes without their formatting marks, kept short.
fn plain(notes: &str) -> String {
    let lines = notes.lines().map(|l| l.trim().trim_start_matches('#').trim().replace("**", "").replace('`', ""));
    let lines: Vec<String> = lines.filter(|l| !l.is_empty()).take(14).map(|l| l.chars().take(200).collect()).collect();
    lines.join("\n")
}

/// Download beside the running program and make sure the file is the one
/// GitHub lists. `done` counts up to 1000.
pub fn download(release: &Release, exe: &Path, done: &AtomicU32) -> Result<PathBuf, String> {
    let bytes = get(&release.url, release.size, |so_far| {
        done.store((so_far as u64 * 1000 / release.size.max(1) as u64) as u32, Ordering::Relaxed);
    })
    .map_err(Problem::say)?;
    if bytes.len() != release.size || !bytes.starts_with(system::PROGRAM_START) || sha256(&bytes) != release.sha256 {
        return Err("The download was damaged, so nothing was changed. Try again.".into());
    }
    let fresh = beside(exe, "new");
    std::fs::write(&fresh, bytes).and_then(|()| system::make_runnable(&fresh)).map_err(|e| format!("RustleMix cannot save in its own folder: {e}"))?;
    Ok(fresh)
}

/// "RustleMix.exe" -> "RustleMix.old.exe", or the same with no ending.
fn beside(exe: &Path, word: &str) -> PathBuf {
    match exe.extension() {
        Some(end) if end == "exe" => exe.with_extension(format!("{word}.exe")),
        _ => exe.with_file_name(format!("{}.{word}", exe.file_name().unwrap_or_default().to_string_lossy())),
    }
}

/// Put the new program in the old one's place. A running program
/// can be renamed, so the old one stays beside it until the new one has opened.
pub fn swap(exe: &Path, fresh: &Path) -> Result<(), String> {
    let old = beside(exe, "old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).map_err(|e| format!("The update could not be put in place: {e}"))?;
    std::fs::rename(fresh, exe).map_err(|e| {
        let _ = std::fs::rename(&old, exe);
        format!("The update could not be put in place: {e}")
    })
}

/// Open the new version, which waits for this one to close. If it will not
/// open, the old version goes back.
pub fn reopen(exe: &Path) -> Result<(), String> {
    let started = std::process::Command::new(exe).args(["--after", &std::process::id().to_string()]).spawn();
    started.map(|_| ()).map_err(|e| {
        let _ = swap_back(exe);
        format!("The new version would not open, so the old one was kept: {e}")
    })
}

fn swap_back(exe: &Path) -> std::io::Result<()> {
    std::fs::remove_file(exe)?;
    std::fs::rename(beside(exe, "old"), exe)
}

/// Delete what an update left behind. The old version may still be closing.
pub fn tidy() {
    let Ok(exe) = std::env::current_exe() else { return };
    let old = beside(&exe, "old");
    if old.exists() {
        std::thread::spawn(move || {
            for _ in 0..20 {
                if std::fs::remove_file(&old).is_ok() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        });
    }
}

#[derive(Debug)]
pub enum Problem {
    Status(u32),
    Offline(String),
    TooBig,
}

impl Problem {
    fn say(self) -> String {
        match self {
            Problem::Status(403 | 429) => "GitHub is limiting requests right now. Try again in an hour.".into(),
            Problem::Status(code) => format!("GitHub answered with error {code}. Try again later."),
            Problem::Offline(code) => format!("Could not reach GitHub. Check your internet connection ({code})."),
            Problem::TooBig => "The file was larger than expected, so it was not used.".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(version: &str, sha256: &str, file: &str) -> Vec<u8> {
        serde_json::json!({"version": version, "notes": "## New\n\n- **Faster** `mic`", "files": {file: {"size": 5, "sha256": sha256}}}).to_string().into_bytes()
    }

    #[test]
    fn only_newer_versions_for_this_system_are_offered() {
        let sum = "A".repeat(64);
        let found = read(&listing("1.10.0", &sum, ASSET), "1.9.3").unwrap().unwrap();
        assert_eq!((found.version.as_str(), found.notes.as_str()), ("1.10.0", "New\n- Faster mic"));
        assert_eq!(found.url, format!("https://github.com/Akira-official/RustleMix/releases/download/v1.10.0/{ASSET}"));
        for version in ["1.9.3", "1.9.2", "0.99.0", "2.0.0-beta", "../../x", "nightly"] {
            assert_eq!(read(&listing(version, &sum, ASSET), "1.9.3"), Ok(None), "{version}");
        }
        assert_eq!(read(&listing("9.0.0", &sum, "another system"), "1.0.0"), Ok(None));
    }

    #[test]
    fn a_version_that_cannot_be_checked_is_refused() {
        assert!(read(&listing("2.0.0", "", ASSET), "1.0.0").is_err());
        assert!(read(b"<html>", "1.0.0").is_err());
    }

    #[test]
    fn the_checksum_matches_the_published_test_value() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn a_swap_keeps_the_old_version_until_it_is_safe() {
        let dir = std::env::temp_dir().join(format!("rustlemix-swap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (exe, fresh) = (dir.join("RustleMix.exe"), dir.join("RustleMix.new.exe"));
        let text = |p: &Path| std::fs::read_to_string(p).unwrap();
        std::fs::write(&exe, "one").unwrap();
        assert!(swap(&exe, &fresh).is_err(), "there is nothing to install");
        assert_eq!(text(&exe), "one", "a failed swap must leave the old program in place");
        std::fs::write(&fresh, "two").unwrap();
        swap(&exe, &fresh).unwrap();
        assert_eq!((text(&exe).as_str(), text(&dir.join("RustleMix.old.exe")).as_str()), ("two", "one"));
        swap_back(&exe).unwrap();
        assert_eq!(text(&exe), "one");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "uses the internet"]
    fn the_published_version_installs_over_an_older_one() {
        let newest = read(&get(LATEST, 2 << 20, |_| {}).unwrap(), "0.0.1").unwrap().unwrap();
        println!("{newest:?}");
        let folder = std::env::temp_dir().join("rustlemix-real-update");
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let exe = folder.join(ASSET);
        std::fs::write(&exe, "old").unwrap();
        let fresh = download(&newest, &exe, &AtomicU32::new(0)).unwrap();
        swap(&exe, &fresh).unwrap();
        assert_eq!(sha256(&std::fs::read(&exe).unwrap()), newest.sha256);
        // The new program runs: with no RustleMix to wait for, this only tidies up.
        let home = folder.join("settings");
        assert!(system::quiet(&exe).args(["--guard", "4294967294"]).env("RUSTLEMIX_HOME", home).status().unwrap().success());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
