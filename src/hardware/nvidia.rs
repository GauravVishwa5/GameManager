use super::GpuTelemetry;
use crate::models::GpuVendor;
use std::os::windows::process::CommandExt;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Queries NVIDIA GPU sensors via `nvidia-smi` without flashing a console window.
/// Returns `None` gracefully if NVIDIA drivers or `nvidia-smi` are unavailable.
pub fn poll_nvidia() -> Option<GpuTelemetry> {
    let out = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,temperature.gpu,power.draw,clocks.gr,memory.used,memory.total,utilization.gpu,clocks_event_reasons.sw_power_cap,clocks_event_reasons.sw_thermal_slowdown",
            "--format=csv,noheader,nounits",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;

    if !out.status.success() {
        return None;
    }

    let line = String::from_utf8_lossy(&out.stdout);
    let first = line.lines().next()?;
    let cols: Vec<&str> = first.split(',').map(|s| s.trim()).collect();
    if cols.len() < 9 || cols[0].is_empty() {
        return None;
    }

    let parse_opt_u32 = |s: &str| -> Option<u32> {
        if s.eq_ignore_ascii_case("N/A") || s.contains("Not Supported") {
            None
        } else {
            s.parse::<u32>().ok()
        }
    };
    let parse_opt_f32 = |s: &str| -> Option<f32> {
        if s.eq_ignore_ascii_case("N/A") || s.contains("Not Supported") {
            None
        } else {
            s.parse::<f32>().ok()
        }
    };
    let parse_flag = |s: &str| -> Option<bool> {
        if s.eq_ignore_ascii_case("Active") {
            Some(true)
        } else if s.eq_ignore_ascii_case("Not Active") {
            Some(false)
        } else {
            None
        }
    };

    let mut telemetry = GpuTelemetry {
        vendor: GpuVendor::Nvidia,
        name: cols[0].to_string(),
        temp_c: parse_opt_u32(cols[1]),
        power_w: parse_opt_f32(cols[2]),
        power_limit_w: None,
        clock_mhz: parse_opt_u32(cols[3]),
        mem_used_mb: parse_opt_u32(cols[4]),
        mem_total_mb: parse_opt_u32(cols[5]),
        util_pct: parse_opt_u32(cols[6]),
        sw_power_cap: parse_flag(cols[7]),
        sw_thermal_slowdown: parse_flag(cols[8]),
    };

    // Query Current Power Limit (detects laptop EC power-cap locks like 5.00 W)
    if let Ok(pwr_out) = Command::new("nvidia-smi")
        .args(["-q", "-d", "POWER"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        if pwr_out.status.success() {
            let text = String::from_utf8_lossy(&pwr_out.stdout);
            for l in text.lines() {
                let trimmed = l.trim();
                if let Some(rest) = trimmed.strip_prefix("Current Power Limit") {
                    if let Some(val) = rest.split(':').nth(1) {
                        let num = val.trim().trim_end_matches('W').trim();
                        if let Ok(w) = num.parse::<f32>() {
                            telemetry.power_limit_w = Some(w);
                            break;
                        }
                    }
                }
            }
        }
    }

    Some(telemetry)
}
