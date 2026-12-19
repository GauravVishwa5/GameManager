use sysinfo::{Components, System};

pub struct CpuSample {
    pub name: String,
    pub usage_pct: Option<f32>,
    pub clock_mhz: Option<u32>,
    pub temp_c: Option<f32>,
}

pub fn poll_cpu(sys: &mut System, components: &mut Components, warmup_done: bool) -> CpuSample {
    sys.refresh_cpu_all();
    components.refresh(false);

    let cpus = sys.cpus();
    let name = cpus
        .first()
        .map(|c| c.brand().trim().to_string())
        .unwrap_or_default();

    // First sysinfo CPU poll has no delta window yet — return None instead of a fake 0% / 100% spike
    let usage_pct = if warmup_done && !cpus.is_empty() {
        Some(sys.global_cpu_usage().clamp(0.0, 100.0))
    } else {
        None
    };

    let clock_mhz = if !cpus.is_empty() {
        let sum: u64 = cpus.iter().map(|c| c.frequency()).sum();
        let avg = (sum / cpus.len() as u64) as u32;
        if avg > 0 { Some(avg) } else { None }
    } else {
        None
    };

    // Standard Windows user-mode rarely exposes CPU package temperature without a kernel driver;
    // return None ("N/A") when absent or invalid instead of inventing values.
    let temp_c = components
        .list()
        .iter()
        .filter(|c| {
            let lbl = c.label().to_lowercase();
            lbl.contains("cpu") || lbl.contains("package") || lbl.contains("core") || lbl.contains("tctl")
        })
        .filter_map(|c| c.temperature())
        .filter(|t| *t > 5.0 && *t < 125.0)
        .reduce(f32::max);

    CpuSample {
        name,
        usage_pct,
        clock_mhz,
        temp_c,
    }
}
