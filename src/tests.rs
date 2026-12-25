use crate::config_manager::{
    backup::{create_backup, list_backups, restore_backup},
    diff_lines,
};
use crate::library::{find_duplicates, sort_games, steam, SortBy};
use crate::models::{
    format_timestamp, AppSettings, GameCategory, GameEntry, GameSource, HardwareStats,
    LibraryStore, PerformanceProfileKind,
};
use crate::performance::{
    diagnostics::run_diagnostics,
    profiles::{apply_profile, restore_default_profile, rollback_previous_profile},
};
use crate::statistics::{
    database::{ActiveSessionRow, CrashRecord, SessionRecord, StatsDb},
    reports::summarize_sessions,
};
use std::fs;
use std::path::PathBuf;

fn sample_game(id: &str, name: &str, exe: &str, play: u64, last: Option<u64>) -> GameEntry {
    GameEntry {
        id: id.into(),
        name: name.into(),
        exe_path: exe.into(),
        working_dir: ".".into(),
        args: String::new(),
        category: GameCategory::PcGame,
        config_path: None,
        cover_path: None,
        watch_process_name: None,
        playtime_seconds: play,
        last_played_ts: last,
        launch_count: 1,
        is_favorite: false,
        collections: Vec::new(),
        source: GameSource::Manual,
        install_dir: None,
        store_app_id: None,
    }
}

#[test]
fn test_steam_vdf_and_acf_parsing() {
    let vdf = r#"
    "libraryfolders"
    {
        "0" { "path" "C:\\Program Files (x86)\\Steam" }
        "1" { "path" "D:\\SteamLibrary" }
    }
    "#;
    let paths = steam::parse_vdf_paths(vdf);
    assert_eq!(paths.len(), 2);
    assert_eq!(paths[1], r"D:\SteamLibrary");

    let acf = r#"
    "AppState"
    {
        "appid" "1245620"
        "name" "ELDEN RING"
        "installdir" "ELDEN RING"
    }
    "#;
    let parsed = steam::parse_app_manifest(acf).unwrap();
    assert_eq!(parsed.0, "1245620");
    assert_eq!(parsed.1, "ELDEN RING");
    assert_eq!(parsed.2, "ELDEN RING");
}

#[test]
fn test_format_timestamp() {
    assert_eq!(format_timestamp(0), "Never");
    assert_eq!(format_timestamp(1_700_000_000), "2023-11-14 22:13");
}

#[test]
fn test_duplicates_and_sorting() {
    let mut games = vec![
        sample_game("1", "Cyberpunk 2077", "C:\\a.exe", 120, Some(100)),
        sample_game("2", "cyberpunk 2077", "D:\\b.exe", 600, Some(500)),
        sample_game("3", "Alpha Game", "E:\\c.exe", 300, Some(200)),
    ];
    let dups = find_duplicates(&games);
    assert_eq!(dups.len(), 1);
    assert_eq!(dups[0].len(), 2);

    sort_games(&mut games, SortBy::Name);
    assert_eq!(games[0].name, "Alpha Game");
    sort_games(&mut games, SortBy::Playtime);
    assert_eq!(games[0].id, "2");
    sort_games(&mut games, SortBy::LastPlayed);
    assert_eq!(games[0].id, "2");
}

#[test]
fn test_diff_lines() {
    let old = "upscaler=fsr4\npreset=3\n";
    let new = "upscaler=fsr3\npreset=1\n";
    let d = diff_lines(old, new);
    assert_eq!(d.len(), 4);
    assert_eq!(d[0], ('-', "upscaler=fsr4".into()));
    assert_eq!(d[1], ('+', "upscaler=fsr3".into()));
}

#[test]
fn test_profile_apply_rollback_and_defaults() {
    let mut s = AppSettings::default();
    assert_eq!(s.active_profile, PerformanceProfileKind::Balanced);
    apply_profile(&mut s, PerformanceProfileKind::BatterySaver);
    assert_eq!(s.active_profile, PerformanceProfileKind::BatterySaver);
    assert!(!s.auto_force_nvidia);
    assert_eq!(s.poll_interval_ms, 6000);

    let prev = rollback_previous_profile(&mut s);
    assert_eq!(prev, Some(PerformanceProfileKind::Balanced));
    assert!(s.auto_force_nvidia);

    apply_profile(&mut s, PerformanceProfileKind::Performance);
    restore_default_profile(&mut s);
    assert_eq!(s.active_profile, PerformanceProfileKind::Balanced);
}

