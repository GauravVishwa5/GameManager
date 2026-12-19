use crate::models::{GameCategory, GameEntry, GameSource};
use std::path::Path;
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
use winreg::RegKey;

pub fn discover_gog_games() -> Vec<GameEntry> {
    let mut found = Vec::new();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);

    for root_key in [
        r"SOFTWARE\WOW6432Node\GOG.com\Games",
        r"SOFTWARE\GOG.com\Games",
    ] {
        let Ok(games_key) = hklm.open_subkey_with_flags(root_key, KEY_READ) else {
            continue;
        };
        for sub_name in games_key.enum_keys().flatten() {
            let Ok(sub) = games_key.open_subkey_with_flags(&sub_name, KEY_READ) else {
                continue;
            };
            let name = sub
                .get_value::<String, _>("gameName")
                .or_else(|_| sub.get_value::<String, _>("GAMENAME"))
                .unwrap_or_default();
            let exe = sub
                .get_value::<String, _>("exe")
                .or_else(|_| sub.get_value::<String, _>("EXE"))
                .unwrap_or_default();
            let work_dir = sub
                .get_value::<String, _>("workingDir")
                .or_else(|_| sub.get_value::<String, _>("path"))
                .unwrap_or_default();
            let install_path = sub
                .get_value::<String, _>("path")
                .unwrap_or_else(|_| work_dir.clone());
            let game_id = sub
                .get_value::<String, _>("gameID")
                .unwrap_or_else(|_| sub_name.clone());

            if name.trim().is_empty() || exe.trim().is_empty() || !Path::new(&exe).is_file() {
                continue;
            }

            if found
                .iter()
                .any(|g: &GameEntry| g.exe_path.eq_ignore_ascii_case(&exe))
            {
                continue;
            }

            let resolved_work = if !work_dir.trim().is_empty() && Path::new(&work_dir).is_dir() {
                work_dir
            } else {
                Path::new(&exe)
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default()
            };

            found.push(GameEntry {
                id: format!("gog_{game_id}"),
                name,
                exe_path: exe.clone(),
                working_dir: resolved_work,
                args: String::new(),
                category: GameCategory::PcGame,
                config_path: None,
                cover_path: None,
                watch_process_name: Path::new(&exe)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string()),
                playtime_seconds: 0,
                last_played_ts: None,
                launch_count: 0,
                is_favorite: false,
                collections: vec!["GOG".to_string()],
                source: GameSource::Gog,
                install_dir: if install_path.is_empty() {
                    None
                } else {
                    Some(install_path)
                },
                store_app_id: Some(game_id),
            });
        }
    }

    found
}
