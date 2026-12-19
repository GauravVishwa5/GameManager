use crate::models::stats_db_path;
use rusqlite::{params, Connection, Result as SqlResult};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct SessionRecord {
    pub id: i64,
    pub game_id: String,
    pub game_name: String,
    pub exe_path: String,
    pub started_at: u64,
    pub ended_at: u64,
    pub duration_secs: u64,
    pub avg_gpu_util: Option<f32>,
    pub max_gpu_temp: Option<u32>,
    pub avg_cpu_util: Option<f32>,
    pub max_ram_used_gb: Option<f32>,
    pub avg_gpu_power_w: Option<f32>,
    pub warnings: Vec<String>,
    pub exit_status: String,
}

#[derive(Debug, Clone)]
pub struct ActiveSessionRow {
    pub game_id: String,
    pub game_name: String,
    pub exe_path: String,
    pub started_at: u64,
    pub last_heartbeat: u64,
    pub avg_gpu_util: Option<f32>,
    pub max_gpu_temp: Option<u32>,
    pub avg_cpu_util: Option<f32>,
    pub max_ram_used_gb: Option<f32>,
    pub avg_gpu_power_w: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct CrashRecord {
    #[allow(dead_code)]
    pub id: i64,
    pub game_id: String,
    pub game_name: String,
    pub exe_path: String,
    pub occurred_at: u64,
    pub source: String,
    pub summary: String,
    pub details: String,
    pub log_path: Option<String>,
}

pub struct StatsDb {
    conn: Connection,
}

impl StatsDb {
    pub fn open_default() -> SqlResult<Self> {
        let path = stats_db_path();
        Self::open(&path)
    }

