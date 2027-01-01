//! Finds, checks and installs new versions from the project's GitHub releases.
//! Nothing about the computer or the user is sent: the only request is for the
//! public release list, and then the file itself.

use serde::Deserialize;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::core::{HSTRING, PCWSTR, w};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const HOME: &str = "https://github.com/Akira-official/RustleMix";
const LATEST: &str = "https://api.github.com/repos/Akira-official/RustleMix/releases/latest";
const ASSET: &str = "RustleMix.exe";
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
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: usize,
    #[serde(default)]
    digest: Option<String>,
    browser_download_url: String,
}

/// "v1.2.3" as numbers. Test versions such as "1.2.3-beta" are not offered.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.trim().trim_start_matches('v').split('.').map(|p| p.parse().ok());
    let all = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(all)
}

/// Look for a version newer than this one.
pub fn check() -> Result<Option<Release>, String> {
    match get(LATEST, 2 << 20, |_| {}) {
        Ok(text) => read(&text, VERSION),
        // No release has been published yet.
        Err(Problem::Status(404)) => Ok(None),
        Err(e) => Err(e.say()),
    }
}

fn read(text: &[u8], mine: &str) -> Result<Option<Release>, String> {
    let odd = |_| "GitHub sent an answer RustleMix could not read.".to_owned();
    let listing: Listing = serde_json::from_slice(text).map_err(odd)?;
    if numbers(&listing.tag_name) <= numbers(mine) {
        return Ok(None);
    }
    // The release may still be uploading its file.
    let Some(asset) = listing.assets.into_iter().find(|a| a.name == ASSET) else { return Ok(None) };
    let sha256 = asset.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")).unwrap_or_default().to_lowercase();
    let trusted = asset.browser_download_url.starts_with(&format!("{HOME}/releases/download/"));
    if sha256.len() != 64 || !trusted || asset.size > BIGGEST {
        return Err("The new version could not be checked, so it was not offered.".into());
    }
    Ok(Some(Release {
        version: listing.tag_name.trim_start_matches('v').to_owned(),
        notes: plain(&listing.body.unwrap_or_default()),
        size: asset.size,
        url: asset.browser_download_url,
        sha256,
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
    if bytes.len() != release.size || !bytes.starts_with(b"MZ") || sha256(&bytes) != release.sha256 {
        return Err("The download was damaged, so nothing was changed. Try again.".into());
    }
    let fresh = exe.with_extension("new.exe");
    std::fs::write(&fresh, bytes).map_err(|e| format!("RustleMix cannot save in its own folder: {e}"))?;
    Ok(fresh)
}

/// Put the new program in the old one's place. Windows lets a running program
/// be renamed, so the old one stays beside it until the new one has opened.
pub fn swap(exe: &Path, fresh: &Path) -> Result<(), String> {
    let old = exe.with_extension("old.exe");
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
    std::fs::rename(exe.with_extension("old.exe"), exe)
}

/// Delete what an update left behind. The old version may still be closing.
pub fn tidy() {
    let Ok(exe) = std::env::current_exe() else { return };
    let old = exe.with_extension("old.exe");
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

fn sha256(bytes: &[u8]) -> String {
    let mut hash = [0u8; 32];
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut hash) };
    if status.is_err() {
        return String::new();
    }
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Debug)]
enum Problem {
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

impl From<windows::core::Error> for Problem {
    fn from(e: windows::core::Error) -> Self {
        Problem::Offline(format!("code {}", e.code().0 & 0xFFFF))
    }
}

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Result<Self, Problem> {
        if raw.is_null() { Err(windows::core::Error::from_thread().into()) } else { Ok(Handle(raw)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// Fetch over HTTPS with Windows' own client, which checks the certificate,
/// uses the system proxy and never follows a link to an unencrypted address.
fn get(url: &str, limit: usize, mut so_far: impl FnMut(usize)) -> Result<Vec<u8>, Problem> {
    let (host, path) = url.strip_prefix("https://").and_then(|u| u.split_once('/')).ok_or(Problem::Offline("bad address".into()))?;
    let (host, path) = (HSTRING::from(host), HSTRING::from(format!("/{path}")));
    let agent = HSTRING::from(format!("RustleMix/{VERSION}"));
    let none = PCWSTR::null();
    unsafe {
        let session = Handle::new(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, none, none, 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000)?;
        let server = Handle::new(WinHttpConnect(session.0, &host, 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(server.0, w!("GET"), &path, none, none, std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let (mut status, mut size) = (0u32, 4u32);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        WinHttpQueryHeaders(request.0, what, none, Some((&raw mut status).cast()), &mut size, std::ptr::null_mut())?;
        if status != 200 {
            return Err(Problem::Status(status));
        }
        let (mut all, mut part) = (Vec::new(), vec![0u8; 64 << 10]);
        loop {
            let mut read = 0;
            WinHttpReadData(request.0, part.as_mut_ptr().cast(), part.len() as u32, &mut read)?;
            if read == 0 {
                return Ok(all);
            }
            all.extend_from_slice(&part[..read as usize]);
            if all.len() > limit {
                return Err(Problem::TooBig);
            }
            so_far(all.len());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(tag: &str, digest: &str, url: &str) -> Vec<u8> {
        format!(r###"{{"tag_name":"{tag}","body":"## New\n\n- **Faster** `mic`","assets":[{{"name":"LICENSE","size":1,"digest":null,"browser_download_url":"x"}},{{"name":"{ASSET}","size":5,"digest":"{digest}","browser_download_url":"{url}"}}]}}"###).into_bytes()
    }

    #[test]
    fn only_newer_finished_versions_are_offered() {
        let (digest, url) = (format!("sha256:{}", "A".repeat(64)), format!("{HOME}/releases/download/v1.10.0/{ASSET}"));
        let found = read(&listing("v1.10.0", &digest, &url), "1.9.3").unwrap().unwrap();
        assert_eq!((found.version.as_str(), found.notes.as_str()), ("1.10.0", "New\n- Faster mic"));
        for tag in ["v1.9.3", "v1.9.2", "v0.99.0", "v2.0.0-beta", "nightly"] {
            assert_eq!(read(&listing(tag, &digest, &url), "1.9.3"), Ok(None), "{tag}");
        }
        assert_eq!(read(br#"{"tag_name":"v9.0.0","assets":[]}"#, "1.0.0"), Ok(None));
    }

    #[test]
    fn a_version_that_cannot_be_checked_is_refused() {
        let (digest, url) = (format!("sha256:{}", "a".repeat(64)), format!("{HOME}/releases/download/v2.0.0/{ASSET}"));
        assert!(read(&listing("v2.0.0", "", &url), "1.0.0").is_err());
        assert!(read(&listing("v2.0.0", &digest, "https://example.com/RustleMix.exe"), "1.0.0").is_err());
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
    fn github_answers() {
        println!("{:?}", check().unwrap());
    }
}
