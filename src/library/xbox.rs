use crate::library::pick_best_exe;
use crate::models::{GameCategory, GameEntry, GameSource};
use std::fs;
use std::path::{Path, PathBuf};

/// Discovers Xbox PC / Microsoft Store games installed in accessible `XboxGames` folders
/// by parsing `MicrosoftGame.Config` XML manifests.
/// Note: UWP titles locked inside protected `WindowsApps` directories without user read ACLs
/// are skipped gracefully.
pub fn discover_xbox_games() -> Vec<GameEntry> {
    let mut found = Vec::new();
    for drive in ['C', 'D', 'E', 'F', 'G'] {
        let root = PathBuf::from(format!(r"{drive}:\XboxGames"));
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let game_dir = entry.path();
            if !game_dir.is_dir() {
                continue;
            }
            let content_dir = if game_dir.join("Content").is_dir() {
                game_dir.join("Content")
            } else {
                game_dir.clone()
            };

            let folder_name = entry.file_name().to_string_lossy().to_string();
            let config_xml = content_dir.join("MicrosoftGame.Config");
            let (name, rel_exe) = if let Ok(xml) = fs::read_to_string(&config_xml) {
                parse_microsoft_game_config(&xml, &folder_name)
            } else {
                (folder_name.clone(), None)
            };

            let exe = rel_exe
                .map(|r| content_dir.join(r))
                .filter(|p| p.is_file())
                .or_else(|| pick_best_exe(&content_dir, &name));

            let Some(exe_path) = exe else {
                continue;
            };

            let slug: String = name
                .to_lowercase()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect();

            found.push(GameEntry {
                id: format!("xbox_{slug}"),
                name,
                exe_path: exe_path.to_string_lossy().to_string(),
                working_dir: exe_path
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| content_dir.to_string_lossy().to_string()),
                args: String::new(),
                category: GameCategory::PcGame,
                config_path: None,
                cover_path: None,
                watch_process_name: exe_path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string()),
                playtime_seconds: 0,
                last_played_ts: None,
                launch_count: 0,
                is_favorite: false,
                collections: vec!["Xbox".to_string()],
                source: GameSource::Xbox,
                install_dir: Some(game_dir.to_string_lossy().to_string()),
                store_app_id: None,
            });
        }
    }
    found
}

fn parse_microsoft_game_config(xml: &str, fallback_name: &str) -> (String, Option<String>) {
    let display_name = extract_xml_attr(xml, "DefaultDisplayName")
        .or_else(|| extract_xml_attr(xml, "DisplayName"))
        .filter(|s| !s.starts_with("ms-resource:") && !s.trim().is_empty())
        .unwrap_or_else(|| fallback_name.to_string());

    let exe_name = extract_xml_attr(xml, "Name")
        .filter(|s| s.to_lowercase().ends_with(".exe"));

    (display_name, exe_name)
}

fn extract_xml_attr(xml: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let start = xml.find(&needle)? + needle.len();
    let rest = &xml[start..];
    let end = rest.find('"')?;
    let val = rest[..end].trim();
    if val.is_empty() {
        None
    } else {
        Some(Path::new(val).to_string_lossy().to_string())
    }
}
