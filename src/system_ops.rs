use crate::models::{store_file_path, GameCategory, GameEntry, HardwareStats, LibraryStore};
use std::collections::HashSet;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use sysinfo::System;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
use winreg::RegKey;

const CREATE_NO_WINDOW: u32 = 0x08000000;
const GPU_PREF_SUBKEY: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";

#[repr(C)]
struct SystemPowerStatus {
    ac_line_status: u8,
    battery_flag: u8,
    battery_life_percent: u8,
    system_status_flag: u8,
    battery_life_time: u32,
    battery_full_life_time: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetSystemPowerStatus(lpSystemPowerStatus: *mut SystemPowerStatus) -> i32;
}

pub fn is_ac_online() -> Option<bool> {
    let mut status = SystemPowerStatus {
        ac_line_status: 255,
        battery_flag: 0,
        battery_life_percent: 255,
        system_status_flag: 0,
        battery_life_time: 0,
        battery_full_life_time: 0,
    };
    let ok = unsafe { GetSystemPowerStatus(&mut status) };
    if ok != 0 {
        match status.ac_line_status {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    } else {
        None
    }
}

pub fn load_store() -> LibraryStore {
    let path = store_file_path();
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(store) = serde_json::from_str::<LibraryStore>(&raw) {
            return store;
        }
    }
    LibraryStore::default()
}

pub fn save_store(store: &LibraryStore) -> Result<(), String> {
    let path = store_file_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed creating data dir: {e}"))?;
    }
    let json = serde_json::to_string_pretty(store)
        .map_err(|e| format!("Failed serializing library: {e}"))?;
    fs::write(&path, json).map_err(|e| format!("Failed saving library: {e}"))
}

pub fn is_nvidia_forced(exe_path: &str) -> bool {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(key) = hkcu.open_subkey_with_flags(GPU_PREF_SUBKEY, KEY_READ) {
        if let Ok(val) = key.get_value::<String, _>(exe_path) {
            return val.contains("GpuPreference=2");
        }
    }
    false
}

pub fn set_nvidia_forced(exe_path: &str) -> Result<(), String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu
        .create_subkey_with_flags(GPU_PREF_SUBKEY, KEY_WRITE)
        .map_err(|e| format!("Registry open failed: {e}"))?;
    key.set_value(exe_path, &"GpuPreference=2;")
        .map_err(|e| format!("Registry write failed: {e}"))
}

pub fn poll_hardware_stats(sys: &mut System) -> HardwareStats {
    sys.refresh_memory();
    sys.refresh_cpu_usage();

    let mut stats = HardwareStats {
        ram_free_gb: sys.available_memory() as f32 / 1_073_741_824.0,
        ram_total_gb: sys.total_memory() as f32 / 1_073_741_824.0,
        cpu_usage_pct: sys.global_cpu_usage(),
        power_online: is_ac_online(),
        ..Default::default()
    };

    // Single fast nvidia-smi query (no console window flash)
    if let Ok(out) = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,temperature.gpu,power.draw,clocks.gr,memory.used,memory.total,utilization.gpu,clocks_event_reasons.sw_power_cap,clocks_event_reasons.sw_thermal_slowdown",
            "--format=csv,noheader,nounits",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        if out.status.success() {
            let line = String::from_utf8_lossy(&out.stdout);
            if let Some(first) = line.lines().next() {
                let cols: Vec<&str> = first.split(',').map(|s| s.trim()).collect();
                if cols.len() >= 9 {
                    stats.gpu_name = cols[0].to_string();
                    stats.gpu_temp_c = cols[1].parse().ok();
                    stats.gpu_power_w = cols[2].parse().ok();
                    stats.gpu_clock_mhz = cols[3].parse().ok();
                    stats.gpu_mem_used_mb = cols[4].parse().ok();
                    stats.gpu_mem_total_mb = cols[5].parse().ok();
                    stats.gpu_util_pct = cols[6].parse().ok();
                    stats.sw_power_cap = cols[7].eq_ignore_ascii_case("Active");
                    stats.sw_thermal_slowdown = cols[8].eq_ignore_ascii_case("Active");
                }
            }
        }
    }

    // Query Current Power Limit via nvidia-smi -q -d POWER (detects 5.00 W EC lock)
    if let Ok(out) = Command::new("nvidia-smi")
        .args(["-q", "-d", "POWER"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix("Current Power Limit") {
                    if let Some(val) = rest.split(':').nth(1) {
                        let num = val.trim().trim_end_matches('W').trim();
                        if let Ok(w) = num.parse::<f32>() {
                            stats.gpu_power_limit_w = Some(w);
                            break;
                        }
                    }
                }
            }
        }
    }

    stats
}

