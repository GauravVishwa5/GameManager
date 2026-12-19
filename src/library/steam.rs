use crate::library::pick_best_exe;
use crate::models::{GameCategory, GameEntry, GameSource};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};
use winreg::RegKey;

pub fn discover_steam_games() -> Vec<GameEntry> {
    let mut found = Vec::new();
    let mut lib_roots: HashSet<PathBuf> = HashSet::new();

    if let Some(root) = find_steam_root() {
        lib_roots.insert(root.clone());
        let vdf = root.join("steamapps").join("libraryfolders.vdf");
        if let Ok(text) = fs::read_to_string(&vdf) {
            for path_str in parse_vdf_paths(&text) {
                let p = PathBuf::from(path_str);
                if p.is_dir() {
                    lib_roots.insert(p);
                }
            }
        }
    }

    // Fallback common Steam library paths across drives
    for drive in ['C', 'D', 'E', 'F', 'G'] {
        let p = PathBuf::from(format!(r"{drive}:\SteamLibrary"));
        if p.join("steamapps").is_dir() {
            lib_roots.insert(p);
        }
    }

    let mut seen_app_ids = HashSet::new();
    for root in lib_roots {
        let steamapps = root.join("steamapps");
        let Ok(entries) = fs::read_dir(&steamapps) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let fname = entry.file_name().to_string_lossy().to_lowercase();
            if !(fname.starts_with("appmanifest_") && fname.ends_with(".acf")) {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let Some((appid, name, install_dir_name)) = parse_app_manifest(&text) else {
                continue;
            };
            // Skip Steamworks Common Redistributables and Proton/Runtime tools
            let lower = name.to_lowercase();
            if appid == "228980"
                || lower.contains("steamworks")
                || lower.contains("proton ")
                || lower.contains("steam linux runtime")
            {
                continue;
            }
            if !seen_app_ids.insert(appid.clone()) {
                continue;
            }

            let install_path = steamapps.join("common").join(&install_dir_name);
            if !install_path.is_dir() {
                continue;
            }
            let Some(exe) = pick_best_exe(&install_path, &name) else {
                continue;
            };

            let id = format!("steam_{appid}");
            found.push(GameEntry {
                id,
                name,
                exe_path: exe.to_string_lossy().to_string(),
                working_dir: exe
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| install_path.to_string_lossy().to_string()),
                args: String::new(),
                category: GameCategory::PcGame,
                config_path: None,
                cover_path: None,
                watch_process_name: exe.file_name().map(|n| n.to_string_lossy().to_string()),
                playtime_seconds: 0,
                last_played_ts: None,
                launch_count: 0,
                is_favorite: false,
                collections: vec!["Steam".to_string()],
                source: GameSource::Steam,
                install_dir: Some(install_path.to_string_lossy().to_string()),
                store_app_id: Some(appid),
            });
        }
    }

    found
}

fn find_steam_root() -> Option<PathBuf> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(key) = hkcu.open_subkey_with_flags(r"Software\Valve\Steam", KEY_READ) {
        if let Ok(path) = key.get_value::<String, _>("SteamPath") {
            let p = PathBuf::from(path.replace('/', "\\"));
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    for sub in [
        r"SOFTWARE\WOW6432Node\Valve\Steam",
        r"SOFTWARE\Valve\Steam",
    ] {
        if let Ok(key) = hklm.open_subkey_with_flags(sub, KEY_READ) {
            if let Ok(path) = key.get_value::<String, _>("InstallPath") {
                let p = PathBuf::from(path);
                if p.is_dir() {
                    return Some(p);
                }
            }
        }
    }
    let default = Path::new(r"C:\Program Files (x86)\Steam");
    if default.is_dir() {
        Some(default.to_path_buf())
    } else {
        None
    }
}

pub fn parse_vdf_paths(text: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for line in text.lines() {
        let tokens = extract_quoted_tokens(line);
        for pair in tokens.windows(2) {
            if pair[0].eq_ignore_ascii_case("path") {
                paths.push(pair[1].replace("\\\\", "\\"));
            }
        }
    }
    paths
}

pub fn parse_app_manifest(text: &str) -> Option<(String, String, String)> {
    let mut appid = None;
    let mut name = None;
    let mut installdir = None;

    for line in text.lines() {
        let tokens = extract_quoted_tokens(line);
        if tokens.len() >= 2 {
            match tokens[0].to_lowercase().as_str() {
                "appid" => appid = Some(tokens[1].clone()),
                "name" => name = Some(tokens[1].clone()),
                "installdir" => installdir = Some(tokens[1].clone()),
                _ => {}
            }
        }
    }
    Some((appid?, name?, installdir?))
}

fn extract_quoted_tokens(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            let mut s = String::new();
            while let Some(inner) = chars.next() {
                if inner == '\\' {
                    if let Some(escaped) = chars.next() {
                        s.push(escaped);
                    }
                } else if inner == '"' {
                    break;
                } else {
                    s.push(inner);
                }
            }
            out.push(s);
        }
    }
    out
}
