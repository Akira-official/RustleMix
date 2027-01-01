//! Finds installed games from Steam and Epic, and spots which one is running.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

use crate::system::{epic_manifests, process_paths, steam_root};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Game {
    pub name: String,
    pub folder: PathBuf,
    pub store: String,
}

pub fn find_all() -> Vec<Game> {
    let mut games = steam_root().map(|r| steam(&r)).unwrap_or_default();
    games.extend(epic(&epic_manifests()));
    games.sort_by_key(|g| g.name.to_lowercase());
    games.dedup_by(|a, b| a.folder == b.folder);
    games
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
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase().replace('\\', "/"));
    lower(exe).starts_with(lower(folder))
}

/// The first listed game that has a process running from its folder.
pub fn running(games: &[Game]) -> Option<Game> {
    let paths = process_paths();
    games.iter().find(|g| paths.iter().any(|p| inside(p, &g.folder))).cloned()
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
