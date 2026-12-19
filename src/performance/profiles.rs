use crate::models::{AppSettings, PerformanceProfileKind, ProfileSnapshot};
use crate::system_ops::now_unix_secs;

#[derive(Debug, Clone)]
pub struct ProfileSpec {
    pub title: &'static str,
    pub description: &'static str,
    pub auto_force_nvidia: bool,
    pub minimize_on_launch: bool,
    pub poll_interval_ms: u64,
    pub low_ram_warning_gb: f32,
    pub gpu_temp_warning_c: u32,
    pub auto_backup_configs: bool,
}

pub fn spec_for_profile(kind: PerformanceProfileKind, settings: &AppSettings) -> ProfileSpec {
    match kind {
        PerformanceProfileKind::Balanced => ProfileSpec {
            title: "Balanced",
            description: "Default everyday mode: forces dedicated GPU on launch, moderate 2.5s telemetry polling, standard RAM/thermal warnings, automatic config backups.",
            auto_force_nvidia: true,
            minimize_on_launch: false,
            poll_interval_ms: 2500,
            low_ram_warning_gb: 3.5,
            gpu_temp_warning_c: 82,
            auto_backup_configs: true,
        },
        PerformanceProfileKind::Performance => ProfileSpec {
            title: "Performance",
            description: "Game-focused monitoring: forces dedicated GPU, minimizes Game Hub on launch to reduce overhead, slower 4.0s polling while gaming, stricter RAM/thermal alerts.",
            auto_force_nvidia: true,
            minimize_on_launch: true,
            poll_interval_ms: 4000,
            low_ram_warning_gb: 4.5,
            gpu_temp_warning_c: 80,
            auto_backup_configs: true,
        },
        PerformanceProfileKind::BatterySaver => ProfileSpec {
            title: "Battery Saver",
            description: "Quiet portable mode: avoids forcing dedicated GPU automatically so integrated graphics save power, gentle 6.0s polling, early thermal alerts.",
            auto_force_nvidia: false,
            minimize_on_launch: true,
            poll_interval_ms: 6000,
            low_ram_warning_gb: 3.0,
            gpu_temp_warning_c: 76,
            auto_backup_configs: true,
        },
        PerformanceProfileKind::Custom => ProfileSpec {
            title: "Custom",
            description: "User-defined profile with individual controls for GPU forcing, polling interval, warning thresholds, and backup behavior.",
            auto_force_nvidia: settings.custom_profile.force_dedicated_gpu,
            minimize_on_launch: settings.custom_profile.minimize_on_launch,
            poll_interval_ms: settings.custom_profile.poll_interval_ms.clamp(1000, 15000),
            low_ram_warning_gb: settings.custom_profile.low_ram_warning_gb.clamp(1.0, 12.0),
            gpu_temp_warning_c: settings.custom_profile.gpu_temp_warning_c.clamp(65, 95),
            auto_backup_configs: settings.custom_profile.auto_backup_configs,
        },
    }
}

pub fn apply_profile(settings: &mut AppSettings, target: PerformanceProfileKind) -> ProfileSpec {
    // Save previous configuration automatically so every switch is reversible
    settings.previous_profile_snapshot = Some(ProfileSnapshot {
        profile_kind: settings.active_profile,
        auto_force_nvidia: settings.auto_force_nvidia,
        minimize_on_launch: settings.minimize_on_launch,
        poll_interval_ms: settings.poll_interval_ms,
        low_ram_warning_gb: settings.low_ram_warning_gb,
        gpu_temp_warning_c: settings.gpu_temp_warning_c,
        auto_backup_configs: settings.auto_backup_configs,
        saved_at_ts: now_unix_secs(),
    });

    let spec = spec_for_profile(target, settings);
    settings.active_profile = target;
    settings.auto_force_nvidia = spec.auto_force_nvidia;
    settings.minimize_on_launch = spec.minimize_on_launch;
    settings.poll_interval_ms = spec.poll_interval_ms;
    settings.low_ram_warning_gb = spec.low_ram_warning_gb;
    settings.gpu_temp_warning_c = spec.gpu_temp_warning_c;
    settings.auto_backup_configs = spec.auto_backup_configs;
    spec
}

pub fn rollback_previous_profile(settings: &mut AppSettings) -> Option<PerformanceProfileKind> {
    let prev = settings.previous_profile_snapshot.take()?;
    settings.active_profile = prev.profile_kind;
    settings.auto_force_nvidia = prev.auto_force_nvidia;
    settings.minimize_on_launch = prev.minimize_on_launch;
    settings.poll_interval_ms = prev.poll_interval_ms;
    settings.low_ram_warning_gb = prev.low_ram_warning_gb;
    settings.gpu_temp_warning_c = prev.gpu_temp_warning_c;
    settings.auto_backup_configs = prev.auto_backup_configs;
    Some(prev.profile_kind)
}

pub fn restore_default_profile(settings: &mut AppSettings) {
    apply_profile(settings, PerformanceProfileKind::Balanced);
}
