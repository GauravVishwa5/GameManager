use crate::models::{GameEntry, HardwareStats};
use crate::statistics::database::{ActiveSessionRow, CrashRecord, SessionRecord, StatsDb};
use crate::system_ops::{now_unix_secs, set_nvidia_forced};
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessesToUpdate, System};

#[derive(Debug, Clone)]
pub struct SessionCompletedEvent {
    pub record: SessionRecord,
    pub crash: Option<CrashRecord>,
}

/// Live telemetry accumulator for a running game session.
#[derive(Debug, Default)]
struct TelemetryAccum {
    gpu_util_sum: f64,
    gpu_util_count: u64,
    max_gpu_temp: Option<u32>,
    cpu_util_sum: f64,
    cpu_util_count: u64,
    max_ram_used_gb: Option<f32>,
    gpu_power_sum: f64,
    gpu_power_count: u64,
    saw_thermal_warn: bool,
    saw_power_warn: bool,
}

impl TelemetryAccum {
    fn push(&mut self, s: &HardwareStats) {
        if let Some(u) = s.gpu_util_pct {
            self.gpu_util_sum += u as f64;
            self.gpu_util_count += 1;
        }
        if let Some(t) = s.gpu_temp_c {
            self.max_gpu_temp = Some(self.max_gpu_temp.map_or(t, |m| m.max(t)));
            if t >= 85 {
                self.saw_thermal_warn = true;
            }
        }
        if let Some(c) = s.cpu_usage_pct {
            self.cpu_util_sum += c as f64;
            self.cpu_util_count += 1;
        }
        if let Some(r) = s.ram_used_gb {
            self.max_ram_used_gb = Some(self.max_ram_used_gb.map_or(r, |m| m.max(r)));
        }
        if let Some(p) = s.gpu_power_w {
            self.gpu_power_sum += p as f64;
            self.gpu_power_count += 1;
        }
        if s.is_five_watt_locked() || s.sw_power_cap == Some(true) {
            self.saw_power_warn = true;
        }
    }

    fn avg_gpu_util(&self) -> Option<f32> {
        (self.gpu_util_count > 0).then(|| (self.gpu_util_sum / self.gpu_util_count as f64) as f32)
    }

    fn avg_cpu_util(&self) -> Option<f32> {
        (self.cpu_util_count > 0).then(|| (self.cpu_util_sum / self.cpu_util_count as f64) as f32)
    }

    fn avg_gpu_power(&self) -> Option<f32> {
        (self.gpu_power_count > 0).then(|| (self.gpu_power_sum / self.gpu_power_count as f64) as f32)
    }
}

