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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum GameSource {
    #[default]
    Manual,
    Scan,
    Steam,
    Epic,
    Gog,
    Xbox,
    Ubisoft,
    Roblox,
}

impl GameSource {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Manual => "Manual",
            Self::Scan => "Local",
            Self::Steam => "Steam",
            Self::Epic => "Epic",
            Self::Gog => "GOG",
            Self::Xbox => "Xbox",
            Self::Ubisoft => "Ubisoft",
            Self::Roblox => "Roblox",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum AppTheme {
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum CardDensity {
    Compact,
    #[default]
    Expanded,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum PerformanceProfileKind {
    #[default]
    Balanced,
    Performance,
    BatterySaver,
    Custom,
}

impl PerformanceProfileKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Balanced => "Balanced",
            Self::Performance => "Performance",
            Self::BatterySaver => "Battery Saver",
            Self::Custom => "Custom",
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
    // v0.2.0 backward-compatible fields
    #[serde(default)]
    pub is_favorite: bool,
    #[serde(default)]
    pub collections: Vec<String>,
    #[serde(default)]
    pub source: GameSource,
    #[serde(default)]
    pub install_dir: Option<String>,
    #[serde(default)]
    pub store_app_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomProfileSettings {
    #[serde(default = "default_true")]
    pub force_dedicated_gpu: bool,
    #[serde(default)]
    pub minimize_on_launch: bool,
    #[serde(default = "default_ram_warn_gb")]
    pub low_ram_warning_gb: f32,
    #[serde(default = "default_temp_warn_c")]
    pub gpu_temp_warning_c: u32,
    #[serde(default = "default_poll_ms")]
    pub poll_interval_ms: u64,
    #[serde(default)]
    pub auto_backup_configs: bool,
}

impl Default for CustomProfileSettings {
    fn default() -> Self {
        Self {
            force_dedicated_gpu: true,
            minimize_on_launch: false,
            low_ram_warning_gb: default_ram_warn_gb(),
            gpu_temp_warning_c: default_temp_warn_c(),
            poll_interval_ms: default_poll_ms(),
            auto_backup_configs: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default = "default_true")]
    pub auto_force_nvidia: bool,
    #[serde(default)]
    pub minimize_on_launch: bool,
    #[serde(default = "default_scan_dirs")]
    pub scan_dirs: Vec<String>,
    // v0.2.0 backward-compatible settings
    #[serde(default)]
    pub theme: AppTheme,
    #[serde(default)]
    pub card_density: CardDensity,
    #[serde(default = "default_poll_ms")]
    pub poll_interval_ms: u64,
    #[serde(default = "default_true")]
    pub auto_backup_configs: bool,
    #[serde(default = "default_max_backups")]
    pub max_backups_per_file: usize,
    #[serde(default)]
    pub launch_minimized: bool,
    #[serde(default = "default_true")]
    pub open_maximized: bool,
    #[serde(default = "default_true")]
    pub hide_and_restore_on_game: bool,
    #[serde(default)]
    pub auto_scan_on_start: bool,
    #[serde(default)]
    pub active_profile: PerformanceProfileKind,
    #[serde(default)]
    pub previous_profile_snapshot: Option<ProfileSnapshot>,
    #[serde(default)]
    pub custom_profile: CustomProfileSettings,
    #[serde(default = "default_ram_warn_gb")]
    pub low_ram_warning_gb: f32,
    #[serde(default = "default_temp_warn_c")]
    pub gpu_temp_warning_c: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileSnapshot {
    pub profile_kind: PerformanceProfileKind,
    pub auto_force_nvidia: bool,
    pub minimize_on_launch: bool,
    pub poll_interval_ms: u64,
    pub low_ram_warning_gb: f32,
    pub gpu_temp_warning_c: u32,
    pub auto_backup_configs: bool,
    pub saved_at_ts: u64,
}

fn default_true() -> bool {
    true
}

fn default_poll_ms() -> u64 {
    2500
}

fn default_max_backups() -> usize {
    10
}

fn default_ram_warn_gb() -> f32 {
    3.5
}

fn default_temp_warn_c() -> u32 {
    82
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
            theme: AppTheme::Dark,
            card_density: CardDensity::Expanded,
            poll_interval_ms: default_poll_ms(),
            auto_backup_configs: true,
            max_backups_per_file: default_max_backups(),
            launch_minimized: false,
            open_maximized: true,
            hide_and_restore_on_game: true,
            auto_scan_on_start: false,
            active_profile: PerformanceProfileKind::Balanced,
            previous_profile_snapshot: None,
            custom_profile: CustomProfileSettings::default(),
            low_ram_warning_gb: default_ram_warn_gb(),
            gpu_temp_warning_c: default_temp_warn_c(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LibraryStore {
    pub games: Vec<GameEntry>,
    #[serde(default)]
    pub settings: AppSettings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    #[default]
    Unknown,
}

impl GpuVendor {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Nvidia => "NVIDIA",
            Self::Amd => "AMD",
            Self::Intel => "Intel",
            Self::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct DiskSummary {
    pub mount: String,
    pub total_gb: f32,
    pub free_gb: f32,
}

impl DiskSummary {
    pub fn used_pct(&self) -> f32 {
        if self.total_gb <= 0.0 {
            0.0
        } else {
            ((self.total_gb - self.free_gb) / self.total_gb * 100.0).clamp(0.0, 100.0)
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct HardwareStats {
    // Active / primary GPU metrics (None = sensor unavailable -> UI shows "N/A")
    pub gpu_vendor: GpuVendor,
    pub gpu_name: String,
    pub gpu_temp_c: Option<u32>,
    pub gpu_power_w: Option<f32>,
    pub gpu_power_limit_w: Option<f32>,
    pub gpu_clock_mhz: Option<u32>,
    pub gpu_mem_used_mb: Option<u32>,
    pub gpu_mem_total_mb: Option<u32>,
    pub gpu_util_pct: Option<u32>,
    pub sw_power_cap: Option<bool>,
    pub sw_thermal_slowdown: Option<bool>,
    // Additional detected adapters (AMD/Intel/NVIDIA multi-GPU)
    pub secondary_gpus: Vec<String>,
    // CPU metrics
    pub cpu_name: String,
    pub cpu_usage_pct: Option<f32>,
    pub cpu_clock_mhz: Option<u32>,
    pub cpu_temp_c: Option<f32>,
    // RAM metrics
    pub ram_total_gb: Option<f32>,
    pub ram_used_gb: Option<f32>,
    pub ram_free_gb: Option<f32>,
    pub ram_usage_pct: Option<f32>,
    // Power & battery
    pub power_online: Option<bool>,
    pub battery_pct: Option<u8>,
    pub battery_charging: Option<bool>,
    // Storage drives
    pub disks: Vec<DiskSummary>,
    // Timestamp of this sample
    pub sampled_at_ts: u64,
}

impl HardwareStats {
    pub fn is_five_watt_locked(&self) -> bool {
        matches!(self.gpu_power_limit_w, Some(limit) if limit <= 10.0 && limit > 0.0)
            || (self.sw_power_cap == Some(true) && self.sw_thermal_slowdown == Some(true))
    }

    pub fn has_data(&self) -> bool {
        self.sampled_at_ts > 0
    }

    pub fn short_gpu_name(&self) -> String {
        let name = self.gpu_name.trim();
        if name.is_empty() {
            return "GPU".to_string();
        }
        name.replace("NVIDIA GeForce ", "")
            .replace("NVIDIA ", "")
            .replace("AMD Radeon ", "Radeon ")
            .replace("Intel(R) ", "Intel ")
            .trim()
            .to_string()
    }
}

pub fn app_data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("GameManager")
}

pub fn store_file_path() -> PathBuf {
    app_data_dir().join("library.json")
}

pub fn stats_db_path() -> PathBuf {
    app_data_dir().join("stats.db")
}

pub fn config_backups_dir() -> PathBuf {
    app_data_dir().join("config_backups")
}

pub fn config_profiles_dir() -> PathBuf {
    app_data_dir().join("config_profiles")
}

/// Formats a Unix timestamp (seconds) into "YYYY-MM-DD HH:MM" (UTC) with zero external crates.
pub fn format_timestamp(unix_secs: u64) -> String {
    if unix_secs == 0 {
        return "Never".to_string();
    }
    let secs_per_day = 86_400u64;
    let days = (unix_secs / secs_per_day) as i64;
    let tod = unix_secs % secs_per_day;
    let hour = tod / 3600;
    let min = (tod % 3600) / 60;

    // Howard Hinnant's civil_from_days algorithm
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };

    format!("{year:04}-{m:02}-{d:02} {hour:02}:{min:02}")
}
