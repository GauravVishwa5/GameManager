use crate::models::{GameCategory, GameEntry, GameSource};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

#[derive(Deserialize)]
struct EpicManifest {
    #[serde(rename = "DisplayName")]
    display_name: Option<String>,
    #[serde(rename = "InstallLocation")]
    install_location: Option<String>,
    #[serde(rename = "LaunchExecutable")]
    launch_executable: Option<String>,
    #[serde(rename = "AppName")]
    app_name: Option<String>,
    #[serde(rename = "bIsIncompleteInstall")]
    is_incomplete: Option<bool>,
}

pub fn discover_epic_games() -> Vec<GameEntry> {
    let mut found = Vec::new();
    let program_data = std::env::var("PROGRAMDATA").unwrap_or_else(|_| r"C:\ProgramData".into());
    let manifests_dir = PathBuf::from(program_data)
        .join("Epic")
        .join("EpicGamesLauncher")
        .join("Data")
        .join("Manifests");

    let Ok(entries) = fs::read_dir(&manifests_dir) else {
        return found;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("item")) {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(item) = serde_json::from_str::<EpicManifest>(&raw) else {
            continue;
        };
        if item.is_incomplete == Some(true) {
            continue;
        }
        let (Some(name), Some(install_loc), Some(launch_exe)) =
            (item.display_name, item.install_location, item.launch_executable)
        else {
            continue;
        };
        if name.trim().is_empty() || launch_exe.trim().is_empty() {
            continue;
        }

        let install_path = PathBuf::from(&install_loc);
        let exe_path = install_path.join(&launch_exe);
        if !exe_path.is_file() {
            continue;
        }
        let app_id = item.app_name.unwrap_or_else(|| {
            name.to_lowercase()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect()
        });

        found.push(GameEntry {
            id: format!("epic_{app_id}"),
            name,
            exe_path: exe_path.to_string_lossy().to_string(),
            working_dir: exe_path
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or(install_loc.clone()),
            args: String::new(),
            category: GameCategory::PcGame,
            config_path: None,
            cover_path: None,
            watch_process_name: exe_path.file_name().map(|n| n.to_string_lossy().to_string()),
            playtime_seconds: 0,
            last_played_ts: None,
            launch_count: 0,
            is_favorite: false,
            collections: vec!["Epic".to_string()],
            source: GameSource::Epic,
            install_dir: Some(install_loc),
            store_app_id: Some(app_id),
        });
    }

    found
}
