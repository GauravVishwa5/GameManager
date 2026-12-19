pub mod backup;
pub mod profiles;

use crate::models::GameEntry;
use std::fs;
use std::path::{Path, PathBuf};

/// Attempts to auto-detect likely configuration files for a game.
pub fn detect_configs_for_game(game: &GameEntry) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if let Some(cfg) = &game.config_path {
        let p = PathBuf::from(cfg);
        if p.is_file() {
            found.push(p);
        }
    }

    let work = Path::new(&game.working_dir);
    if work.is_dir() {
        if let Ok(entries) = fs::read_dir(work) {
            for e in entries.flatten() {
                let p = e.path();
                if !p.is_file() {
                    continue;
                }
                let ext = p
                    .extension()
                    .and_then(|x| x.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                if matches!(ext.as_str(), "ini" | "cfg" | "xml") {
                    let fname = p
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase();
                    if fname.contains("unins") || fname.contains("manifest") {
                        continue;
                    }
                    if !found.contains(&p) {
                        found.push(p);
                    }
                }
            }
        }
    }
    found.truncate(8);
    found
}

/// Computes a simple human-readable line-by-line diff between two text contents.
pub fn diff_lines(old_text: &str, new_text: &str) -> Vec<(char, String)> {
    let old_lines: Vec<&str> = old_text.lines().collect();
    let new_lines: Vec<&str> = new_text.lines().collect();
    let mut diff = Vec::new();
    let max_len = old_lines.len().max(new_lines.len());

    for i in 0..max_len {
        match (old_lines.get(i), new_lines.get(i)) {
            (Some(a), Some(b)) if a == b => {}
            (Some(a), Some(b)) => {
                diff.push(('-', (*a).to_string()));
                diff.push(('+', (*b).to_string()));
            }
            (Some(a), None) => diff.push(('-', (*a).to_string())),
            (None, Some(b)) => diff.push(('+', (*b).to_string())),
            (None, None) => {}
        }
    }
    diff.truncate(120);
    diff
}
