pub mod epic;
pub mod gog;
pub mod steam;
pub mod ubisoft;
pub mod xbox;

use crate::models::{GameEntry, GameSource, LibraryStore};
use crate::system_ops::scan_known_games;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortBy {
    #[default]
    Name,
    Playtime,
    LastPlayed,
}

impl SortBy {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Playtime => "Playtime",
            Self::LastPlayed => "Last Played",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct DiscoverySummary {
    pub added_total: usize,
    pub added_steam: usize,
    pub added_epic: usize,
    pub added_gog: usize,
    pub added_xbox: usize,
    pub added_ubisoft: usize,
    pub added_local: usize,
}

/// Unified multi-store discovery preserving existing entries, playtime, covers & favorites.
pub fn discover_all_games(scan_dirs: &[String], existing: &[GameEntry]) -> (Vec<GameEntry>, DiscoverySummary) {
    let mut result = scan_known_games(scan_dirs, existing);
    let mut summary = DiscoverySummary {
        added_local: result.len().saturating_sub(existing.len()),
        ..Default::default()
    };

    let mut seen_exes: HashSet<String> = result
        .iter()
        .map(|g| g.exe_path.to_lowercase())
        .collect();
    let mut seen_ids: HashSet<String> = result.iter().map(|g| g.id.clone()).collect();

    let candidates = [
        (steam::discover_steam_games(), GameSource::Steam),
        (epic::discover_epic_games(), GameSource::Epic),
        (gog::discover_gog_games(), GameSource::Gog),
        (xbox::discover_xbox_games(), GameSource::Xbox),
        (ubisoft::discover_ubisoft_games(), GameSource::Ubisoft),
    ];

    for (games, source) in candidates {
        for mut g in games {
            let exe_key = g.exe_path.to_lowercase();
            if seen_exes.contains(&exe_key) {
                // Backfill store metadata if an existing entry matches the same executable
                if let Some(ex) = result.iter_mut().find(|x| x.exe_path.to_lowercase() == exe_key) {
                    if ex.source == GameSource::Manual || ex.source == GameSource::Scan {
                        ex.source = source.clone();
                    }
                    if ex.install_dir.is_none() {
                        ex.install_dir = g.install_dir.clone();
                    }
                    if ex.store_app_id.is_none() {
                        ex.store_app_id = g.store_app_id.clone();
                    }
                }
                continue;
            }
            if seen_ids.contains(&g.id) {
                g.id = format!("{}_{}", g.id, result.len() + 1);
            }
            seen_exes.insert(exe_key);
            seen_ids.insert(g.id.clone());
            result.push(g);
            match source {
                GameSource::Steam => summary.added_steam += 1,
                GameSource::Epic => summary.added_epic += 1,
                GameSource::Gog => summary.added_gog += 1,
                GameSource::Xbox => summary.added_xbox += 1,
                GameSource::Ubisoft => summary.added_ubisoft += 1,
                _ => summary.added_local += 1,
            }
        }
    }

    summary.added_total = summary.added_steam
        + summary.added_epic
        + summary.added_gog
        + summary.added_xbox
        + summary.added_ubisoft
        + summary.added_local;

    (result, summary)
}

/// Picks the most likely main game executable inside a directory, skipping redistributables/helpers.
pub fn pick_best_exe(dir: &Path, game_name: &str) -> Option<PathBuf> {
    let skip_substrings = [
        "unins",
        "crash",
        "redist",
        "dxsetup",
        "vcredist",
        "dotnet",
        "oalinst",
        "crs-handler",
        "crs-video",
        "unitycrashhandler",
        "language",
        "cleanup",
        "updater",
        "setup",
        "install",
        "eac_",
        "easyanticheat",
        "battleye",
        "beclient",
        "beservice",
        "support",
        "report",
        "benchmark",
        "config",
        "vc_",
        "ue4prereq",
        "ueprereq",
        "touchup",
        "dxwebsetup",
        "physx",
        "openal",
        "7z",
        "cefprocess",
        "webhelper",
        "qtwebengine",
    ];

    let mut exes: Vec<PathBuf> = Vec::new();
    collect_exes(dir, 0, 2, &mut exes);

    let name_tokens: Vec<String> = game_name
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| s.len() >= 3)
        .map(|s| s.to_string())
        .collect();

