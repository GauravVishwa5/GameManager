use crate::config_manager::backup::create_backup;
use crate::models::config_profiles_dir;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct SavedConfigProfile {
    pub name: String,
    pub path: PathBuf,
}

fn profile_dir(game_id: &str) -> PathBuf {
    let safe_id: String = game_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    config_profiles_dir().join(safe_id)
}

pub fn save_config_profile(game_id: &str, profile_name: &str, src_config: &Path) -> Result<PathBuf, String> {
    let clean: String = profile_name
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == ' ' { c } else { '_' })
        .collect();
    if clean.is_empty() {
        return Err("Profile name cannot be empty.".into());
    }
    if !src_config.is_file() {
        return Err("Config file does not exist.".into());
    }
    let dir = profile_dir(game_id);
    fs::create_dir_all(&dir).map_err(|e| format!("Failed creating profile folder: {e}"))?;
    let dest = dir.join(format!("{clean}.profile"));
    fs::copy(src_config, &dest).map_err(|e| format!("Failed saving profile: {e}"))?;
    Ok(dest)
}

pub fn list_config_profiles(game_id: &str) -> Vec<SavedConfigProfile> {
    let dir = profile_dir(game_id);
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<SavedConfigProfile> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().is_none_or(|x| x != "profile") {
                return None;
            }
            let name = p.file_stem()?.to_string_lossy().to_string();
            Some(SavedConfigProfile { name, path: p })
        })
        .collect();
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

pub fn apply_config_profile(
    game_id: &str,
    profile_path: &Path,
    target_config: &Path,
) -> Result<(), String> {
    if !profile_path.is_file() {
        return Err("Profile file not found.".into());
    }
    if target_config.is_file() {
        create_backup(game_id, target_config, 20)?;
    }
    fs::copy(profile_path, target_config).map_err(|e| format!("Failed applying profile: {e}"))?;
    Ok(())
}
