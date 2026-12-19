use crate::statistics::database::SessionRecord;
use crate::system_ops::now_unix_secs;
use std::collections::HashMap;

#[derive(Debug, Clone, Default)]
pub struct StatsSummary {
    pub total_seconds: u64,
    pub today_seconds: u64,
    pub week_seconds: u64,
    pub month_seconds: u64,
    pub session_count: usize,
    pub avg_session_seconds: u64,
    pub most_played: Vec<(String, u64, usize)>, // (game_name, total_secs, sessions)
}

pub fn summarize_sessions(sessions: &[SessionRecord]) -> StatsSummary {
    let now = now_unix_secs();
    let day_cutoff = now.saturating_sub(86_400);
    let week_cutoff = now.saturating_sub(7 * 86_400);
    let month_cutoff = now.saturating_sub(30 * 86_400);

    let mut summary = StatsSummary {
        session_count: sessions.len(),
        ..Default::default()
    };

    let mut per_game: HashMap<String, (u64, usize)> = HashMap::new();
    for s in sessions {
        summary.total_seconds += s.duration_secs;
        if s.started_at >= day_cutoff {
            summary.today_seconds += s.duration_secs;
        }
        if s.started_at >= week_cutoff {
            summary.week_seconds += s.duration_secs;
        }
        if s.started_at >= month_cutoff {
            summary.month_seconds += s.duration_secs;
        }
        let entry = per_game.entry(s.game_name.clone()).or_insert((0, 0));
        entry.0 += s.duration_secs;
        entry.1 += 1;
    }

    if summary.session_count > 0 {
        summary.avg_session_seconds = summary.total_seconds / summary.session_count as u64;
    }

    let mut ranking: Vec<(String, u64, usize)> = per_game
        .into_iter()
        .map(|(name, (secs, cnt))| (name, secs, cnt))
        .collect();
    ranking.sort_by_key(|a| std::cmp::Reverse(a.1));
    summary.most_played = ranking;
    summary
}
