use crate::config_manager::backup::{backup_and_move_matching_files, create_backup};
use crate::hardware::{fmt_opt_f32, fmt_opt_u32};
use crate::models::{GameEntry, HardwareStats, LibraryStore};
use crate::system_ops::{is_nvidia_forced, set_nvidia_forced};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use sysinfo::{Pid, ProcessesToUpdate, System};
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
use winreg::RegKey;

const GOT_GFX_SUBKEY: &str =
    r"Software\Sucker Punch Productions\Ghost of Tsushima DIRECTOR'S CUT\Graphics";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Ok,
    Recommendation,
    Warn,
    Critical,
}

#[derive(Debug, Clone)]
pub enum FixAction {
    ForceGpu { exe_paths: Vec<String> },
    KillProcess { pid: u32, name: String },
    ApplyRdr2Dx12 { game_id: String, xml_path: String },
    BackupAndMoveRdr2ShaderCache { settings_dir: String },
    SetGotDrsTarget { value: u32 },
    TuneBloodborneIni { game_id: String, ini_path: String },
    OpenFile(String),
}

#[derive(Debug, Clone)]
pub struct Finding {
    pub title: String,
    pub detail: String,
    pub severity: Severity,
    pub fix: Option<FixAction>,
    pub fix_label: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ProcessRamItem {
    pub pid: u32,
    pub name: String,
    pub ram_mb: u64,
}

#[derive(Debug, Clone)]
pub struct ScoreDeduction {
    pub reason: String,
    pub points: i32,
    pub severity: Severity,
}

#[derive(Debug, Clone)]
pub struct OptimizerReport {
    pub score: u8,
    pub deductions: Vec<ScoreDeduction>,
    pub pc_findings: Vec<Finding>,
    pub game_findings: Vec<(String, String, Vec<Finding>)>,
    pub top_ram_apps: Vec<ProcessRamItem>,
    pub focus_game_id: Option<String>,
}

pub fn run_diagnostics(
    store: &LibraryStore,
    stats: &HardwareStats,
    focus_game_id: Option<&str>,
) -> OptimizerReport {
    let mut pc_findings = Vec::new();
    let mut deductions = Vec::new();
    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut penalty: i32 = 0;

    let mut deduct = |key: &str, reason: String, pts: i32, severity: Severity| {
        if seen_keys.insert(key.to_string()) {
            penalty += pts;
            deductions.push(ScoreDeduction {
                reason,
                points: pts,
                severity,
            });
        }
    };

    let temp_warn = store.settings.gpu_temp_warning_c.max(65);
    let temp_crit = temp_warn.saturating_add(5).max(85);
    let ram_warn = store.settings.low_ram_warning_gb.max(1.5);

    // 1. Power / AC status (never penalizes if sensor is unavailable)
    match stats.power_online {
        Some(true) => pc_findings.push(Finding {
            title: "AC Power Connected".into(),
            detail: "Running on charger — GPU can use its full configured power budget.".into(),
            severity: Severity::Ok,
            fix: None,
            fix_label: None,
        }),
        Some(false) => {
            deduct(
                "power_battery",
                "Running on battery power".into(),
                25,
                Severity::Critical,
            );
            pc_findings.push(Finding {
                title: "Running on Battery".into(),
                detail: "Plug in your charger before gaming — GPU and CPU clocks throttle heavily on battery."
                    .into(),
                severity: Severity::Critical,
                fix: None,
                fix_label: None,
            });
        }
        None => pc_findings.push(Finding {
            title: "Power Status: N/A".into(),
            detail: "AC power sensor unavailable on this system (no score penalty).".into(),
            severity: Severity::Recommendation,
            fix: None,
            fix_label: None,
        }),
    }

    // 2. GPU Power Cap / EC 5W Lock check
    if stats.is_five_watt_locked() {
        deduct(
            "gpu_power_lock",
            "GPU power limit locked (~5W / EC cap)".into(),
            35,
            Severity::Critical,
        );
        pc_findings.push(Finding {
            title: "GPU Locked at ~5W / 300MHz".into(),
            detail: "Hardware/EC power fail-safe active. Shut down, unplug charger, hold Power 60s to reset."
                .into(),
            severity: Severity::Critical,
            fix: None,
            fix_label: None,
        });
    } else if !stats.gpu_name.is_empty() && stats.gpu_power_limit_w.is_some() {
        pc_findings.push(Finding {
            title: "GPU Power Limit Healthy".into(),
            detail: format!(
                "{} drawing {} / {} limit.",
                stats.short_gpu_name(),
                fmt_opt_f32(stats.gpu_power_w, 1, "W"),
                fmt_opt_f32(stats.gpu_power_limit_w, 0, "W"),
            ),
            severity: Severity::Ok,
            fix: None,
            fix_label: None,
        });
    }

    // 3. GPU Thermals (only evaluated if sensor exists)
    if let Some(temp) = stats.gpu_temp_c {
        if temp >= temp_crit {
            deduct(
                "gpu_temp_crit",
                format!("GPU overheating ({temp}°C >= {temp_crit}°C)"),
                20,
                Severity::Critical,
            );
            pc_findings.push(Finding {
                title: format!("GPU Running Hot ({temp}°C)"),
                detail: "Thermal throttling risk. Raise the laptop rear, clear dust from vents, and verify fans spin."
                    .into(),
                severity: Severity::Critical,
                fix: None,
                fix_label: None,
            });
        } else if temp >= temp_warn {
            deduct(
                "gpu_temp_warn",
                format!("GPU warm ({temp}°C >= {temp_warn}°C)"),
                8,
                Severity::Warn,
            );
            pc_findings.push(Finding {
                title: format!("GPU Warm ({temp}°C)"),
                detail: "Acceptable under load, close to throttle zone if temperatures keep climbing."
                    .into(),
                severity: Severity::Warn,
                fix: None,
                fix_label: None,
            });
        } else {
            pc_findings.push(Finding {
                title: format!("GPU Temp Cool ({temp}°C)"),
                detail: "Good thermal headroom available.".into(),
                severity: Severity::Ok,
                fix: None,
                fix_label: None,
            });
        }
    }

    // 4. VRAM Headroom
    if let (Some(used), Some(total)) = (stats.gpu_mem_used_mb, stats.gpu_mem_total_mb) {
        if used > 1200 {
            deduct(
                "vram_high",
                format!("High background VRAM usage ({used}/{total} MB)"),
                10,
                Severity::Warn,
            );
            pc_findings.push(Finding {
                title: format!("High Background VRAM ({used} / {total} MB)"),
                detail: "Close heavy browser tabs, overlays, or hardware-accelerated apps before launching games."
                    .into(),
                severity: Severity::Warn,
                fix: None,
                fix_label: None,
            });
        } else {
            pc_findings.push(Finding {
                title: format!("VRAM Free ({used} / {total} MB used)"),
                detail: "Plenty of VRAM headroom ready for games.".into(),
                severity: Severity::Ok,
                fix: None,
                fix_label: None,
            });
        }
    }

    // 5. Free RAM
    if let (Some(free), Some(total)) = (stats.ram_free_gb, stats.ram_total_gb) {
        if free < ram_warn {
            deduct(
                "ram_crit",
                format!("Low free RAM ({free:.1} GB < {ram_warn:.1} GB)"),
                18,
                Severity::Critical,
            );
            pc_findings.push(Finding {
                title: format!("Low Free RAM ({free:.1} / {total:.1} GB)"),
                detail: "Risk of stutter or Out-of-Virtual-Memory crashes. Close background apps below."
                    .into(),
                severity: Severity::Critical,
                fix: None,
                fix_label: None,
            });
        } else if free < ram_warn + 1.5 {
            deduct(
                "ram_warn",
                format!("Moderate free RAM ({free:.1} / {total:.1} GB)"),
                6,
                Severity::Warn,
            );
            pc_findings.push(Finding {
                title: format!("Moderate Free RAM ({free:.1} / {total:.1} GB)"),
                detail: "Closing browsers/Electron apps helps demanding AAA games avoid paging."
                    .into(),
                severity: Severity::Warn,
                fix: None,
                fix_label: None,
            });
        } else {
            pc_findings.push(Finding {
                title: format!("RAM Healthy ({free:.1} / {total:.1} GB free)"),
                detail: "Good memory headroom available.".into(),
                severity: Severity::Ok,
                fix: None,
                fix_label: None,
            });
        }
    }

    // 6. Storage Availability check
    for disk in &stats.disks {
        if disk.free_gb < 10.0 {
            deduct(
                &format!("disk_low_{}", disk.mount),
                format!("Low free disk space on {} ({:.1} GB)", disk.mount, disk.free_gb),
                10,
                Severity::Warn,
            );
            pc_findings.push(Finding {
                title: format!("Low Disk Space on {} ({:.1} GB free)", disk.mount, disk.free_gb),
                detail: "Very low free space can slow pagefile/shader caches and block game updates."
                    .into(),
                severity: Severity::Warn,
                fix: None,
                fix_label: None,
            });
        }
    }

    // 7. Bottleneck note (only when real GPU + CPU utilization sensors exist)
    if let (Some(cpu_u), Some(gpu_u)) = (stats.cpu_usage_pct, stats.gpu_util_pct) {
        if gpu_u >= 25 && cpu_u >= 80.0 && gpu_u < 65 {
            pc_findings.push(Finding {
                title: "Possible CPU Bottleneck".into(),
                detail: format!("CPU is {cpu_u:.0}% while GPU is {gpu_u}% — background CPU apps may be limiting frame pacing."),
                severity: Severity::Recommendation,
                fix: None,
                fix_label: None,
            });
        }
    }

    // 8. Per-game checks
    let games_to_check: Vec<&GameEntry> = if let Some(target_id) = focus_game_id {
        store.games.iter().filter(|g| g.id == target_id).collect()
    } else {
        store.games.iter().collect()
    };

    let mut game_findings = Vec::new();
    for g in games_to_check {
        let (items, g_deductions) = check_game(g);
        for (key, reason, pts, sev) in g_deductions {
            deduct(&key, reason, pts, sev);
        }
        game_findings.push((g.id.clone(), g.name.clone(), items));
    }

    let top_ram_apps = scan_top_ram_apps();
    let score = (100 - penalty).clamp(0, 100) as u8;

    OptimizerReport {
        score,
        deductions,
        pc_findings,
        game_findings,
        top_ram_apps,
        focus_game_id: focus_game_id.map(|s| s.to_string()),
    }
}

fn check_game(game: &GameEntry) -> (Vec<Finding>, Vec<(String, String, i32, Severity)>) {
    let mut items = Vec::new();
    let mut deds = Vec::new();

    if !Path::new(&game.exe_path).is_file() {
        deds.push((
            format!("missing_{}", game.id),
            format!("{}: executable missing", game.name),
            12,
            Severity::Critical,
        ));
        items.push(Finding {
            title: "Executable Missing".into(),
            detail: format!("File not found: {}", game.exe_path),
            severity: Severity::Critical,
            fix: None,
            fix_label: None,
        });
        return (items, deds);
    }

    // GPU preference check
    let mut unforced = Vec::new();
    if !is_nvidia_forced(&game.exe_path) {
        unforced.push(game.exe_path.clone());
    }
    if let Some(watch) = &game.watch_process_name {
        let sib = Path::new(&game.working_dir).join(watch);
        let sib_str = sib.to_string_lossy().to_string();
        if sib.is_file()
            && !sib_str.eq_ignore_ascii_case(&game.exe_path)
            && !is_nvidia_forced(&sib_str)
        {
            unforced.push(sib_str);
        }
    }

    if unforced.is_empty() {
        items.push(Finding {
            title: "Dedicated GPU Forced".into(),
            detail: "Windows High Performance GPU preference is enabled.".into(),
            severity: Severity::Ok,
            fix: None,
            fix_label: None,
        });
    } else {
        deds.push((
            format!("gpu_pref_{}", game.id),
            format!("{}: dedicated GPU not forced", game.name),
            8,
            Severity::Warn,
        ));
        items.push(Finding {
            title: "Dedicated GPU Not Forced".into(),
            detail: "Windows may run this game on integrated graphics instead of your dedicated GPU."
                .into(),
            severity: Severity::Warn,
            fix: Some(FixAction::ForceGpu { exe_paths: unforced }),
            fix_label: Some("Force dGPU".into()),
        });
    }

    let lower_name = game.name.to_lowercase();

    // Red Dead Redemption 2 checks (preserved!)
    if lower_name.contains("red dead") || lower_name.contains("rdr") {
        if let Some(cfg) = &game.config_path {
            if let Ok(xml) = fs::read_to_string(cfg) {
                if xml.contains("kSettingAPI_Vulkan") {
                    deds.push((
                        format!("rdr2_api_{}", game.id),
                        "RDR2: rendering API set to Vulkan".into(),
                        6,
                        Severity::Recommendation,
                    ));
                    items.push(Finding {
                        title: "API Set to Vulkan".into(),
                        detail: "DX12 is often more stable on 4GB VRAM laptops. Switching creates a timestamped backup first."
                            .into(),
                        severity: Severity::Recommendation,
                        fix: Some(FixAction::ApplyRdr2Dx12 {
                            game_id: game.id.clone(),
                            xml_path: cfg.clone(),
                        }),
                        fix_label: Some("Switch DX12".into()),
                    });
                } else if xml.contains("kSettingAPI_DX12") {
                    items.push(Finding {
                        title: "API Set to DX12".into(),
                        detail: "DX12 active in system.xml.".into(),
                        severity: Severity::Ok,
                        fix: Some(FixAction::OpenFile(cfg.clone())),
                        fix_label: Some("Open XML".into()),
                    });
                }
            }
            if let Some(dir) = Path::new(cfg).parent() {
                let sga_count = count_sga_files(dir);
                if sga_count > 0 {
                    items.push(Finding {
                        title: format!("Shader Cache ({sga_count} sga_* files)"),
                        detail: "If RDR2 stutters or crashes on launch, safely move sga_* files to a backup folder."
                            .into(),
                        severity: Severity::Recommendation,
                        fix: Some(FixAction::BackupAndMoveRdr2ShaderCache {
                            settings_dir: dir.to_string_lossy().to_string(),
                        }),
                        fix_label: Some("Backup & Clear".into()),
                    });
                }
            }
        }
    }

    // Ghost of Tsushima checks (preserved!)
    if lower_name.contains("ghost of tsushima") {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok(key) = hkcu.open_subkey_with_flags(GOT_GFX_SUBKEY, KEY_READ) {
            let drs: u32 = key.get_value("DynamicResolutionTargetFPS").unwrap_or(60);
            let tex: u32 = key.get_value("TextureQuality").unwrap_or(0);
            if drs < 60 {
                deds.push((
                    format!("got_drs_{}", game.id),
                    format!("Ghost of Tsushima: DRS target is {drs} FPS"),
                    6,
                    Severity::Warn,
                ));
                items.push(Finding {
                    title: format!("Dynamic Resolution Target is {drs} FPS"),
                    detail: "Raising target to 60 FPS helps DRS scale smoothly (reversible via Config Manager)."
                        .into(),
                    severity: Severity::Warn,
                    fix: Some(FixAction::SetGotDrsTarget { value: 60 }),
                    fix_label: Some("Set Target 60".into()),
                });
            } else {
                items.push(Finding {
                    title: format!("DRS Target {drs} FPS • TextureQ {tex}"),
                    detail: "Registry graphics profile looks VRAM-friendly.".into(),
                    severity: Severity::Ok,
                    fix: Some(FixAction::SetGotDrsTarget { value: 30 }),
                    fix_label: Some("Revert 30".into()),
                });
            }
        }
    }

    // Bloodborne (bbport.ini) checks (preserved!)
    if lower_name.contains("bloodborne") {
        if let Some(cfg) = &game.config_path {
            if let Ok(ini) = fs::read_to_string(cfg) {
                let kv = parse_ini(&ini);
                let upscaler = kv.get("upscaler").map(|s| s.as_str()).unwrap_or("?");
                let preset = kv.get("preset").map(|s| s.as_str()).unwrap_or("?");
                let out_res = kv.get("output_res").map(|s| s.as_str()).unwrap_or("?");

                let heavy = upscaler.eq_ignore_ascii_case("fsr4")
                    || preset == "3"
                    || preset == "4"
                    || out_res == "1920x1080"
                    || out_res == "2560x1440";

                if heavy {
                    deds.push((
                        format!("bb_ini_{}", game.id),
                        format!("Bloodborne: heavy config ({out_res}, {upscaler}, preset {preset})"),
                        8,
                        Severity::Warn,
                    ));
                    items.push(Finding {
                        title: format!("Heavy bbport Config ({out_res}, {upscaler}, preset {preset})"),
                        detail: "May exceed 4GB VRAM. Tune to 1280x720 + fsr3 + preset 1 (creates timestamped backup first)."
                            .into(),
                        severity: Severity::Warn,
                        fix: Some(FixAction::TuneBloodborneIni {
                            game_id: game.id.clone(),
                            ini_path: cfg.clone(),
                        }),
                        fix_label: Some("Tune for 4GB".into()),
                    });
                } else {
                    items.push(Finding {
                        title: format!("bbport Tuned ({out_res}, {upscaler}, preset {preset})"),
                        detail: "VRAM-friendly profile active.".into(),
                        severity: Severity::Ok,
                        fix: Some(FixAction::OpenFile(cfg.clone())),
                        fix_label: Some("Open INI".into()),
                    });
                }
            }
        }
    }

    // Roblox checks (preserved!)
    if lower_name.contains("roblox") {
        if let Some(cfg) = &game.config_path {
            if Path::new(cfg).is_file() {
                items.push(Finding {
                    title: "Roblox Settings Found".into(),
                    detail: "Keep Graphics Mode manual (low–medium) for stable frame pacing.".into(),
                    severity: Severity::Ok,
                    fix: Some(FixAction::OpenFile(cfg.clone())),
                    fix_label: Some("Open XML".into()),
                });
            }
        }
    }

    (items, deds)
}

pub fn apply_fix(action: &FixAction, max_backups: usize) -> Result<String, String> {
    match action {
        FixAction::ForceGpu { exe_paths } => {
            for p in exe_paths {
                set_nvidia_forced(p)?;
            }
            Ok(format!("Forced High Performance GPU on {} executable(s)", exe_paths.len()))
        }
        FixAction::KillProcess { pid, name } => {
            let mut sys = System::new();
            sys.refresh_processes(ProcessesToUpdate::Some(&[Pid::from_u32(*pid)]), true);
            if let Some(proc_) = sys.process(Pid::from_u32(*pid)) {
                if proc_.kill() {
                    Ok(format!("Closed {name} (PID {pid})"))
                } else {
                    Err(format!("Could not close {name} — may require admin rights"))
                }
            } else {
                Ok(format!("{name} already closed"))
            }
        }
        FixAction::ApplyRdr2Dx12 { game_id, xml_path } => {
            let p = Path::new(xml_path);
            let backup = create_backup(game_id, p, max_backups)?;
            let content = fs::read_to_string(p).map_err(|e| format!("Read failed: {e}"))?;
            let updated = content.replace("kSettingAPI_Vulkan", "kSettingAPI_DX12");
            fs::write(p, updated).map_err(|e| format!("Write failed: {e}"))?;
            Ok(format!(
                "Switched RDR2 API to DX12 (backup: {})",
                backup.file_name().unwrap_or_default().to_string_lossy()
            ))
        }
        FixAction::BackupAndMoveRdr2ShaderCache { settings_dir } => {
            let (moved, backup_dir) =
                backup_and_move_matching_files(Path::new(settings_dir), "sga_", "rdr2_shaders")?;
            Ok(format!(
                "Moved {moved} sga_* file(s) safely to backup: {}",
                backup_dir.file_name().unwrap_or_default().to_string_lossy()
            ))
        }
        FixAction::SetGotDrsTarget { value } => {
            let hkcu = RegKey::predef(HKEY_CURRENT_USER);
            let key = hkcu
                .open_subkey_with_flags(GOT_GFX_SUBKEY, KEY_WRITE)
                .map_err(|e| format!("Registry open failed: {e}"))?;
            key.set_value("DynamicResolutionTargetFPS", value)
                .map_err(|e| format!("Registry write failed: {e}"))?;
            Ok(format!("Set Ghost of Tsushima DRS target to {value} FPS"))
        }
        FixAction::TuneBloodborneIni { game_id, ini_path } => {
            let p = Path::new(ini_path);
            let backup = create_backup(game_id, p, max_backups)?;
            let content = fs::read_to_string(p).map_err(|e| format!("Read failed: {e}"))?;
            let mut out_lines = Vec::new();
            let mut saw_upscaler = false;
            let mut saw_preset = false;
            let mut saw_res = false;
            for line in content.lines() {
                let trimmed = line.trim();
                if trimmed.starts_with("upscaler=") {
                    out_lines.push("upscaler=fsr3".to_string());
                    saw_upscaler = true;
                } else if trimmed.starts_with("preset=") {
                    out_lines.push("preset=1".to_string());
                    saw_preset = true;
                } else if trimmed.starts_with("output_res=") {
                    out_lines.push("output_res=1280x720".to_string());
                    saw_res = true;
                } else {
                    out_lines.push(line.to_string());
                }
            }
            if !saw_upscaler {
                out_lines.push("upscaler=fsr3".to_string());
            }
            if !saw_preset {
                out_lines.push("preset=1".to_string());
            }
            if !saw_res {
                out_lines.push("output_res=1280x720".to_string());
            }
            fs::write(p, out_lines.join("\r\n")).map_err(|e| format!("Write failed: {e}"))?;
            Ok(format!(
                "Tuned bbport.ini to 1280x720 + fsr3 + preset 1 (backup: {})",
                backup.file_name().unwrap_or_default().to_string_lossy()
            ))
        }
        FixAction::OpenFile(path) => {
            crate::system_ops::open_file_default(path);
            Ok("Opened config file".into())
        }
    }
}

pub fn scan_top_ram_apps() -> Vec<ProcessRamItem> {
    let protected = [
        "system",
        "system idle process",
        "registry",
        "smss.exe",
        "csrss.exe",
        "wininit.exe",
        "services.exe",
        "lsass.exe",
        "svchost.exe",
        "winlogon.exe",
        "dwm.exe",
        "explorer.exe",
        "fontdrvhost.exe",
        "sihost.exe",
        "taskhostw.exe",
        "runtimebroker.exe",
        "shellexperiencehost.exe",
        "startmenuexperiencehost.exe",
        "searchhost.exe",
        "textinputhost.exe",
        "ctfmon.exe",
        "conhost.exe",
        "msmpeng.exe",
        "securityhealthservice.exe",
        "audiodg.exe",
        "game_manager.exe",
        "antigravity.exe",
        "nvcontainer.exe",
        "nvdisplay.container.exe",
        "nvidia web helper.exe",
        "memory compression",
    ];

    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::All, true);

