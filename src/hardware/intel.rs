use super::GpuTelemetry;
use crate::models::GpuVendor;

/// Best-effort Intel GPU discovery on Windows.
/// Temperature/power/clock sensors require Intel IGCL/vendor drivers and report `None` (`N/A`)
/// when unavailable.
pub fn poll_intel(adapters: &[(GpuVendor, String)]) -> Option<GpuTelemetry> {
    let (_, name) = adapters.iter().find(|(v, _)| *v == GpuVendor::Intel)?;

    Some(GpuTelemetry {
        vendor: GpuVendor::Intel,
        name: name.clone(),
        temp_c: None,
        power_w: None,
        power_limit_w: None,
        clock_mhz: None,
        mem_used_mb: None,
        mem_total_mb: None,
        util_pct: None,
        sw_power_cap: None,
        sw_thermal_slowdown: None,
    })
}

/// Fallback registry adapter lookup if CIM/PowerShell fails.
pub fn query_video_controller_names_fallback() -> Vec<String> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    use winreg::RegKey;

    let mut names = Vec::new();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let class_path = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    if let Ok(class_key) = hklm.open_subkey_with_flags(class_path, KEY_READ) {
        for sub_name in class_key.enum_keys().flatten() {
            if sub_name.len() != 4 || !sub_name.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            if let Ok(sub) = class_key.open_subkey_with_flags(&sub_name, KEY_READ) {
                if let Ok(desc) = sub.get_value::<String, _>("DriverDesc") {
                    let trimmed = desc.trim();
                    if !trimmed.is_empty() {
                        names.push(trimmed.to_string());
                    }
                }
            }
        }
    }
    names
}