    pub fn open(path: &Path) -> SqlResult<Self> {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        let db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    fn init_schema(&self) -> SqlResult<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS sessions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                game_id TEXT NOT NULL,
                game_name TEXT NOT NULL,
                exe_path TEXT NOT NULL,
                started_at INTEGER NOT NULL,
                ended_at INTEGER NOT NULL,
                duration_secs INTEGER NOT NULL,
                avg_gpu_util REAL,
                max_gpu_temp INTEGER,
                avg_cpu_util REAL,
                max_ram_used_gb REAL,
                avg_gpu_power_w REAL,
                warnings_json TEXT NOT NULL DEFAULT '[]',
                exit_status TEXT NOT NULL DEFAULT 'normal'
            );
            CREATE TABLE IF NOT EXISTS active_sessions (
                game_id TEXT PRIMARY KEY,
                game_name TEXT NOT NULL,
                exe_path TEXT NOT NULL,
                started_at INTEGER NOT NULL,
                last_heartbeat INTEGER NOT NULL,
                avg_gpu_util REAL,
                max_gpu_temp INTEGER,
                avg_cpu_util REAL,
                max_ram_used_gb REAL,
                avg_gpu_power_w REAL
            );
            CREATE TABLE IF NOT EXISTS crashes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                game_id TEXT NOT NULL,
                game_name TEXT NOT NULL,
                exe_path TEXT NOT NULL,
                occurred_at INTEGER NOT NULL,
                source TEXT NOT NULL,
                summary TEXT NOT NULL,
                details TEXT NOT NULL,
                log_path TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_sessions_started ON sessions(started_at DESC);
            CREATE INDEX IF NOT EXISTS idx_crashes_occurred ON crashes(occurred_at DESC);",
        )?;
        Ok(())
    }

    pub fn upsert_active_session(&self, row: &ActiveSessionRow) -> SqlResult<()> {
        self.conn.execute(
            "INSERT INTO active_sessions (
                game_id, game_name, exe_path, started_at, last_heartbeat,
                avg_gpu_util, max_gpu_temp, avg_cpu_util, max_ram_used_gb, avg_gpu_power_w
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            ON CONFLICT(game_id) DO UPDATE SET
                last_heartbeat = excluded.last_heartbeat,
                avg_gpu_util = excluded.avg_gpu_util,
                max_gpu_temp = excluded.max_gpu_temp,
                avg_cpu_util = excluded.avg_cpu_util,
                max_ram_used_gb = excluded.max_ram_used_gb,
                avg_gpu_power_w = excluded.avg_gpu_power_w",
            params![
                row.game_id,
                row.game_name,
                row.exe_path,
                row.started_at as i64,
                row.last_heartbeat as i64,
                row.avg_gpu_util,
                row.max_gpu_temp,
                row.avg_cpu_util,
                row.max_ram_used_gb,
                row.avg_gpu_power_w,
            ],
        )?;
        Ok(())
    }

    pub fn remove_active_session(&self, game_id: &str) -> SqlResult<()> {
        self.conn
            .execute("DELETE FROM active_sessions WHERE game_id = ?1", params![game_id])?;
        Ok(())
    }

    /// Recovers sessions left orphaned by an unexpected shutdown/crash.
    pub fn recover_incomplete_sessions(&self) -> SqlResult<Vec<SessionRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT game_id, game_name, exe_path, started_at, last_heartbeat,
                    avg_gpu_util, max_gpu_temp, avg_cpu_util, max_ram_used_gb, avg_gpu_power_w
             FROM active_sessions",
        )?;
        let rows: Vec<ActiveSessionRow> = stmt
            .query_map([], |r| {
                Ok(ActiveSessionRow {
                    game_id: r.get(0)?,
                    game_name: r.get(1)?,
                    exe_path: r.get(2)?,
                    started_at: r.get::<_, i64>(3)? as u64,
                    last_heartbeat: r.get::<_, i64>(4)? as u64,
                    avg_gpu_util: r.get(5)?,
                    max_gpu_temp: r.get(6)?,
                    avg_cpu_util: r.get(7)?,
                    max_ram_used_gb: r.get(8)?,
                    avg_gpu_power_w: r.get(9)?,
                })
            })?
            .filter_map(Result::ok)
            .collect();

        let mut recovered = Vec::new();
        for row in rows {
            let duration = row.last_heartbeat.saturating_sub(row.started_at);
            let rec = SessionRecord {
                id: 0,
                game_id: row.game_id.clone(),
                game_name: row.game_name,
                exe_path: row.exe_path,
                started_at: row.started_at,
                ended_at: row.last_heartbeat,
                duration_secs: duration,
                avg_gpu_util: row.avg_gpu_util,
                max_gpu_temp: row.max_gpu_temp,
                avg_cpu_util: row.avg_cpu_util,
                max_ram_used_gb: row.max_ram_used_gb,
                avg_gpu_power_w: row.avg_gpu_power_w,
                warnings: vec!["Session recovered after unexpected exit/shutdown.".to_string()],
                exit_status: "recovered_incomplete".to_string(),
            };
            let id = self.insert_session(&rec)?;
            self.remove_active_session(&row.game_id)?;
            let mut finalized = rec;
            finalized.id = id;
            recovered.push(finalized);
        }
        Ok(recovered)
    }

    pub fn insert_session(&self, s: &SessionRecord) -> SqlResult<i64> {
        let warnings_json =
            serde_json::to_string(&s.warnings).unwrap_or_else(|_| "[]".to_string());
        self.conn.execute(
            "INSERT INTO sessions (
                game_id, game_name, exe_path, started_at, ended_at, duration_secs,
                avg_gpu_util, max_gpu_temp, avg_cpu_util, max_ram_used_gb, avg_gpu_power_w,
                warnings_json, exit_status
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                s.game_id,
                s.game_name,
                s.exe_path,
                s.started_at as i64,
                s.ended_at as i64,
                s.duration_secs as i64,
                s.avg_gpu_util,
                s.max_gpu_temp,
                s.avg_cpu_util,
                s.max_ram_used_gb,
                s.avg_gpu_power_w,
                warnings_json,
                s.exit_status,
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn list_sessions(&self, limit: usize) -> SqlResult<Vec<SessionRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, game_id, game_name, exe_path, started_at, ended_at, duration_secs,
                    avg_gpu_util, max_gpu_temp, avg_cpu_util, max_ram_used_gb, avg_gpu_power_w,
                    warnings_json, exit_status
             FROM sessions
             ORDER BY started_at DESC
             LIMIT ?1",
        )?;
        let iter = stmt.query_map(params![limit as i64], |r| {
            let warn_json: String = r.get(12)?;
            let warnings: Vec<String> = serde_json::from_str(&warn_json).unwrap_or_default();
            Ok(SessionRecord {
                id: r.get(0)?,
                game_id: r.get(1)?,
                game_name: r.get(2)?,
                exe_path: r.get(3)?,
                started_at: r.get::<_, i64>(4)? as u64,
                ended_at: r.get::<_, i64>(5)? as u64,
                duration_secs: r.get::<_, i64>(6)? as u64,
                avg_gpu_util: r.get(7)?,
                max_gpu_temp: r.get(8)?,
                avg_cpu_util: r.get(9)?,
                max_ram_used_gb: r.get(10)?,
                avg_gpu_power_w: r.get(11)?,
                warnings,
                exit_status: r.get(13)?,
            })
        })?;
        Ok(iter.filter_map(Result::ok).collect())
    }

    pub fn insert_crash(&self, c: &CrashRecord) -> SqlResult<i64> {
        // Deduplicate by exe_path + occurred_at + summary
        let exists: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM crashes WHERE exe_path = ?1 AND occurred_at = ?2 AND summary = ?3",
            params![c.exe_path, c.occurred_at as i64, c.summary],
            |r| r.get(0),
        )?;
        if exists > 0 {
            return Ok(0);
        }
        self.conn.execute(
            "INSERT INTO crashes (
                game_id, game_name, exe_path, occurred_at, source, summary, details, log_path
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                c.game_id,
                c.game_name,
                c.exe_path,
                c.occurred_at as i64,
                c.source,
                c.summary,
                c.details,
                c.log_path,
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn list_crashes(&self, limit: usize) -> SqlResult<Vec<CrashRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, game_id, game_name, exe_path, occurred_at, source, summary, details, log_path
             FROM crashes
             ORDER BY occurred_at DESC
             LIMIT ?1",
        )?;
        let iter = stmt.query_map(params![limit as i64], |r| {
            Ok(CrashRecord {
                id: r.get(0)?,
                game_id: r.get(1)?,
                game_name: r.get(2)?,
                exe_path: r.get(3)?,
                occurred_at: r.get::<_, i64>(4)? as u64,
                source: r.get(5)?,
                summary: r.get(6)?,
                details: r.get(7)?,
                log_path: r.get(8)?,
            })
        })?;
        Ok(iter.filter_map(Result::ok).collect())
    }
}
