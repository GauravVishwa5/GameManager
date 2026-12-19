use crate::models::{config_backups_dir, format_timestamp};
use crate::system_ops::now_unix_secs;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct BackupEntry {
    pub path: PathBuf,
    pub original_name: String,
    pub created_at_label: String,
    pub size_bytes: u64,
}

fn game_backup_dir(game_id: &str) -> PathBuf {
    let safe_id: String = game_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    config_backups_dir().join(safe_id)
}

/// Creates a timestamped backup copy of `config_path` before any modification.
pub fn create_backup(game_id: &str, config_path: &Path, max_keep: usize) -> Result<PathBuf, String> {
    if !config_path.is_file() {
        return Err(format!("Config file does not exist: {}", config_path.display()));
    }
    let dir = game_backup_dir(game_id);
    fs::create_dir_all(&dir).map_err(|e| format!("Failed creating backup folder: {e}"))?;

    let fname = config_path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let ts = now_unix_secs();
    let mut dest = dir.join(format!("{ts}__{fname}"));
    let mut seq = 1u32;
    while dest.exists() {
        dest = dir.join(format!("{ts}_{seq}__{fname}"));
        seq += 1;
    }

    fs::copy(config_path, &dest).map_err(|e| format!("Failed backing up config: {e}"))?;

    // Prune oldest backups beyond max_keep
    if max_keep > 0 {
        let mut entries: Vec<PathBuf> = fs::read_dir(&dir)
            .ok()
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_file() && p.file_name().is_some_and(|n| n.to_string_lossy().ends_with(&fname)))
                    .collect()
            })
            .unwrap_or_default();
        entries.sort();
        while entries.len() > max_keep {
            let oldest = entries.remove(0);
            let _ = fs::remove_file(oldest);
        }
    }

    Ok(dest)
}

pub fn list_backups(game_id: &str) -> Vec<BackupEntry> {
    let dir = game_backup_dir(game_id);
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let raw_name = entry.file_name().to_string_lossy().to_string();
        let (ts_part, orig_name) = match raw_name.split_once("__") {
            Some((t, n)) => (t, n.to_string()),
            None => ("", raw_name.clone()),
        };
        let ts_num: u64 = ts_part
            .split('_')
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let size_bytes = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        out.push(BackupEntry {
            path,
            original_name: orig_name,
            created_at_label: if ts_num > 0 {
                format_timestamp(ts_num)
            } else {
                "Unknown".into()
            },
            size_bytes,
        });
    }
    out.sort_by(|a, b| b.path.cmp(&a.path));
    out
}

/// Restores a backup onto `target_path`, backing up the current file first so restore is reversible.
pub fn restore_backup(game_id: &str, backup_path: &Path, target_path: &Path) -> Result<(), String> {
    if !backup_path.is_file() {
        return Err("Selected backup file no longer exists.".into());
    }
    if target_path.is_file() {
        let _ = create_backup(game_id, target_path, 20);
    }
    if let Some(parent) = target_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::copy(backup_path, target_path).map_err(|e| format!("Restore failed: {e}"))?;
    Ok(())
}

/// Moves a directory's files matching `prefix` into a timestamped backup folder so deletion is reversible.
pub fn backup_and_move_matching_files(
    dir: &Path,
    prefix: &str,
    bucket_name: &str,
) -> Result<(usize, PathBuf), String> {
    let dest_dir = config_backups_dir().join(format!("{bucket_name}_{}", now_unix_secs()));
    let mut moved = 0usize;
    let rd = fs::read_dir(dir).map_err(|e| format!("Cannot read directory: {e}"))?;

    for entry in rd.flatten() {
        let fname = entry.file_name().to_string_lossy().to_lowercase();
        if !fname.starts_with(prefix) {
            continue;
        }
        let src = entry.path();
        if !src.is_file() {
            continue;
        }
        fs::create_dir_all(&dest_dir)
            .map_err(|e| format!("Cannot create backup dir: {e}"))?;
        let dest = dest_dir.join(entry.file_name());
        if fs::rename(&src, &dest).is_ok()
            || (fs::copy(&src, &dest).is_ok() && fs::remove_file(&src).is_ok())
        {
            moved += 1;
        }
    }
    Ok((moved, dest_dir))
}