#[test]
fn test_unavailable_sensors_do_not_penalize_score() {
    let store = LibraryStore::default();
    let stats = HardwareStats::default(); // all sensors None
    let rep = run_diagnostics(&store, &stats, None);
    assert_eq!(rep.score, 100);
    assert!(rep.deductions.is_empty());
}

#[test]
fn test_sqlite_sessions_recovery_and_crash_dedup() {
    let tmp = std::env::temp_dir().join("game_hub_v020_test.db");
    let _ = fs::remove_file(&tmp);

    let db = StatsDb::open(&tmp).unwrap();
    db.upsert_active_session(&ActiveSessionRow {
        game_id: "g1".into(),
        game_name: "Test Game".into(),
        exe_path: "D:\\test.exe".into(),
        started_at: 1000,
        last_heartbeat: 1300,
        avg_gpu_util: Some(75.0),
        max_gpu_temp: Some(72),
        avg_cpu_util: Some(45.0),
        max_ram_used_gb: Some(8.2),
        avg_gpu_power_w: Some(42.5),
    })
    .unwrap();

    let recovered = db.recover_incomplete_sessions().unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].duration_secs, 300);
    assert_eq!(recovered[0].exit_status, "recovered_incomplete");

    let sessions = db.list_sessions(10).unwrap();
    assert_eq!(sessions.len(), 1);
    let summary = summarize_sessions(&sessions);
    assert_eq!(summary.total_seconds, 300);
    assert_eq!(summary.session_count, 1);

    // Insert crash twice -> deduplicates cleanly
    let crash = CrashRecord {
        id: 0,
        game_id: "g1".into(),
        game_name: "Test Game".into(),
        exe_path: "D:\\test.exe".into(),
        occurred_at: 2000,
        source: "Test".into(),
        summary: "Event 1000".into(),
        details: "Fault".into(),
        log_path: None,
    };
    assert!(db.insert_crash(&crash).unwrap() > 0);
    assert_eq!(db.insert_crash(&crash).unwrap(), 0);
    assert_eq!(db.list_crashes(10).unwrap().len(), 1);

    // Insert normal session
    db.insert_session(&SessionRecord {
        id: 0,
        game_id: "g1".into(),
        game_name: "Test Game".into(),
        exe_path: "D:\\test.exe".into(),
        started_at: 2100,
        ended_at: 2200,
        duration_secs: 100,
        avg_gpu_util: None,
        max_gpu_temp: None,
        avg_cpu_util: None,
        max_ram_used_gb: None,
        avg_gpu_power_w: None,
        warnings: Vec::new(),
        exit_status: "normal".into(),
    })
    .unwrap();
    assert_eq!(db.list_sessions(10).unwrap().len(), 2);

    drop(db);
    let _ = fs::remove_file(&tmp);
}

#[test]
fn test_config_backup_and_restore_roundtrip() {
    let dir: PathBuf = std::env::temp_dir().join("game_hub_cfg_test");
    let _ = fs::create_dir_all(&dir);
    let cfg = dir.join("test_game.ini");
    fs::write(&cfg, "preset=3\n").unwrap();

    let gid = "unit_test_cfg_game";
    let bk = create_backup(gid, &cfg, 5).unwrap();
    assert!(bk.is_file());
    fs::write(&cfg, "preset=1\n").unwrap();
    assert_eq!(fs::read_to_string(&cfg).unwrap(), "preset=1\n");

    restore_backup(gid, &bk, &cfg).unwrap();
    assert_eq!(fs::read_to_string(&cfg).unwrap(), "preset=3\n");
    assert!(!list_backups(gid).is_empty());

    let _ = fs::remove_file(&cfg);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_firewall_rule_prefix_and_targets() {
    use crate::firewall::{rule_prefix_for_game, target_exes_for_game};
    assert_eq!(rule_prefix_for_game("far cry:5/id"), "GameHub_Block_far_cry_5_id");
    let g = sample_game("g1", "Test", r"D:\NonExistent\Launcher.exe", 0, None);
    let targets = target_exes_for_game(&g);
    assert_eq!(targets, vec![r"D:\NonExistent\Launcher.exe"]);
}

#[test]
fn test_startup_window_defaults_and_compat() {
    let s = AppSettings::default();
    assert!(s.open_maximized);
    assert!(s.hide_and_restore_on_game);
    assert!(!s.launch_minimized);

    // Older library.json without the new fields should deserialize with new defaults
    let legacy = r#"{"auto_force_nvidia":true,"minimize_on_launch":false,"scan_dirs":[]}"#;
    let parsed: AppSettings = serde_json::from_str(legacy).unwrap();
    assert!(parsed.open_maximized);
    assert!(parsed.hide_and_restore_on_game);
}
