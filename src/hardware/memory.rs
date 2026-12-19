use crate::models::DiskSummary;
use sysinfo::{Disks, System};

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
    fn GetSystemPowerStatus(lp_system_power_status: *mut SystemPowerStatus) -> i32;
}

pub struct MemorySample {
    pub total_gb: Option<f32>,
    pub used_gb: Option<f32>,
    pub free_gb: Option<f32>,
    pub usage_pct: Option<f32>,
}

pub struct PowerSample {
    pub ac_online: Option<bool>,
    pub battery_pct: Option<u8>,
    pub charging: Option<bool>,
}

pub fn poll_memory(sys: &mut System) -> MemorySample {
    sys.refresh_memory();
    let total = sys.total_memory();
    if total == 0 {
        return MemorySample {
            total_gb: None,
            used_gb: None,
            free_gb: None,
            usage_pct: None,
        };
    }
    let avail = sys.available_memory();
    let used = total.saturating_sub(avail);
    let total_gb = total as f32 / 1_073_741_824.0;
    let free_gb = avail as f32 / 1_073_741_824.0;
    let used_gb = used as f32 / 1_073_741_824.0;
    let usage_pct = (used as f64 / total as f64 * 100.0) as f32;

    MemorySample {
        total_gb: Some(total_gb),
        used_gb: Some(used_gb),
        free_gb: Some(free_gb),
        usage_pct: Some(usage_pct.clamp(0.0, 100.0)),
    }
}

pub fn poll_disks(disks: &mut Disks) -> Vec<DiskSummary> {
    disks.refresh(false);
    snapshot_disks(disks)
}

pub fn snapshot_disks(disks: &Disks) -> Vec<DiskSummary> {
    let mut out = Vec::new();
    for d in disks.list() {
        let total = d.total_space();
        if total == 0 {
            continue;
        }
        let mount = d.mount_point().to_string_lossy().to_string();
        if out.iter().any(|x: &DiskSummary| x.mount == mount) {
            continue;
        }
        out.push(DiskSummary {
            mount,
            total_gb: total as f32 / 1_073_741_824.0,
            free_gb: d.available_space() as f32 / 1_073_741_824.0,
        });
    }
    out.sort_by(|a, b| a.mount.cmp(&b.mount));
    out
}

pub fn poll_power_status() -> PowerSample {
    let mut status = SystemPowerStatus {
        ac_line_status: 255,
        battery_flag: 255,
        battery_life_percent: 255,
        system_status_flag: 0,
        battery_life_time: 0,
        battery_full_life_time: 0,
    };
    let ok = unsafe { GetSystemPowerStatus(&mut status) };
    if ok == 0 {
        return PowerSample {
            ac_online: None,
            battery_pct: None,
            charging: None,
        };
    }

    let ac_online = match status.ac_line_status {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };

    // 128 = no system battery (desktop or missing/dead battery), 255 = unknown
    let no_battery = status.battery_flag != 255 && (status.battery_flag & 128) != 0;
    let battery_pct = if no_battery || status.battery_life_percent > 100 {
        None
    } else {
        Some(status.battery_life_percent)
    };

    let charging = if no_battery || status.battery_flag == 255 {
        None
    } else {
        Some((status.battery_flag & 8) != 0)
    };

    PowerSample {
        ac_online,
        battery_pct,
        charging,
    }
}
