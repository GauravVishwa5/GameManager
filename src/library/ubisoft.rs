use crate::library::pick_best_exe;
use crate::models::{GameCategory, GameEntry, GameSource};
use std::path::Path;
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
use winreg::RegKey;

/// Discovers Ubisoft Connect installed games via Windows registry.
pub fn discover_ubisoft_games() -> Vec<GameEntry> {
    let mut found = Vec::new();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);

    for root_key in [
        r"SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs",
        r"SOFTWARE\Ubisoft\Launcher\Installs",
    ] {
        let Ok(installs) = hklm.open_subkey_with_flags(root_key, KEY_READ) else {
            continue;
        };
        for app_id in installs.enum_keys().flatten() {
            let Ok(sub) = installs.open_subkey_with_flags(&app_id, KEY_READ) else {
                continue;
            };
            let Ok(dir_str) = sub.get_value::<String, _>("InstallDir") else {
                continue;
            };
            let dir = Path::new(dir_str.trim().trim_end_matches('/'));
            if !dir.is_dir() {
                continue;
            }
            let name = dir
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| format!("Ubisoft Game {app_id}"));
            let Some(exe) = pick_best_exe(dir, &name) else {
                continue;
            };
            if found
                .iter()
                .any(|g: &GameEntry| g.exe_path.eq_ignore_ascii_case(&exe.to_string_lossy()))
            {
                continue;
            }

            found.push(GameEntry {
                id: format!("uplay_{app_id}"),
                name,
                exe_path: exe.to_string_lossy().to_string(),
                working_dir: exe
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| dir.to_string_lossy().to_string()),
                args: String::new(),
                category: GameCategory::PcGame,
                config_path: None,
                cover_path: None,
                watch_process_name: exe.file_name().map(|n| n.to_string_lossy().to_string()),
                playtime_seconds: 0,
                last_played_ts: None,
                launch_count: 0,
                is_favorite: false,
                collections: vec!["Ubisoft".to_string()],
                source: GameSource::Ubisoft,
                install_dir: Some(dir.to_string_lossy().to_string()),
                store_app_id: Some(app_id),
            });
        }
    }

    found
}
