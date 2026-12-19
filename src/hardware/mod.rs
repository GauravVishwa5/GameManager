pub mod amd;
pub mod cpu;
pub mod intel;
pub mod memory;
pub mod nvidia;

use crate::models::{GpuVendor, HardwareStats};
use crate::system_ops::now_unix_secs;
use std::collections::VecDeque;
use sysinfo::{Components, Disks, System};

pub const HISTORY_LEN: usize = 60;

#[derive(Debug, Clone, Default)]
pub struct GpuTelemetry {
    pub vendor: GpuVendor,
    pub name: String,
    pub temp_c: Option<u32>,
    pub power_w: Option<f32>,
    pub power_limit_w: Option<f32>,
    pub clock_mhz: Option<u32>,
    pub mem_used_mb: Option<u32>,
    pub mem_total_mb: Option<u32>,
    pub util_pct: Option<u32>,
    pub sw_power_cap: Option<bool>,
    pub sw_thermal_slowdown: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct HardwareHistory {
    pub gpu_util: VecDeque<Option<f32>>,
    pub gpu_temp: VecDeque<Option<f32>>,
    pub cpu_util: VecDeque<Option<f32>>,
    pub ram_pct: VecDeque<Option<f32>>,
}

impl HardwareHistory {
    pub fn push(&mut self, s: &HardwareStats) {
        push_cap(&mut self.gpu_util, s.gpu_util_pct.map(|v| v as f32));
        push_cap(&mut self.gpu_temp, s.gpu_temp_c.map(|v| v as f32));
        push_cap(&mut self.cpu_util, s.cpu_usage_pct);
        push_cap(&mut self.ram_pct, s.ram_usage_pct);
    }
}

fn push_cap(q: &mut VecDeque<Option<f32>>, val: Option<f32>) {
    if q.len() >= HISTORY_LEN {
        q.pop_front();
    }
    q.push_back(val);
}

/// Stateful background hardware poller using modular vendor providers.
pub struct HardwareMonitor {
    sys: System,
    disks: Disks,
    components: Components,
    cached_adapters: Vec<(GpuVendor, String)>,
    adapters_checked: bool,
    cpu_warmup_done: bool,
    tick_count: u64,
}

impl HardwareMonitor {
    pub fn new() -> Self {
        let mut sys = System::new();
        sys.refresh_cpu_all();
        sys.refresh_memory();
        let disks = Disks::new_with_refreshed_list();
        let components = Components::new_with_refreshed_list();
        Self {
            sys,
            disks,
            components,
            cached_adapters: Vec::new(),
            adapters_checked: false,
            cpu_warmup_done: false,
            tick_count: 0,
        }
    }