/// Launches a game and tracks the real game process (including launcher->game handoff,
/// multiple child processes, SQLite heartbeat recovery, telemetry sampling, and abnormal exits).
pub fn launch_and_track_session(
    game: GameEntry,
    auto_force_nvidia: bool,
    shared_stats: Arc<Mutex<HardwareStats>>,
    tx_done: Sender<SessionCompletedEvent>,
) -> Result<(), String> {
    if !Path::new(&game.exe_path).is_file() {
        return Err(format!("Executable not found: {}", game.exe_path));
    }

    if auto_force_nvidia {
        let _ = set_nvidia_forced(&game.exe_path);
        if let Some(watch) = &game.watch_process_name {
            let sibling = Path::new(&game.working_dir).join(watch);
            if sibling.is_file() {
                let _ = set_nvidia_forced(&sibling.to_string_lossy());
            }
        }
    }

    let mut cmd = Command::new(&game.exe_path);
    if Path::new(&game.working_dir).is_dir() {
        cmd.current_dir(&game.working_dir);
    }
    if !game.args.trim().is_empty() {
        cmd.args(game.args.split_whitespace());
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Could not start {}: {e}", game.name))?;
    let spawned_pid = child.id();
    let started_ts = now_unix_secs();

    std::thread::spawn(move || {
        let started = Instant::now();
        let mut accum = TelemetryAccum::default();
        let db = StatsDb::open_default().ok();

        if let Some(ref db) = db {
            let _ = db.upsert_active_session(&ActiveSessionRow {
                game_id: game.id.clone(),
                game_name: game.name.clone(),
                exe_path: game.exe_path.clone(),
                started_at: started_ts,
                last_heartbeat: started_ts,
                avg_gpu_util: None,
                max_gpu_temp: None,
                avg_cpu_util: None,
                max_ram_used_gb: None,
                avg_gpu_power_w: None,
            });
        }

        // Collect all process names that belong to this game
        let mut watch_names: Vec<String> = Vec::new();
        if let Some(w) = &game.watch_process_name {
            let lw = w.trim().to_lowercase();
            if !lw.is_empty() {
                watch_names.push(lw);
            }
        }
        if let Some(exe_name) = Path::new(&game.exe_path).file_name().and_then(|n| n.to_str()) {
            let lw = exe_name.to_lowercase();
            if !watch_names.contains(&lw) {
                watch_names.push(lw);
            }
        }
        let install_dir_lower = game
            .install_dir
            .clone()
            .unwrap_or_else(|| game.working_dir.clone())
            .to_lowercase();

        // Grace window for launcher-to-game process transitions (e.g. Launcher.exe -> RDR2.exe)
        let mut sys = System::new();
        let mut last_seen_alive = Instant::now();
        let mut launcher_exit_code: Option<i32> = None;
        let mut saw_child_game = false;
        let mut heartbeat_tick = 0u64;

        loop {
            std::thread::sleep(Duration::from_secs(2));

            // Sample latest hardware stats without blocking UI
            if let Ok(guard) = shared_stats.lock() {
                if guard.has_data() {
                    accum.push(&guard);
                }
            }

            if launcher_exit_code.is_none() {
                if let Ok(Some(status)) = child.try_wait() {
                    launcher_exit_code = status.code();
                }
            }

            sys.refresh_processes(ProcessesToUpdate::All, true);
            let root_alive = sys.process(Pid::from_u32(spawned_pid)).is_some();

            // Check any matching named game process OR child spawned from install directory
            let mut game_proc_alive = false;
            for (pid, proc_) in sys.processes() {
                if pid.as_u32() == spawned_pid {
                    continue;
                }
                let pname = proc_.name().to_string_lossy().to_lowercase();
                let matches_name = watch_names.contains(&pname);
                let matches_parent = proc_.parent() == Some(Pid::from_u32(spawned_pid));
                let matches_dir = !install_dir_lower.is_empty()
                    && proc_
                        .exe()
                        .map(|p| p.to_string_lossy().to_lowercase().starts_with(&install_dir_lower))
                        .unwrap_or(false)
                    && !pname.contains("crash")
                    && !pname.contains("unins")
                    && !pname.contains("updater");

                if matches_name || matches_parent || matches_dir {
                    game_proc_alive = true;
                    saw_child_game = true;
                    break;
                }
            }

            if root_alive || game_proc_alive {
                last_seen_alive = Instant::now();
            } else {
                // Allow a short transition window only right after launcher closes
                let grace = if !saw_child_game && started.elapsed() < Duration::from_secs(12) {
                    Duration::from_secs(6)
                } else {
                    Duration::from_secs(2)
                };
                if last_seen_alive.elapsed() >= grace {
                    break;
                }
            }

            heartbeat_tick += 1;
            if heartbeat_tick.is_multiple_of(3) {
                if let Some(ref db) = db {
                    let _ = db.upsert_active_session(&ActiveSessionRow {
                        game_id: game.id.clone(),
                        game_name: game.name.clone(),
                        exe_path: game.exe_path.clone(),
                        started_at: started_ts,
                        last_heartbeat: now_unix_secs(),
                        avg_gpu_util: accum.avg_gpu_util(),
                        max_gpu_temp: accum.max_gpu_temp,
                        avg_cpu_util: accum.avg_cpu_util(),
                        max_ram_used_gb: accum.max_ram_used_gb,
                        avg_gpu_power_w: accum.avg_gpu_power(),
                    });
                }
            }
        }

        let ended_ts = now_unix_secs();
        let duration_secs = started.elapsed().as_secs();

        let mut warnings = Vec::new();
        if accum.saw_thermal_warn {
            warnings.push("GPU reached >= 85°C during this session (thermal throttling risk).".into());
        }
        if accum.saw_power_warn {
            warnings.push("GPU power cap / EC throttling detected during this session.".into());
        }

        // Only mark abnormal exit if the launched process returned a genuine non-zero crash code
        // (and wasn't simply a launcher handing off to a child process that ran normally).
        let is_abnormal_exit = !saw_child_game
            && matches!(launcher_exit_code, Some(code) if code != 0);

        let exit_status = if is_abnormal_exit {
            warnings.push(format!(
                "Process exited abnormally (exit code {}).",
                launcher_exit_code.unwrap_or(-1)
            ));
            "crash_suspected".to_string()
        } else {
            "normal".to_string()
        };

        let mut record = SessionRecord {
            id: 0,
            game_id: game.id.clone(),
            game_name: game.name.clone(),
            exe_path: game.exe_path.clone(),
            started_at: started_ts,
            ended_at: ended_ts,
            duration_secs,
            avg_gpu_util: accum.avg_gpu_util(),
            max_gpu_temp: accum.max_gpu_temp,
            avg_cpu_util: accum.avg_cpu_util(),
            max_ram_used_gb: accum.max_ram_used_gb,
            avg_gpu_power_w: accum.avg_gpu_power(),
            warnings,
            exit_status,
        };

        let crash = if is_abnormal_exit {
            let code = launcher_exit_code.unwrap_or(-1);
            Some(CrashRecord {
                id: 0,
                game_id: game.id.clone(),
                game_name: game.name.clone(),
                exe_path: game.exe_path.clone(),
                occurred_at: ended_ts,
                source: "Process Exit".to_string(),
                summary: format!("Abnormal exit code {code}"),
                details: format!(
                    "{} exited with non-zero code {code} after {duration_secs}s.",
                    game.name
                ),
                log_path: game.config_path.clone(),
            })
        } else {
            None
        };

        if let Some(ref db) = db {
            if let Ok(id) = db.insert_session(&record) {
                record.id = id;
            }
            let _ = db.remove_active_session(&game.id);
            if let Some(ref c) = crash {
                let _ = db.insert_crash(c);
            }
        }

        let _ = tx_done.send(SessionCompletedEvent { record, crash });
    });

    Ok(())
}