    let mut scored: Vec<(i32, u64, PathBuf)> = exes
        .into_iter()
        .filter_map(|p| {
            let fname = p.file_name()?.to_string_lossy().to_lowercase();
            if skip_substrings.iter().any(|s| fname.contains(s)) {
                return None;
            }
            let size = fs::metadata(&p).ok()?.len();
            let stem = p.file_stem()?.to_string_lossy().to_lowercase();
            let mut score: i32 = 0;

            // Favor executables at root of install folder
            if p.parent() == Some(dir) {
                score += 20;
            }
            // Favor matching game name tokens
            for tok in &name_tokens {
                if stem.contains(tok) {
                    score += 15;
                }
            }
            // Slightly prefer "shipping" Unreal binaries
            if stem.contains("shipping") {
                score += 18;
            }
            // Penalize launcher wrappers when a direct game binary exists
            if stem.contains("launcher") && !name_tokens.iter().any(|t| t == "launcher") {
                score -= 5;
            }
            Some((score, size, p))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    scored.into_iter().next().map(|(_, _, p)| p)
}

fn collect_exes(dir: &Path, depth: usize, max_depth: usize, out: &mut Vec<PathBuf>) {
    if depth > max_depth {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
            out.push(p);
        } else if p.is_dir() && depth < max_depth {
            let dname = entry.file_name().to_string_lossy().to_lowercase();
            if dname.starts_with('_')
                || dname.starts_with('.')
                || dname.contains("redist")
                || dname.contains("directx")
                || dname.contains("bonus")
                || dname.contains("soundtrack")
                || dname.contains("support")
            {
                continue;
            }
            collect_exes(&p, depth + 1, max_depth, out);
        }
    }
}

/// Returns groups of games that share the same normalized name or executable path.
pub fn find_duplicates(games: &[GameEntry]) -> Vec<Vec<(String, String, String)>> {
    let mut by_key: HashMap<String, Vec<(String, String, String)>> = HashMap::new();
    for g in games {
        let norm_name: String = g
            .name
            .to_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        by_key
            .entry(norm_name)
            .or_default()
            .push((g.id.clone(), g.name.clone(), g.exe_path.clone()));
    }
    by_key.into_values().filter(|v| v.len() > 1).collect()
}

pub fn find_missing_exes(games: &[GameEntry]) -> Vec<(String, String, String)> {
    games
        .iter()
        .filter(|g| !Path::new(&g.exe_path).is_file())
        .map(|g| (g.id.clone(), g.name.clone(), g.exe_path.clone()))
        .collect()
}

pub fn collect_all_collections(games: &[GameEntry]) -> Vec<String> {
    let mut set: HashSet<String> = HashSet::new();
    for g in games {
        for c in &g.collections {
            let trimmed = c.trim();
            if !trimmed.is_empty() {
                set.insert(trimmed.to_string());
            }
        }
    }
    let mut list: Vec<String> = set.into_iter().collect();
    list.sort();
    list
}

pub fn sort_games(games: &mut [GameEntry], sort_by: SortBy) {
    match sort_by {
        SortBy::Name => games.sort_by_key(|a| a.name.to_lowercase()),
        SortBy::Playtime => games.sort_by(|a, b| {
            b.playtime_seconds
                .cmp(&a.playtime_seconds)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        }),
        SortBy::LastPlayed => games.sort_by(|a, b| {
            b.last_played_ts
                .unwrap_or(0)
                .cmp(&a.last_played_ts.unwrap_or(0))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        }),
    }
}

pub fn export_library_json(store: &LibraryStore, dest: &Path) -> Result<(), String> {
    let json = serde_json::to_string_pretty(store)
        .map_err(|e| format!("Failed serializing library: {e}"))?;
    fs::write(dest, json).map_err(|e| format!("Failed exporting library: {e}"))
}

pub fn import_library_json(existing: &mut LibraryStore, src: &Path) -> Result<usize, String> {
    let raw = fs::read_to_string(src).map_err(|e| format!("Failed reading import file: {e}"))?;
    let imported: LibraryStore =
        serde_json::from_str(&raw).map_err(|e| format!("Invalid library JSON format: {e}"))?;

    let mut seen_exes: HashSet<String> = existing
        .games
        .iter()
        .map(|g| g.exe_path.to_lowercase())
        .collect();
    let mut added = 0usize;
    for mut g in imported.games {
        let key = g.exe_path.to_lowercase();
        if seen_exes.insert(key) {
            if existing.games.iter().any(|x| x.id == g.id) {
                g.id = format!("imp_{}_{}", g.id, existing.games.len() + 1);
            }
            existing.games.push(g);
            added += 1;
        }
    }
    Ok(added)
}