    pub fn poll(&mut self) -> HardwareStats {
        let mut stats = HardwareStats {
            sampled_at_ts: now_unix_secs(),
            ..Default::default()
        };

        // CPU metrics
        let cpu_info = cpu::poll_cpu(&mut self.sys, &mut self.components, self.cpu_warmup_done);
        self.cpu_warmup_done = true;
        stats.cpu_name = cpu_info.name;
        stats.cpu_usage_pct = cpu_info.usage_pct;
        stats.cpu_clock_mhz = cpu_info.clock_mhz;
        stats.cpu_temp_c = cpu_info.temp_c;

        // RAM, Disks & Power/Battery
        let mem = memory::poll_memory(&mut self.sys);
        stats.ram_total_gb = mem.total_gb;
        stats.ram_used_gb = mem.used_gb;
        stats.ram_free_gb = mem.free_gb;
        stats.ram_usage_pct = mem.usage_pct;

        // Refresh disks every poll cycle or every 4 ticks to stay ultra light
        if self.tick_count.is_multiple_of(4) {
            stats.disks = memory::poll_disks(&mut self.disks);
        } else {
            stats.disks = memory::snapshot_disks(&self.disks);
        }

        let pwr = memory::poll_power_status();
        stats.power_online = pwr.ac_online;
        stats.battery_pct = pwr.battery_pct;
        stats.battery_charging = pwr.charging;

        // Discover non-NVIDIA adapters once (WMI/CIM query is relatively slow)
        if !self.adapters_checked {
            self.cached_adapters = discover_all_adapters();
            self.adapters_checked = true;
        }

        // Primary GPU provider priority: NVIDIA -> AMD -> Intel
        if let Some(nv) = nvidia::poll_nvidia() {
            stats.gpu_vendor = nv.vendor;
            stats.gpu_name = nv.name;
            stats.gpu_temp_c = nv.temp_c;
            stats.gpu_power_w = nv.power_w;
            stats.gpu_power_limit_w = nv.power_limit_w;
            stats.gpu_clock_mhz = nv.clock_mhz;
            stats.gpu_mem_used_mb = nv.mem_used_mb;
            stats.gpu_mem_total_mb = nv.mem_total_mb;
            stats.gpu_util_pct = nv.util_pct;
            stats.sw_power_cap = nv.sw_power_cap;
            stats.sw_thermal_slowdown = nv.sw_thermal_slowdown;
            stats.secondary_gpus = self
                .cached_adapters
                .iter()
                .filter(|(v, n)| *v != GpuVendor::Nvidia && !n.eq_ignore_ascii_case(&stats.gpu_name))
                .map(|(_, n)| n.clone())
                .collect();
        } else if let Some(amd_gpu) = amd::poll_amd(&self.cached_adapters) {
            stats.gpu_vendor = amd_gpu.vendor;
            stats.gpu_name = amd_gpu.name;
            stats.gpu_temp_c = amd_gpu.temp_c;
            stats.gpu_power_w = amd_gpu.power_w;
            stats.gpu_power_limit_w = amd_gpu.power_limit_w;
            stats.gpu_clock_mhz = amd_gpu.clock_mhz;
            stats.gpu_mem_used_mb = amd_gpu.mem_used_mb;
            stats.gpu_mem_total_mb = amd_gpu.mem_total_mb;
            stats.gpu_util_pct = amd_gpu.util_pct;
            stats.secondary_gpus = self
                .cached_adapters
                .iter()
                .filter(|(_, n)| !n.eq_ignore_ascii_case(&stats.gpu_name))
                .map(|(_, n)| n.clone())
                .collect();
        } else if let Some(intel_gpu) = intel::poll_intel(&self.cached_adapters) {
            stats.gpu_vendor = intel_gpu.vendor;
            stats.gpu_name = intel_gpu.name;
            stats.gpu_temp_c = intel_gpu.temp_c;
            stats.gpu_power_w = intel_gpu.power_w;
            stats.gpu_power_limit_w = intel_gpu.power_limit_w;
            stats.gpu_clock_mhz = intel_gpu.clock_mhz;
            stats.gpu_mem_used_mb = intel_gpu.mem_used_mb;
            stats.gpu_mem_total_mb = intel_gpu.mem_total_mb;
            stats.gpu_util_pct = intel_gpu.util_pct;
            stats.secondary_gpus = self
                .cached_adapters
                .iter()
                .filter(|(_, n)| !n.eq_ignore_ascii_case(&stats.gpu_name))
                .map(|(_, n)| n.clone())
                .collect();
        }

        self.tick_count = self.tick_count.wrapping_add(1);
        stats
    }
}

fn discover_all_adapters() -> Vec<(GpuVendor, String)> {
    let mut out = Vec::new();
    let mut raw_names = amd::query_video_controller_names();
    if raw_names.is_empty() {
        raw_names = intel::query_video_controller_names_fallback();
    }
    for name in raw_names {
        let lower = name.to_lowercase();
        let vendor = if lower.contains("nvidia") {
            GpuVendor::Nvidia
        } else if lower.contains("amd") || lower.contains("radeon") || lower.contains("ati ") {
            GpuVendor::Amd
        } else if lower.contains("intel") {
            GpuVendor::Intel
        } else {
            GpuVendor::Unknown
        };
        if !out.iter().any(|(_, n): &(GpuVendor, String)| n.eq_ignore_ascii_case(&name)) {
            out.push((vendor, name));
        }
    }
    out
}

pub fn fmt_opt_u32(v: Option<u32>, suffix: &str) -> String {
    v.map(|n| format!("{n}{suffix}")).unwrap_or_else(|| "N/A".into())
}

pub fn fmt_opt_f32(v: Option<f32>, decimals: usize, suffix: &str) -> String {
    v.map(|n| format!("{n:.decimals$}{suffix}"))
        .unwrap_or_else(|| "N/A".into())
}
