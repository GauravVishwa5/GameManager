use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum GameCategory {
    PcGame,
    Emulator,
    Roblox,
    Other,
}

impl GameCategory {
    pub fn label(&self) -> &'static str {
        match self {
            Self::PcGame => "PC Game",
            Self::Emulator => "Port / Emulator",
            Self::Roblox => "Roblox",
            Self::Other => "App / Game",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameEntry {
    pub id: String,
    pub name: String,
    pub exe_path: String,
    pub working_dir: String,
    #[serde(default)]
    pub args: String,
    pub category: GameCategory,
    #[serde(default)]
    pub config_path: Option<String>,
    #[serde(default)]
    pub cover_path: Option<String>,
    #[serde(default)]
    pub watch_process_name: Option<String>,
    #[serde(default)]
    pub playtime_seconds: u64,
    #[serde(default)]
    pub last_played_ts: Option<u64>,
    #[serde(default)]
    pub launch_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default = "default_true")]
    pub auto_force_nvidia: bool,
    #[serde(default)]
    pub minimize_on_launch: bool,
    #[serde(default = "default_scan_dirs")]
    pub scan_dirs: Vec<String>,
}

fn default_true() -> bool {
    true
}

fn default_scan_dirs() -> Vec<String> {
    vec![
        r"D:\Games".to_string(),
        r"D:\SteamLibrary\steamapps\common".to_string(),
        r"F:\SteamLibrary\steamapps\common".to_string(),
        r"D:\whileTrueLearn".to_string(),
    ]
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            auto_force_nvidia: true,
            minimize_on_launch: false,
            scan_dirs: default_scan_dirs(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LibraryStore {
    pub games: Vec<GameEntry>,
    #[serde(default)]
    pub settings: AppSettings,
}

#[derive(Debug, Clone, Default)]
pub struct HardwareStats {
    pub gpu_name: String,
    pub gpu_temp_c: Option<u32>,
    pub gpu_power_w: Option<f32>,
    pub gpu_power_limit_w: Option<f32>,
    pub gpu_clock_mhz: Option<u32>,
    pub gpu_mem_used_mb: Option<u32>,
    pub gpu_mem_total_mb: Option<u32>,
    pub gpu_util_pct: Option<u32>,
    pub sw_power_cap: bool,
    pub sw_thermal_slowdown: bool,
    pub ram_free_gb: f32,
    pub ram_total_gb: f32,
    pub cpu_usage_pct: f32,
    pub power_online: Option<bool>,
}

impl HardwareStats {
    pub fn is_five_watt_locked(&self) -> bool {
        matches!(self.gpu_power_limit_w, Some(limit) if limit <= 10.0 && limit > 0.0)
            || (self.sw_power_cap && self.sw_thermal_slowdown)
    }
}

pub fn store_file_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"E:\GameManager"));
    base.join("GameManager").join("library.json")
}