    let mut items: Vec<ProcessRamItem> = sys
        .processes()
        .iter()
        .filter_map(|(pid, proc_)| {
            let name = proc_.name().to_string_lossy().to_string();
            let lower = name.to_lowercase();
            if protected.iter().any(|p| *p == lower) {
                return None;
            }
            let ram_mb = proc_.memory() / 1_048_576;
            if ram_mb < 120 {
                return None;
            }
            Some(ProcessRamItem {
                pid: pid.as_u32(),
                name,
                ram_mb,
            })
        })
        .collect();

    items.sort_by_key(|a| std::cmp::Reverse(a.ram_mb));
    items.truncate(12);
    items
}

pub fn build_antigravity_prompt(
    report: &OptimizerReport,
    store: &LibraryStore,
    stats: &HardwareStats,
) -> String {
    let mut lines = Vec::new();
    lines.push("Help me optimize my gaming PC / game performance based on this live Game Hub v0.2.0 diagnostic snapshot:".to_string());
    lines.push(String::new());
    lines.push(format!("### PC Status (Health Score: {}/100)", report.score));
    if !stats.gpu_name.is_empty() {
        lines.push(format!(
            "- GPU: {} ({}) | Temp: {} | Power: {} / {} | Clock: {} | VRAM: {} / {} | Util: {}",
            stats.gpu_name,
            stats.gpu_vendor.label(),
            fmt_opt_u32(stats.gpu_temp_c, "°C"),
            fmt_opt_f32(stats.gpu_power_w, 1, "W"),
            fmt_opt_f32(stats.gpu_power_limit_w, 0, "W"),
            fmt_opt_u32(stats.gpu_clock_mhz, " MHz"),
            fmt_opt_u32(stats.gpu_mem_used_mb, " MB"),
            fmt_opt_u32(stats.gpu_mem_total_mb, " MB"),
            fmt_opt_u32(stats.gpu_util_pct, "%"),
        ));
    }
    lines.push(format!(
        "- CPU: {} | Util: {} | Clock: {} | Temp: {}",
        if stats.cpu_name.is_empty() { "N/A" } else { &stats.cpu_name },
        fmt_opt_f32(stats.cpu_usage_pct, 0, "%"),
        fmt_opt_u32(stats.cpu_clock_mhz, " MHz"),
        fmt_opt_f32(stats.cpu_temp_c, 0, "°C"),
    ));
    lines.push(format!(
        "- RAM: {} used / {} free / {} total ({}) | AC: {} | Battery: {}",
        fmt_opt_f32(stats.ram_used_gb, 1, " GB"),
        fmt_opt_f32(stats.ram_free_gb, 1, " GB"),
        fmt_opt_f32(stats.ram_total_gb, 1, " GB"),
        fmt_opt_f32(stats.ram_usage_pct, 0, "%"),
        match stats.power_online {
            Some(true) => "Plugged In",
            Some(false) => "On Battery",
            None => "N/A",
        },
        fmt_opt_u32(stats.battery_pct.map(|b| b as u32), "%"),
    ));

    if !report.deductions.is_empty() {
        lines.push(String::new());
        lines.push("### Score Deductions".to_string());
        for d in &report.deductions {
            lines.push(format!("- (-{} pts) {}", d.points, d.reason));
        }
    }

    if !report.top_ram_apps.is_empty() {
        lines.push(String::new());
        lines.push("### Top Background RAM Apps".to_string());
        for p in report.top_ram_apps.iter().take(6) {
            lines.push(format!("- {} (PID {}): {} MB", p.name, p.pid, p.ram_mb));
        }
    }

    if let Some(fid) = &report.focus_game_id {
        if let Some(g) = store.games.iter().find(|x| &x.id == fid) {
            lines.push(String::new());
            lines.push(format!("### Focused Game: {}", g.name));
            lines.push(format!("- Exe: `{}`", g.exe_path));
            if let Some(cfg) = &g.config_path {
                lines.push(format!("- Config: `{cfg}`"));
            }
        }
    }

    lines.push(String::new());
    lines.push("Tell me the best reversible settings and fixes for stable performance and no crashes.".to_string());
    lines.join("\n")
}

fn count_sga_files(dir: &Path) -> usize {
    fs::read_dir(dir)
        .ok()
        .map(|rd| {
            rd.flatten()
                .filter(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .to_lowercase()
                        .starts_with("sga_")
                })
                .count()
        })
        .unwrap_or(0)
}

fn parse_ini(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            map.insert(k.trim().to_lowercase(), v.trim().to_string());
        }
    }
    map
}
