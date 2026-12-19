use crate::models::{GameEntry, HardwareStats, LibraryStore};
use crate::system_ops::{is_nvidia_forced, set_nvidia_forced};
use std::collections::HashMap;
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
    Warn,
    Critical,
}

#[derive(Debug, Clone)]
pub enum FixAction {
    ForceGpu { exe_paths: Vec<String> },
    KillProcess { pid: u32, name: String },
    ApplyRdr2Dx12 { xml_path: String },
    ClearRdr2ShaderCache { settings_dir: String },
    SetGotDrsTarget60,
    TuneBloodborneIni { ini_path: String },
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
pub struct OptimizerReport {
    pub score: u8,
    pub pc_findings: Vec<Finding>,
    pub game_findings: Vec<(String, String, Vec<Finding>)>, // (game_id, game_name, findings)
    pub top_ram_apps: Vec<ProcessRamItem>,
    pub focus_game_id: Option<String>,
}

pub fn run_diagnostics(
    store: &LibraryStore,
    stats: &HardwareStats,
    focus_game_id: Option<&str>,
) -> OptimizerReport {
    let mut pc_findings = Vec::new();
    let mut penalty: i32 = 0;

    // 1. Power / AC status
    match stats.power_online {
        Some(true) => pc_findings.push(Finding {
            title: "AC Power Connected".into(),
            detail: "Running on charger — GTX 1650 can use its full 50W power budget.".into(),
            severity: Severity::Ok,
            fix: None,
            fix_label: None,
        }),
        Some(false) => {
            penalty += 25;
            pc_findings.push(Finding {
                title: "Running on Battery".into(),
                detail: "Plug in your charger before gaming — GPU clocks throttle heavily on battery."
                    .into(),
                severity: Severity::Critical,
                fix: None,
                fix_label: None,
            });
        }
        None => {}
    }

    // 2. Lenovo EC 5W / 300MHz lock check
    if stats.is_five_watt_locked() {
        penalty += 35;
        pc_findings.push(Finding {
            title: "GPU Locked at ~5W / 300MHz".into(),
            detail: "Lenovo EC fail-safe active. Shut down, unplug charger, hold Power button 60s to reset."
                .into(),
            severity: Severity::Critical,
            fix: None,
            fix_label: None,
        });
    } else if !stats.gpu_name.is_empty() {
        let pwr = match (stats.gpu_power_w, stats.gpu_power_limit_w) {
            (Some(d), Some(l)) => format!("{d:.1}W / {l:.0}W limit"),
            (Some(d), None) => format!("{d:.1}W"),
            _ => "Normal".into(),
        };
        pc_findings.push(Finding {
            title: "GPU Power Limit Healthy".into(),
            detail: format!("No EC power cap detected ({pwr})."),
            severity: Severity::Ok,
            fix: None,
            fix_label: None,
        });
    }

    // 3. GPU Thermals
    if let Some(temp) = stats.gpu_temp_c {
        if temp >= 85 {
            penalty += 20;
            pc_findings.push(Finding {
                title: format!("GPU Running Hot ({temp}°C)"),
                detail: "Thermal throttling risk. Raise the rear of the laptop or clean vents."
                    .into(),
                severity: Severity::Critical,
                fix: None,
                fix_label: None,
            });
        } else if temp >= 78 {
            penalty += 8;
            pc_findings.push(Finding {
                title: format!("GPU Warm ({temp}°C)"),
                detail: "Acceptable under load, close to throttle zone if temps keep rising."
                    .into(),
                severity: Severity::Warn,
                fix: None,
                fix_label: None,
            });
        } else {
            pc_findings.push(Finding {
                title: format!("GPU Temp Cool ({temp}°C)"),
                detail: "Good thermal headroom for sustained FPS.".into(),
                severity: Severity::Ok,
                fix: None,
                fix_label: None,
            });
        }
    }

    // 4. VRAM Usage
    if let (Some(used), Some(total)) = (stats.gpu_mem_used_mb, stats.gpu_mem_total_mb) {
        if used > 1200 {
            penalty += 10;
            pc_findings.push(Finding {
                title: format!("High Background VRAM ({used} / {total} MB)"),
                detail: "Another app is using GTX 1650 VRAM. Close heavy browser tabs or overlays before launching."
                    .into(),
                severity: Severity::Warn,
                fix: None,
                fix_label: None,
            });
        } else {
            pc_findings.push(Finding {
                title: format!("VRAM Free ({used} / {total} MB used)"),
                detail: "Plenty of 4GB VRAM headroom ready for games.".into(),
                severity: Severity::Ok,
                fix: None,
                fix_label: None,
            });
        }
    }

    // 5. Free RAM
    if stats.ram_total_gb > 0.0 {
        if stats.ram_free_gb < 3.5 {
            penalty += 18;
            pc_findings.push(Finding {
                title: format!("Low Free RAM ({:.1} / {:.1} GB)", stats.ram_free_gb, stats.ram_total_gb),
                detail: "Risk of stutter or Out-of-Virtual-Memory crashes. Close background apps below."
                    .into(),
                severity: Severity::Critical,
                fix: None,
                fix_label: None,
            });
        } else if stats.ram_free_gb < 5.0 {
            penalty += 8;
            pc_findings.push(Finding {
                title: format!("Moderate Free RAM ({:.1} / {:.1} GB)", stats.ram_free_gb, stats.ram_total_gb),
                detail: "Fine for light games; closing browsers helps RDR2 / Ghost of Tsushima / Bloodborne."
                    .into(),
                severity: Severity::Warn,
                fix: None,
                fix_label: None,
            });
        } else {
            pc_findings.push(Finding {
                title: format!("RAM Healthy ({:.1} / {:.1} GB free)", stats.ram_free_gb, stats.ram_total_gb),
                detail: "Good memory headroom available.".into(),
                severity: Severity::Ok,
                fix: None,
                fix_label: None,
            });
        }
    }

    // 6. Per-game checks
    let games_to_check: Vec<&GameEntry> = if let Some(target_id) = focus_game_id {
        store.games.iter().filter(|g| g.id == target_id).collect()
    } else {
        store.games.iter().collect()
    };

    let mut game_findings = Vec::new();
    for g in games_to_check {
        let (items, g_penalty) = check_game(g);
        penalty += g_penalty;
        game_findings.push((g.id.clone(), g.name.clone(), items));
    }

    // 7. Top closeable RAM apps
    let top_ram_apps = scan_top_ram_apps();

    let score = (100 - penalty).clamp(0, 100) as u8;
    OptimizerReport {
        score,
        pc_findings,
        game_findings,
        top_ram_apps,
        focus_game_id: focus_game_id.map(|s| s.to_string()),
    }
}

fn check_game(game: &GameEntry) -> (Vec<Finding>, i32) {
    let mut items = Vec::new();
    let mut penalty = 0;

    // Executable exists
    if !Path::new(&game.exe_path).is_file() {
        penalty += 15;
        items.push(Finding {
            title: "Executable Missing".into(),
            detail: format!("File not found: {}", game.exe_path),
            severity: Severity::Critical,
            fix: None,
            fix_label: None,
        });
        return (items, penalty);
    }

    // GPU preference check (exe + watch sibling)
    let mut unforced = Vec::new();
    if !is_nvidia_forced(&game.exe_path) {
        unforced.push(game.exe_path.clone());
    }
    if let Some(watch) = &game.watch_process_name {
        let sib = Path::new(&game.working_dir).join(watch);
        let sib_str = sib.to_string_lossy().to_string();
        if sib.is_file() && !sib_str.eq_ignore_ascii_case(&game.exe_path) && !is_nvidia_forced(&sib_str)
        {
            unforced.push(sib_str);
        }
    }

    if unforced.is_empty() {
        items.push(Finding {
            title: "GTX 1650 Forced".into(),
            detail: "Windows High Performance GPU preference is enabled.".into(),
            severity: Severity::Ok,
            fix: None,
            fix_label: None,
        });
    } else {
        penalty += 10;
        items.push(Finding {
            title: "GTX 1650 Not Forced".into(),
            detail: "Windows might launch this game on Intel UHD integrated graphics.".into(),
            severity: Severity::Warn,
            fix: Some(FixAction::ForceGpu { exe_paths: unforced }),
            fix_label: Some("Force GTX 1650".into()),
        });
    }

    let lower_name = game.name.to_lowercase();

    // Red Dead Redemption 2 specific checks
    if lower_name.contains("red dead") || lower_name.contains("rdr") {
        if let Some(cfg) = &game.config_path {
            if let Ok(xml) = fs::read_to_string(cfg) {
                if xml.contains("kSettingAPI_Vulkan") {
                    penalty += 8;
                    items.push(Finding {
                        title: "API Set to Vulkan".into(),
                        detail: "DX12 is generally smoother and less crash-prone on this GTX 1650 setup."
                            .into(),
                        severity: Severity::Warn,
                        fix: Some(FixAction::ApplyRdr2Dx12 {
                            xml_path: cfg.clone(),
                        }),
                        fix_label: Some("Switch to DX12".into()),
                    });
                } else if xml.contains("kSettingAPI_DX12") {
                    items.push(Finding {
                        title: "API Set to DX12".into(),
                        detail: "Recommended API active in system.xml.".into(),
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
                        detail: "If RDR2 stutters or crashes on launch, clear stale shader cache files."
                            .into(),
                        severity: Severity::Ok,
                        fix: Some(FixAction::ClearRdr2ShaderCache {
                            settings_dir: dir.to_string_lossy().to_string(),
                        }),
                        fix_label: Some("Clear Cache".into()),
                    });
                }
            }
        }
    }

    // Ghost of Tsushima specific checks
    if lower_name.contains("ghost of tsushima") {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok(key) = hkcu.open_subkey_with_flags(GOT_GFX_SUBKEY, KEY_READ) {
            let drs: u32 = key.get_value("DynamicResolutionTargetFPS").unwrap_or(60);
            let tex: u32 = key.get_value("TextureQuality").unwrap_or(0);
            if drs < 60 {
                penalty += 8;
                items.push(Finding {
                    title: format!("Dynamic Resolution Target is {drs} FPS"),
                    detail: "Raising target to 60 FPS lets DRS scale down smoothly instead of locking at 30."
                        .into(),
                    severity: Severity::Warn,
                    fix: Some(FixAction::SetGotDrsTarget60),
                    fix_label: Some("Set Target 60".into()),
                });
            } else {
                items.push(Finding {
                    title: format!("DRS Target {drs} FPS • TextureQ {tex}"),
                    detail: "Registry graphics profile tuned for 4GB VRAM.".into(),
                    severity: Severity::Ok,
                    fix: None,
                    fix_label: None,
                });
            }
        }
    }

    // Bloodborne (bbport.ini) specific checks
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
                    penalty += 10;
                    items.push(Finding {
                        title: format!("Heavy bbport Config ({out_res}, {upscaler}, preset {preset})"),
                        detail: "May overflow 4GB VRAM on GTX 1650. Tune to 1280x720 + fsr3 + preset 1 for smooth FPS."
                            .into(),
                        severity: Severity::Warn,
                        fix: Some(FixAction::TuneBloodborneIni {
                            ini_path: cfg.clone(),
                        }),
                        fix_label: Some("Tune for 4GB".into()),
                    });
                } else {
                    items.push(Finding {
                        title: format!("bbport Tuned ({out_res}, {upscaler}, preset {preset})"),
                        detail: "Good VRAM-friendly profile for GTX 1650.".into(),
                        severity: Severity::Ok,
                        fix: Some(FixAction::OpenFile(cfg.clone())),
                        fix_label: Some("Open INI".into()),
                    });
                }
            }
        }
    }

    // Roblox config shortcut
    if lower_name.contains("roblox") {
        if let Some(cfg) = &game.config_path {
            if Path::new(cfg).is_file() {
                items.push(Finding {
                    title: "Roblox Settings Found".into(),
                    detail: "Keep Graphics Mode manual (low–medium) for locked 60 FPS.".into(),
                    severity: Severity::Ok,
                    fix: Some(FixAction::OpenFile(cfg.clone())),
                    fix_label: Some("Open XML".into()),
                });
            }
        }
    }

    (items, penalty)
}

