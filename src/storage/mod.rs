use crate::models::GameEntry;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct GameStorageItem {
    pub game_name: String,
    pub dir_path: String,
    pub size_bytes: u64,
    pub missing: bool,
}

impl GameStorageItem {
    pub fn size_gb(&self) -> f32 {
        self.size_bytes as f32 / 1_073_741_824.0
    }
}

/// Computes read-only installation folder sizes for every game in the library.
/// Never modifies or deletes any files.
pub fn analyze_storage(games: &[GameEntry]) -> Vec<GameStorageItem> {
    let mut items: Vec<GameStorageItem> = games
        .iter()
        .map(|g| {
            let dir = g
                .install_dir
                .clone()
                .filter(|d| !d.trim().is_empty())
                .unwrap_or_else(|| g.working_dir.clone());
            let path = Path::new(&dir);
            if !path.is_dir() {
                return GameStorageItem {
                    game_name: g.name.clone(),
                    dir_path: dir,
                    size_bytes: 0,
                    missing: true,
                };
            }
            let size_bytes = folder_size_recursive(path);
            GameStorageItem {
                game_name: g.name.clone(),
                dir_path: dir,
                size_bytes,
                missing: false,
            }
        })
        .collect();

    items.sort_by_key(|a| std::cmp::Reverse(a.size_bytes));
    items
}

fn folder_size_recursive(root: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            // Skip symlinks/junctions to prevent infinite recursion or double counting
            if ft.is_symlink() {
                continue;
            }
            let p = entry.path();
            if ft.is_dir() {
                stack.push(p);
            } else if ft.is_file() {
                total = total.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
            }
        }
    }
    total
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_073_741_824 {
        format!("{:.2} GB", bytes as f64 / 1_073_741_824.0)
    } else if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}
