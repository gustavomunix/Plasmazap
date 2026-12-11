// SPDX-License-Identifier: GPL-3.0-or-later
//! `calls` rows (§6) + history queries (V9, Task 9vi): record and list
//! by All/Missed. `direction` is `in`/`out`; `outcome` is
//! `completed`/`missed`/`declined`/`cancelled` — the conversation-log
//! kind (Task 32) derives from `outcome` at the backend layer.

use rusqlite::Connection;

/// One row of `calls`.
#[derive(Debug, Clone, Default)]
pub struct CallRow {
    pub id: String,
    pub peer: String,
    pub group: Option<String>,
    pub video: bool,
    pub direction: String,
    pub outcome: String,
    pub started: i64,
    pub duration: i64,
}

/// History filter chips (V9, Task 9vi).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallFilter {
    All,
    Missed,
}

/// Insert or refresh one call row by id. Returns `false` only on a
/// storage failure (logged, never panics).
pub fn record_call(conn: &Connection, row: &CallRow) -> bool {
    match conn.execute(
        "INSERT INTO calls(id, peer, \"group\", video, direction, outcome, started, duration)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT(id) DO UPDATE SET
           peer = excluded.peer, \"group\" = excluded.\"group\", video = excluded.video,
           direction = excluded.direction, outcome = excluded.outcome,
           started = excluded.started, duration = excluded.duration",
        rusqlite::params![
            row.id,
            row.peer,
            row.group,
            row.video as i64,
            row.direction,
            row.outcome,
            row.started,
            row.duration,
        ],
    ) {
        Ok(_) => true,
        Err(e) => {
            log::warn!("record_call failed: {e}");
            false
        }
    }
}

const CALL_COLS: &str = "id, peer, \"group\", video, direction, outcome, started, duration";

fn row_from(r: &rusqlite::Row<'_>) -> Result<CallRow, rusqlite::Error> {
    Ok(CallRow {
        id: r.get(0)?,
        peer: r.get(1)?,
        group: r.get(2)?,
        video: r.get::<_, i64>(3)? != 0,
        direction: r.get(4)?,
        outcome: r.get(5)?,
        started: r.get(6)?,
        duration: r.get(7)?,
    })
}

/// Call history window, newest first (V9, Task 9vi). `Missed` keeps
/// inbound calls that were missed or declined.
pub fn list_calls(conn: &Connection, filter: CallFilter, limit: i64, offset: i64) -> Vec<CallRow> {
    let predicate = match filter {
        CallFilter::All => "1 = 1",
        CallFilter::Missed => "direction = 'in' AND outcome IN ('missed', 'declined')",
    };
    let sql = format!(
        "SELECT {CALL_COLS} FROM calls WHERE {predicate}
         ORDER BY started DESC, id DESC LIMIT ?1 OFFSET ?2"
    );
    conn.prepare_cached(&sql)
        .and_then(|mut q| {
            q.query_map(rusqlite::params![limit, offset], row_from)?
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default()
}

/// Unanswered inbound calls (missed or declined), for the badge.
pub fn missed_call_count(conn: &Connection) -> i64 {
    conn.query_row(
        "SELECT count(*) FROM calls WHERE direction = 'in' AND outcome IN ('missed', 'declined')",
        [],
        |r| r.get(0),
    )
    .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[test]
    fn calls_table_exists() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'calls'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        let _ = CallRow::default();
    }

    /// V9 (Task 9vi): call history round-trips with All/Missed filters.
    #[test]
    fn call_history_all_and_missed() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let row = |id: &str, direction: &str, outcome: &str, started: i64| CallRow {
            id: id.to_string(),
            peer: "peer@s.whatsapp.net".to_string(),
            direction: direction.to_string(),
            outcome: outcome.to_string(),
            started,
            duration: 42,
            ..CallRow::default()
        };
        assert!(record_call(&conn, &row("c1", "out", "completed", 300)));
        assert!(record_call(&conn, &row("c2", "in", "missed", 200)));
        assert!(record_call(&conn, &row("c3", "in", "declined", 100)));
        assert!(record_call(&conn, &row("c4", "out", "missed", 50)));
        let all = list_calls(&conn, CallFilter::All, 10, 0);
        assert_eq!(
            all.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            ["c1", "c2", "c3", "c4"]
        );
        assert_eq!(all[0].duration, 42);
        let missed = list_calls(&conn, CallFilter::Missed, 10, 0);
        assert_eq!(
            missed.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            ["c2", "c3"]
        );
        assert_eq!(missed_call_count(&conn), 2);
    }
}
