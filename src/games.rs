//! Finds installed games from Steam and Epic, and spots which one is running.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::Threading::*;
use windows::core::{HSTRING, PWSTR};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Game {
    pub name: String,
    pub folder: PathBuf,
    pub store: String,
}

pub fn find_all() -> Vec<Game> {
    let mut games = steam_root().map(|r| steam(&r)).unwrap_or_default();
    let data = std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_default();
    games.extend(epic(&data.join("Epic/EpicGamesLauncher/Data/Manifests")));
    games.sort_by_key(|g| g.name.to_lowercase());
    games.dedup_by(|a, b| a.folder == b.folder);
    games
}

fn steam_root() -> Option<PathBuf> {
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

/// Values stored under `key` in Valve's `"key"  "value"` text format.
fn vdf_values(text: &str, key: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split('"').skip(1).step_by(2);
            (parts.next()?.eq_ignore_ascii_case(key)).then(|| parts.next())?.map(|v| v.replace("\\\\", "\\"))
        })
        .collect()
}

fn steam(root: &Path) -> Vec<Game> {
    let index = fs::read_to_string(root.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
    let mut games = Vec::new();
    for library in vdf_values(&index, "path") {
        let apps = Path::new(&library).join("steamapps");
        for entry in fs::read_dir(&apps).into_iter().flatten().flatten() {
            if !entry.file_name().to_string_lossy().starts_with("appmanifest_") {
                continue;
            }
            let text = fs::read_to_string(entry.path()).unwrap_or_default();
            let first = |key| vdf_values(&text, key).into_iter().next();
            if let (Some(name), Some(dir)) = (first("name"), first("installdir")) {
                let folder = apps.join("common").join(dir);
                if folder.is_dir() && !name.contains("Redistributable") {
                    games.push(Game { name, folder, store: "Steam".into() });
                }
            }
        }
    }
    games
}

fn epic(manifests: &Path) -> Vec<Game> {
    fs::read_dir(manifests)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "item"))
        .filter_map(|e| {
            let json: serde_json::Value = serde_json::from_str(&fs::read_to_string(e.path()).ok()?).ok()?;
            let folder = PathBuf::from(json["InstallLocation"].as_str()?);
            let name = json["DisplayName"].as_str()?.to_owned();
            folder.is_dir().then_some(Game { name, folder, store: "Epic".into() })
        })
        .collect()
}

fn inside(exe: &Path, folder: &Path) -> bool {
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase().replace('/', "\\"));
    lower(exe).starts_with(lower(folder))
}

/// The first listed game that has a process running from its folder.
pub fn running(games: &[Game]) -> Option<Game> {
    let paths = process_paths();
    games.iter().find(|g| paths.iter().any(|p| inside(p, &g.folder))).cloned()
}

fn process_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_valve_text() {
        let text = "\"0\"\n{\n\t\"path\"\t\t\"D:\\\\Steam Games\"\n\t\"label\"\t\"\"\n}";
        assert_eq!(vdf_values(text, "path"), ["D:\\Steam Games"]);
        assert!(vdf_values(text, "missing").is_empty());
    }

    #[test]
    fn folder_match_needs_whole_names() {
        assert!(inside(Path::new("D:\\Games\\Nova\\bin\\n.exe"), Path::new("d:/games/nova")));
        assert!(!inside(Path::new("D:\\Games\\Nova2\\n.exe"), Path::new("D:\\Games\\Nova")));
    }

    #[test]
    fn sees_this_test_running() {
        let folder = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
        let me = Game { name: "Test".into(), folder, store: "x".into() };
        assert_eq!(running(std::slice::from_ref(&me)), Some(me));
    }
}