pub fn scan_known_games(scan_dirs: &[String], existing: &[GameEntry]) -> Vec<GameEntry> {
    let mut result = existing.to_vec();
    let mut seen_exes: HashSet<String> = result
        .iter()
        .map(|g| g.exe_path.to_lowercase())
        .collect();

    let user_profile = std::env::var("USERPROFILE").unwrap_or_default();
    let local_app_data = std::env::var("LOCALAPPDATA").unwrap_or_default();

    let mut add_if_exists = |name: &str,
                             exe: String,
                             work_dir: String,
                             category: GameCategory,
                             config: Option<String>,
                             watch_proc: Option<String>| {
        let p = Path::new(&exe);
        if p.is_file() && seen_exes.insert(exe.to_lowercase()) {
            let id = format!(
                "{}_{}",
                name.to_lowercase()
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .collect::<String>(),
                result.len() + 1
            );
            result.push(GameEntry {
                id,
                name: name.to_string(),
                exe_path: exe,
                working_dir: work_dir,
                args: String::new(),
                category,
                config_path: config.filter(|c| Path::new(c).exists()),
                cover_path: None,
                watch_process_name: watch_proc,
                playtime_seconds: 0,
                last_played_ts: None,
                launch_count: 0,
            });
        }
    };

    // Known curated titles first
    add_if_exists(
        "Ghost of Tsushima",
        r"D:\Games\Ghost of Tsushima DIRECTORS CUT\GhostOfTsushima.exe".to_string(),
        r"D:\Games\Ghost of Tsushima DIRECTORS CUT".to_string(),
        GameCategory::PcGame,
        Some(format!(
            r"{user_profile}\OneDrive\Documents\Ghost of Tsushima DIRECTOR'S CUT\Ghost of Tsushima DIRECTOR'S CUT.log"
        )),
        Some("GhostOfTsushima.exe".to_string()),
    );

    add_if_exists(
        "Red Dead Redemption 2",
        r"D:\Games\Red Dead Redemption 2\Launcher.exe".to_string(),
        r"D:\Games\Red Dead Redemption 2".to_string(),
        GameCategory::PcGame,
        Some(format!(
            r"{user_profile}\OneDrive\Documents\Rockstar Games\Red Dead Redemption 2\Settings\system.xml"
        )),
        Some("RDR2.exe".to_string()),
    );

    add_if_exists(
        "Bloodborne",
        r"D:\Games\Bloodborne\bbport-windows\Play Bloodborne.exe".to_string(),
        r"D:\Games\Bloodborne\bbport-windows".to_string(),
        GameCategory::Emulator,
        Some(r"D:\Games\Bloodborne\bbport-windows\bbport.ini".to_string()),
        Some("bb-probe.exe".to_string()),
    );

    // Find newest RobloxPlayerBeta.exe across Program Files and LocalAppData
    for rbx_root in [
        r"C:\Program Files\Roblox\Versions".to_string(),
        format!(r"{local_app_data}\Roblox\Versions"),
    ] {
        if let Ok(entries) = fs::read_dir(&rbx_root) {
            let mut candidates: Vec<(SystemTime, PathBuf)> = Vec::new();
            for entry in entries.flatten() {
                let exe = entry.path().join("RobloxPlayerBeta.exe");
                if exe.is_file() {
                    let mtime = fs::metadata(&exe)
                        .and_then(|m| m.modified())
                        .unwrap_or(UNIX_EPOCH);
                    candidates.push((mtime, exe));
                }
            }
            candidates.sort_by(|a, b| b.0.cmp(&a.0));
            if let Some((_, exe)) = candidates.first() {
                let dir = exe
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                add_if_exists(
                    "Roblox Player",
                    exe.to_string_lossy().to_string(),
                    dir,
                    GameCategory::Roblox,
                    Some(format!(r"{local_app_data}\Roblox\GlobalBasicSettings_13.xml")),
                    Some("RobloxPlayerBeta.exe".to_string()),
                );
            }
        }
    }

    // Scan configured game folders for other titles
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
        "bb-probe",
        "bb-gpu-capabilities",
        "unitycrashhandler",
        "language",
        "cleanup",
        "launcher_with_cracktro",
        "rdr2.exe",
        "bloodborne.exe",
    ];

    for root in scan_dirs {
        let root_path = Path::new(root);
        if !root_path.is_dir() {
            continue;
        }
        if let Ok(folders) = fs::read_dir(root_path) {
            for entry in folders.flatten() {
                let path = entry.path();
                if path.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                {
                    let fname = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase();
                    if !skip_substrings.iter().any(|s| fname.contains(s)) {
                        let name = path
                            .file_stem()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string();
                        add_if_exists(
                            &name,
                            path.to_string_lossy().to_string(),
                            root_path.to_string_lossy().to_string(),
                            GameCategory::PcGame,
                            None,
                            None,
                        );
                    }
                } else if path.is_dir() {
                    let dir_name = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string();
                    if dir_name.starts_with('_') || dir_name.starts_with('.') {
                        continue;
                    }
                    if let Ok(files) = fs::read_dir(&path) {
                        let mut exes: Vec<PathBuf> = files
                            .flatten()
                            .map(|f| f.path())
                            .filter(|p| {
                                p.is_file()
                                    && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                            })
                            .filter(|p| {
                                let lower = p
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .to_lowercase();
                                !skip_substrings.iter().any(|s| lower.contains(s))
                            })
                            .collect();
                        exes.sort();
                        if let Some(first_exe) = exes.first() {
                            add_if_exists(
                                &dir_name,
                                first_exe.to_string_lossy().to_string(),
                                path.to_string_lossy().to_string(),
                                GameCategory::PcGame,
                                None,
                                None,
                            );
                        }
                    }
                }
            }
        }
    }

    result
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn launch_and_track(
    game: GameEntry,
    auto_force_nvidia: bool,
    tx_done: std::sync::mpsc::Sender<(String, u64)>,
) -> Result<(), String> {
    if auto_force_nvidia {
        let _ = set_nvidia_forced(&game.exe_path);
        // If launching RDR2 via Launcher.exe, also ensure RDR2.exe is forced
        if let Some(watch) = &game.watch_process_name {
            let sibling = Path::new(&game.working_dir).join(watch);
            if sibling.is_file() {
                let _ = set_nvidia_forced(&sibling.to_string_lossy());
            }
        }
    }

    let mut cmd = Command::new(&game.exe_path);
    cmd.current_dir(&game.working_dir);
    if !game.args.trim().is_empty() {
        cmd.args(game.args.split_whitespace());
    }
    let child = cmd
        .spawn()
        .map_err(|e| format!("Could not start {}: {e}", game.name))?;
    let spawned_pid = child.id();

    std::thread::spawn(move || {
        let started = Instant::now();
        let watch_name = game
            .watch_process_name
            .clone()
            .or_else(|| {
                Path::new(&game.exe_path)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
            })
            .unwrap_or_default()
            .to_lowercase();

        // Give launcher a few seconds to spawn child game process (e.g., RDR2.exe or bb-probe.exe)
        std::thread::sleep(Duration::from_secs(4));
        let mut sys = System::new();
        loop {
            sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
            let pid_alive = sys.process(sysinfo::Pid::from_u32(spawned_pid)).is_some();
            let watch_alive = !watch_name.is_empty()
                && sys
                    .processes()
                    .values()
                    .any(|p| p.name().to_string_lossy().to_lowercase() == watch_name);
            if !pid_alive && !watch_alive {
                break;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        let elapsed = started.elapsed().as_secs();
        let _ = tx_done.send((game.id, elapsed));
    });

    Ok(())
}

pub fn open_path(path: &str) {
    let _ = Command::new("explorer.exe")
        .arg(path)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

pub fn open_file_default(path: &str) {
    let _ = Command::new("cmd")
        .args(["/c", "start", "", path])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

pub fn create_desktop_shortcut(name: &str, target: &str, work_dir: &str) -> Result<(), String> {
    let clean_name: String = name
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '-' } else { c })
        .collect();
    let ps = format!(
        "$d = [Environment]::GetFolderPath('Desktop'); \
         $w = New-Object -ComObject WScript.Shell; \
         $s = $w.CreateShortcut((Join-Path $d '{clean_name}.lnk')); \
         $s.TargetPath = '{target}'; \
         $s.WorkingDirectory = '{work_dir}'; \
         $s.IconLocation = '{target},0'; \
         $s.Save()",
        clean_name = clean_name.replace('\'', "''"),
        target = target.replace('\'', "''"),
        work_dir = work_dir.replace('\'', "''"),
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Failed creating shortcut: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).to_string())
    }
}

pub fn format_playtime(secs: u64) -> String {
    if secs < 60 {
        return format!("{secs}s");
    }
    let mins = secs / 60;
    let hrs = mins / 60;
    let rem_mins = mins % 60;
    if hrs > 0 {
        format!("{hrs}h {rem_mins}m")
    } else {
        format!("{mins}m")
    }
}
