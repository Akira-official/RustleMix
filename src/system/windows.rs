//! Everything RustleMix asks of Windows besides sound.

use crate::settings::Action;
use crate::update::{Problem, VERSION};
use std::ffi::{OsStr, c_void};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::channel;
use ::windows::Win32::Foundation::{CloseHandle, LPARAM, WPARAM};
use ::windows::Win32::Networking::WinHttp::*;
use ::windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use ::windows::Win32::System::Diagnostics::ToolHelp::*;
use ::windows::Win32::System::Registry::*;
use ::windows::Win32::System::Threading::*;
use ::windows::Win32::UI::Input::KeyboardAndMouse::*;
use ::windows::Win32::UI::WindowsAndMessaging::*;
use ::windows::core::{HSTRING, PCWSTR, PWSTR, w};

pub const NAME: &str = "Windows";
/// The file the updater looks for in a release.
pub const ASSET: &str = "RustleMix.exe";
pub const PROGRAM_START: &[u8] = b"MZ";
/// Regular, strong and display fonts that come with Windows, so none are shipped.
pub const FONTS: [&[&str]; 3] = [&["segoeui.ttf"], &["seguisb.ttf"], &["bahnschrift.ttf"]];

pub fn font(file: &str) -> Option<Vec<u8>> {
    let folder = PathBuf::from(std::env::var_os("WINDIR").unwrap_or("C:\\Windows".into())).join("Fonts");
    std::fs::read(folder.join(file)).ok()
}

pub fn settings_folder() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("RustleMix")
}

pub fn videos() -> PathBuf {
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join("Videos")
}

/// A program that never flashes a console window.
pub fn quiet(program: impl AsRef<OsStr>) -> Command {
    const NO_WINDOW: u32 = 0x0800_0000;
    let mut c = Command::new(program);
    c.creation_flags(NO_WINDOW);
    c
}

/// Open a folder, file or web page in the program Windows uses for it.
pub fn open(path: &Path) {
    let _ = Command::new("explorer").arg(path).spawn();
}

/// What ffmpeg should read to record a monitor.
pub fn screen(monitor: u32, fps: u32) -> Result<Vec<String>, String> {
    let grab = format!("ddagrab=output_idx={monitor}:framerate={fps},hwdownload,format=bgra");
    Ok(["-f", "lavfi", "-i", &grab].map(str::to_owned).to_vec())
}

pub fn free_bytes(folder: &Path) -> Option<u64> {
    use ::windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut free = 0;
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(folder), Some(&mut free), None, None).ok()? };
    Some(free)
}

pub fn epic_manifests() -> PathBuf {
    std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_default().join("Epic/EpicGamesLauncher/Data/Manifests")
}

/// Nothing to do: only Linux marks files as programs.
pub fn make_runnable(_: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Windows has its own switch for animations, and it always wins.
pub fn allows_motion() -> bool {
    let mut on = ::windows::core::BOOL(1);
    let read = unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0))
    };
    read.is_err() || on.as_bool()
}

/// Wait for another RustleMix to end, for at most `limit` milliseconds.
pub fn wait_for(pid: u32, limit: u32) {
    unsafe {
        if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(process, limit);
        }
    }
}

pub fn steam_root() -> Option<PathBuf> {
    let mut text = [0u16; 512];
    let mut size = size_of_val(&text) as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from("Software\\Valve\\Steam"),
            &HSTRING::from("SteamPath"),
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    Some(String::from_utf16_lossy(&text[..(size as usize / 2).saturating_sub(1)]).into())
}

/// The program file of every running process that can be read.
pub fn process_paths() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return paths;
        };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            if let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, entry.th32ProcessID) {
                let mut text = [0u16; 1024];
                let mut len = text.len() as u32;
                if QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(text.as_mut_ptr()), &mut len).is_ok() {
                    paths.push(String::from_utf16_lossy(&text[..len as usize]).into());
                }
                let _ = CloseHandle(process);
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    paths
}

/// Global hotkeys, held until this is dropped.
pub struct Keys {
    thread: u32,
}

impl Keys {
    /// Each letter goes with Ctrl and Alt. `heard` returns false to stop.
    pub fn listen(wanted: Vec<(Action, char)>, heard: impl Fn(Action) -> bool + Send + 'static) -> (Keys, Vec<char>) {
        let (ready, started) = channel();
        std::thread::spawn(move || unsafe {
            let mut refused = Vec::new();
            for (action, key) in &wanted {
                let mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
                if RegisterHotKey(None, *action as i32, mods, key.to_ascii_uppercase() as u32).is_err() {
                    refused.push(*key);
                }
            }
            let _ = ready.send((GetCurrentThreadId(), refused));
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                let hit = wanted.iter().find(|(a, _)| msg.message == WM_HOTKEY && *a as usize == msg.wParam.0);
                if hit.is_some_and(|(a, _)| !heard(*a)) {
                    break;
                }
            }
            for (action, _) in wanted {
                let _ = UnregisterHotKey(None, action as i32);
            }
        });
        let (thread, refused) = started.recv().unwrap_or_default();
        (Keys { thread }, refused)
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

const RUN_ONCE_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\RunOnce";

pub fn starts_by_itself() -> bool {
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN_KEY), &HSTRING::from("RustleMix"), RRF_RT_REG_SZ, None, None, None)
            .is_ok()
    }
}

pub fn set_starts_by_itself(on: bool) -> Result<(), String> {
    run_entry(RUN_KEY, "--background", on)
}

/// Ask Windows to run the repair once at the next sign-in. This covers a
/// power cut or restart while the outputs are changed.
pub fn repair_after_restart(on: bool) -> Result<(), String> {
    run_entry(RUN_ONCE_KEY, "--repair", on)
}

pub(super) fn guard() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = quiet(exe).args(["--guard", &std::process::id().to_string()]).spawn();
    }
}

fn run_entry(key: &str, argument: &str, on: bool) -> Result<(), String> {
    let (key, name) = (HSTRING::from(key), HSTRING::from("RustleMix"));
    let result = unsafe {
        if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let text: Vec<u16> = format!("\"{}\" {argument}\0", exe.display()).encode_utf16().collect();
            RegSetKeyValueW(HKEY_CURRENT_USER, &key, &name, REG_SZ.0, Some(text.as_ptr().cast()), (text.len() * 2) as u32)
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, &name)
        }
    };
    result.ok().map_err(|e| e.message())
}

pub fn sha256(bytes: &[u8]) -> String {
    let mut hash = [0u8; 32];
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut hash) };
    if status.is_err() {
        return String::new();
    }
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

impl From<::windows::core::Error> for Problem {
    fn from(e: ::windows::core::Error) -> Self {
        Problem::Offline(format!("code {}", e.code().0 & 0xFFFF))
    }
}

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Result<Self, Problem> {
        if raw.is_null() { Err(::windows::core::Error::from_thread().into()) } else { Ok(Handle(raw)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// Fetch over HTTPS with Windows' own client, which checks the certificate,
/// uses the system proxy and never follows a link to an unencrypted address.
pub fn get(url: &str, limit: usize, mut so_far: impl FnMut(usize)) -> Result<Vec<u8>, Problem> {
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
