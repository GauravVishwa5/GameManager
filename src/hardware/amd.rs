use super::GpuTelemetry;
use crate::models::GpuVendor;
use std::os::windows::process::CommandExt;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Best-effort AMD GPU discovery using Windows video controller info.
/// Note: AMD temperature/power/clock sensors require ADL/ADLX vendor SDKs; unsupported
/// fields honestly report `None` (`N/A` in UI) rather than fabricated zeros.
pub fn poll_amd(adapters: &[(GpuVendor, String)]) -> Option<GpuTelemetry> {
    let (_, name) = adapters.iter().find(|(v, _)| *v == GpuVendor::Amd)?;
    let mem_total_mb = query_adapter_ram_mb(name);

    Some(GpuTelemetry {
        vendor: GpuVendor::Amd,
        name: name.clone(),
        temp_c: None,
        power_w: None,
        power_limit_w: None,
        clock_mhz: None,
        mem_used_mb: None,
        mem_total_mb,
        util_pct: None,
        sw_power_cap: None,
        sw_thermal_slowdown: None,
    })
}

/// Lists all Windows video controller adapter names via CIM (called once at startup).
pub fn query_video_controller_names() -> Vec<String> {
    let out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "Get-CimInstance Win32_VideoController | Select-Object -ExpandProperty Name",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn query_adapter_ram_mb(adapter_name: &str) -> Option<u32> {
    let escaped = adapter_name.replace('\'', "''");
    let script = format!(
        "(Get-CimInstance Win32_VideoController | Where-Object {{ $_.Name -eq '{escaped}' }} | Select-Object -First 1 -ExpandProperty AdapterRAM)"
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let bytes: u64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
    if bytes == 0 {
        None
    } else {
        Some((bytes / 1_048_576) as u32)
    }
}