pub fn apply_fix(action: &FixAction) -> Result<String, String> {
    match action {
        FixAction::ForceGpu { exe_paths } => {
            for p in exe_paths {
                set_nvidia_forced(p)?;
            }
            Ok(format!("Forced GTX 1650 on {} executable(s)", exe_paths.len()))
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
        FixAction::ApplyRdr2Dx12 { xml_path } => {
            let content =
                fs::read_to_string(xml_path).map_err(|e| format!("Read failed: {e}"))?;
            let backup = format!("{xml_path}.bak");
            if !Path::new(&backup).exists() {
                let _ = fs::write(&backup, &content);
            }
            let updated = content.replace("kSettingAPI_Vulkan", "kSettingAPI_DX12");
            fs::write(xml_path, updated).map_err(|e| format!("Write failed: {e}"))?;
            Ok("Switched RDR2 API to DX12 (backup saved as .bak)".into())
        }
        FixAction::ClearRdr2ShaderCache { settings_dir } => {
            let mut removed = 0usize;
            if let Ok(entries) = fs::read_dir(settings_dir) {
                for entry in entries.flatten() {
                    let fname = entry.file_name().to_string_lossy().to_lowercase();
                    if fname.starts_with("sga_") {
                        if fs::remove_file(entry.path()).is_ok() {
                            removed += 1;
                        }
                    }
                }
            }
            Ok(format!("Cleared {removed} RDR2 shader cache file(s)"))
        }
        FixAction::SetGotDrsTarget60 => {
            let hkcu = RegKey::predef(HKEY_CURRENT_USER);
            let key = hkcu
                .open_subkey_with_flags(GOT_GFX_SUBKEY, KEY_WRITE)
                .map_err(|e| format!("Registry open failed: {e}"))?;
            key.set_value("DynamicResolutionTargetFPS", &60u32)
                .map_err(|e| format!("Registry write failed: {e}"))?;
            Ok("Set Ghost of Tsushima DRS target to 60 FPS".into())
        }
        FixAction::TuneBloodborneIni { ini_path } => {
            let content =
                fs::read_to_string(ini_path).map_err(|e| format!("Read failed: {e}"))?;
            let backup = format!("{ini_path}.bak");
            if !Path::new(&backup).exists() {
                let _ = fs::write(&backup, &content);
            }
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
            fs::write(ini_path, out_lines.join("\r\n"))
                .map_err(|e| format!("Write failed: {e}"))?;
            Ok("Tuned bbport.ini to 1280x720 + fsr3 + preset 1 (backup saved as .bak)".into())
        }
        FixAction::OpenFile(path) => {
            crate::system_ops::open_file_default(path);
            Ok("Opened config file".into())
        }
    }
}

fn scan_top_ram_apps() -> Vec<ProcessRamItem> {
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

    items.sort_by(|a, b| b.ram_mb.cmp(&a.ram_mb));
    items.truncate(6);
    items
}

pub fn build_antigravity_prompt(
    report: &OptimizerReport,
    store: &LibraryStore,
    stats: &HardwareStats,
) -> String {
    let mut lines = Vec::new();
    lines.push("Help me optimize my gaming PC / game performance based on this live Game Hub diagnostic snapshot:".to_string());
    lines.push(String::new());
    lines.push(format!("### PC Status (Health Score: {}/100)", report.score));
    if !stats.gpu_name.is_empty() {
        let temp = stats
            .gpu_temp_c
            .map(|t| format!("{t}°C"))
            .unwrap_or_else(|| "--".into());
        let pwr = match (stats.gpu_power_w, stats.gpu_power_limit_w) {
            (Some(d), Some(l)) => format!("{d:.1}W / {l:.0}W limit"),
            (Some(d), None) => format!("{d:.1}W"),
            _ => "--".into(),
        };
        let clk = stats
            .gpu_clock_mhz
            .map(|c| format!("{c} MHz"))
            .unwrap_or_else(|| "--".into());
        let vram = match (stats.gpu_mem_used_mb, stats.gpu_mem_total_mb) {
            (Some(u), Some(t)) => format!("{u} / {t} MB"),
            _ => "--".into(),
        };
        lines.push(format!(
            "- GPU: {} | Temp: {} | Power: {} | Clock: {} | VRAM: {} | Util: {}%",
            stats.gpu_name,
            temp,
            pwr,
            clk,
            vram,
            stats.gpu_util_pct.unwrap_or(0)
        ));
    }
    lines.push(format!(
        "- CPU: {:.0}% | RAM Free: {:.1} / {:.1} GB | AC: {}",
        stats.cpu_usage_pct,
        stats.ram_free_gb,
        stats.ram_total_gb,
        match stats.power_online {
            Some(true) => "Plugged In",
            Some(false) => "On Battery",
            None => "Unknown",
        }
    ));

    if stats.is_five_watt_locked() {
        lines.push("- ALERT: GPU appears locked at ~5W / 300MHz EC fail-safe!".to_string());
    }

    lines.push(String::new());
    lines.push("### Findings".to_string());
    for f in &report.pc_findings {
        if f.severity != Severity::Ok {
            let tag = if f.severity == Severity::Critical {
                "CRITICAL"
            } else {
                "WARN"
            };
            lines.push(format!("- [{tag}] {}: {}", f.title, f.detail));
        }
    }
    for (_id, name, findings) in &report.game_findings {
        for f in findings {
            if f.severity != Severity::Ok {
                let tag = if f.severity == Severity::Critical {
                    "CRITICAL"
                } else {
                    "WARN"
                };
                lines.push(format!("- [{tag}] {name} — {}: {}", f.title, f.detail));
            }
        }
    }

    if !report.top_ram_apps.is_empty() {
        lines.push(String::new());
        lines.push("### Top Background RAM Apps".to_string());
        for p in &report.top_ram_apps {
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
    lines.push("Tell me the best exact settings and fixes for smoother FPS and no crashes.".to_string());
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
