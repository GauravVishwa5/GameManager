use crate::models::GameEntry;
use crate::statistics::database::{CrashRecord, StatsDb};
use crate::system_ops::now_unix_secs;
use serde::Deserialize;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Deserialize)]
struct RawWinEvent {
    #[serde(rename = "Id")]
    id: u32,
    #[serde(rename = "TimeUnix")]
    time_unix: Option<u64>,
    #[serde(rename = "Message")]
    message: Option<String>,
}

/// Reads recent Windows Application Error (1000) and Hang (1002) events and matches
/// them against games in the user's library. Stores genuine matches into SQLite.
pub fn scan_windows_crash_events(games: &[GameEntry]) -> Result<usize, String> {
    let ps = r#"
$events = Get-WinEvent -FilterHashtable @{LogName='Application'; Id=1000,1002; StartTime=(Get-Date).AddDays(-30)} -MaxEvents 60 -ErrorAction SilentlyContinue
$out = @()
foreach ($e in $events) {
    $unix = [int64]([DateTimeOffset]$e.TimeCreated).ToUnixTimeSeconds()
    $out += [PSCustomObject]@{ Id = $e.Id; TimeUnix = $unix; Message = ($e.Message -replace "`r`n"," | ") }
}
$out | ConvertTo-Json -Compress
"#;

    let output = Command::new("powershell")
        .args(["-NoProfile", "-Command", ps])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Failed querying Windows Event Log: {e}"))?;

    if !output.status.success() {
        return Ok(0);
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if raw.is_empty() || raw == "null" {
        return Ok(0);
    }

    let events: Vec<RawWinEvent> = if raw.starts_with('[') {
        serde_json::from_str(&raw).unwrap_or_default()
    } else {
        serde_json::from_str::<RawWinEvent>(&raw)
            .map(|e| vec![e])
            .unwrap_or_default()
    };

    let db = StatsDb::open_default().map_err(|e| format!("DB open failed: {e}"))?;
    let mut added = 0usize;

    for ev in events {
        let msg = ev.message.unwrap_or_default();
        let lower_msg = msg.to_lowercase();
        if lower_msg.is_empty() {
            continue;
        }

        for g in games {
            let exe_name = Path::new(&g.exe_path)
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let watch_name = g
                .watch_process_name
                .as_deref()
                .unwrap_or("")
                .to_lowercase();

            let matched = (!exe_name.is_empty() && lower_msg.contains(&exe_name))
                || (!watch_name.is_empty() && lower_msg.contains(&watch_name));
            if !matched {
                continue;
            }

            let summary = if ev.id == 1002 {
                "Application Hang (Event 1002)".to_string()
            } else {
                "Application Crash (Event 1000)".to_string()
            };

            let rec = CrashRecord {
                id: 0,
                game_id: g.id.clone(),
                game_name: g.name.clone(),
                exe_path: g.exe_path.clone(),
                occurred_at: ev.time_unix.unwrap_or_else(now_unix_secs),
                source: "Windows Event Log".to_string(),
                summary,
                details: msg.chars().take(500).collect(),
                log_path: g.config_path.clone(),
            };
            if let Ok(id) = db.insert_crash(&rec) {
                if id > 0 {
                    added += 1;
                }
            }
            break;
        }
    }

    Ok(added)
}

pub fn troubleshooting_tips_for_crash(rec: &CrashRecord) -> Vec<&'static str> {
    let lower = rec.details.to_lowercase();
    let mut tips = Vec::new();
    if lower.contains("nvoglv") || lower.contains("nvwgf") || lower.contains("d3d12") || lower.contains("vulkan") {
        tips.push("Update NVIDIA graphics driver or switch rendering API (e.g. Vulkan <-> DX12).");
    }
    if lower.contains("0xc0000005") {
        tips.push("Access violation (0xc0000005): verify game files, close overlays, or reduce graphics preset.");
    }
    if lower.contains("out of memory") || lower.contains("virtual") || lower.contains("bad_alloc") {
        tips.push("Increase Windows pagefile and close browsers before launching.");
    }
    if rec.summary.contains("Hang") {
        tips.push("Game stopped responding: check GPU thermals, background CPU spikes, or disable fullscreen optimizations.");
    }
    if tips.is_empty() {
        tips.push("Check the game log file, ensure dedicated GPU is forced, and run Smart Optimizer checks.");
    }
    tips
}
