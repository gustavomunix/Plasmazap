// SPDX-License-Identifier: GPL-3.0-or-later
//! `user_version` migration runner: P0 v1 (`settings`) → v2 (schema v1).

use rusqlite::Connection;

use super::StoreError;
use super::schema::{
    V2_SCHEMA, V3_DELTA, V4_DELTA, V5_DELTA, V6_DELTA, V7A_DELTA, V7B_DELTA, V7C_DELTA, V8_DELTA,
    V9_DELTA, V10_DELTA,
};

/// Current schema version stamped in `PRAGMA user_version`.
pub const CURRENT_VERSION: i64 = 12;

/// Bring `conn` from any older version up to [`CURRENT_VERSION`], idempotently.
pub fn apply_migrations(conn: &Connection) -> Result<(), StoreError> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version > CURRENT_VERSION {
        return Err(StoreError::UnsupportedVersion(version));
    }
    if version == 0 {
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             PRAGMA user_version = 1;
             COMMIT;",
        )?;
    }
    if version <= 1 {
        conn.execute_batch(&format!(
            "BEGIN;\n{V2_SCHEMA}\nPRAGMA user_version = 2;\nCOMMIT;"
        ))?;
    }
    if version <= 2 {
        conn.execute_batch(&format!(
            "BEGIN;\n{V3_DELTA}\nPRAGMA user_version = 3;\nCOMMIT;"
        ))?;
    }
    if version <= 3 {
        conn.execute_batch(&format!(
            "BEGIN;\n{V4_DELTA}\nPRAGMA user_version = 4;\nCOMMIT;"
        ))?;
    }
    if version <= 4 {
        conn.execute_batch(&format!(
            "BEGIN;\n{V5_DELTA}\nPRAGMA user_version = 5;\nCOMMIT;"
        ))?;
    }
    if version <= 5 {
        conn.execute_batch(&format!(
            "BEGIN;\n{V6_DELTA}\nPRAGMA user_version = 6;\nCOMMIT;"
        ))?;
    }
    if version <= 6 {
        conn.execute_batch(&format!(
            "BEGIN;\n{V7A_DELTA}\nPRAGMA user_version = 7;\nCOMMIT;"
        ))?;
    }
    if version <= 7 {
        conn.execute_batch(&format!(
            "BEGIN;\n{V7B_DELTA}\nPRAGMA user_version = 8;\nCOMMIT;"
        ))?;
    }
    if version <= 8 {
        conn.execute_batch(&format!(
            "BEGIN;\n{V7C_DELTA}\nPRAGMA user_version = 9;\nCOMMIT;"
        ))?;
    }
    if version <= 9 {
        conn.execute_batch(&format!(
            "BEGIN;\n{V8_DELTA}\nPRAGMA user_version = 10;\nCOMMIT;"
        ))?;
    }
    if version <= 10 {
        conn.execute_batch(&format!(
            "BEGIN;\n{V9_DELTA}\nPRAGMA user_version = 11;\nCOMMIT;"
        ))?;
    }
    if version <= 11 {
        conn.execute_batch(&format!(
            "BEGIN;\n{V10_DELTA}\nPRAGMA user_version = {CURRENT_VERSION};\nCOMMIT;"
        ))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{open_app_db, open_p1};
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    /// M-I3 (F5b): v6 adds the `deleted_chats` tombstone table; the
    /// runner stays idempotent on re-run.
    #[test]
    fn v6_adds_deleted_chats_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'deleted_chats'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1, "missing table deleted_chats");
        for col in ["jid", "deleted_ts"] {
            let n: i64 = conn
                .query_row(
                    &format!(
                        "SELECT count(*) FROM pragma_table_info('deleted_chats') WHERE name = '{col}'"
                    ),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 1, "deleted_chats lacks {col}");
        }
        apply_migrations(&conn).unwrap();
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, CURRENT_VERSION);
    }

    /// V7a (Task 5): a v6 database upgrades without losing messages or
    /// receipts, and the new receipts PK covers `kind`.
    #[test]
    fn v6_to_v7a_preserves_messages_and_receipts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        {
            let conn = open_app_db(&path, KEY).unwrap();
            conn.execute_batch(super::super::schema::V2_SCHEMA).unwrap();
            conn.execute_batch(super::super::schema::V3_DELTA).unwrap();
            conn.execute_batch(super::super::schema::V5_DELTA).unwrap();
            conn.execute_batch(super::super::schema::V6_DELTA).unwrap();
            conn.execute("INSERT INTO chats(jid) VALUES ('c@s.whatsapp.net')", [])
                .unwrap();
            conn.execute(
                "INSERT INTO messages(chat, id, sender, ts, body) VALUES ('c@s.whatsapp.net','m1','s',10,'hi')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO receipts(chat, msg_id, participant, kind, ts) VALUES ('c@s.whatsapp.net','m1','p','read',20)",
                [],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 6).unwrap();
        }
        let conn = open_p1(&path, KEY).unwrap();
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, CURRENT_VERSION);
        let body: String = conn
            .query_row("SELECT body FROM messages WHERE id = 'm1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(body, "hi");
        let got = super::super::messages::receipts_for(&conn, "c@s.whatsapp.net", "m1");
        assert_eq!(got, vec![("p".to_string(), "read".to_string(), 20)]);
        // The upgraded PK admits a second kind for the same participant.
        super::super::messages::set_receipt(&conn, "c@s.whatsapp.net", "m1", "p", "delivered", 10);
        assert_eq!(
            super::super::messages::receipts_for(&conn, "c@s.whatsapp.net", "m1").len(),
            2
        );
    }

    #[test]
    fn fresh_db_is_v6_with_avatar_columns() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, 12);
        assert_eq!(version, CURRENT_VERSION);
        for table in ["chats", "contacts"] {
            let n: i64 = conn
                .query_row(
                    &format!(
                        "SELECT count(*) FROM pragma_table_info('{table}') WHERE name = 'avatar_path'"
                    ),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 1, "{table} lacks avatar_path");
        }
    }

    #[test]
    fn migration_v0_to_v1() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        // P0-era database: settings only, user_version == 1.
        open_app_db(&path, KEY)
            .unwrap()
            .execute("INSERT INTO settings VALUES ('k', 'v')", [])
            .unwrap();
        let conn = open_p1(&path, KEY).unwrap();
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, CURRENT_VERSION);
        let v: String = conn
            .query_row("SELECT value FROM settings WHERE key = 'k'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(v, "v");
        let chats: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'chats'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(chats, 1);
    }

    /// F2a item 4: the V4 delta adds the starred partial index and the
    /// `jid_alias(canonical)` index; the runner is idempotent.
    #[test]
    fn v4_adds_perf_indexes_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        let conn = open_p1(&path, KEY).unwrap();
        for idx in ["idx_messages_starred", "idx_jid_alias_canonical"] {
            let n: i64 = conn
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                    [idx],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 1, "{idx} missing after migration");
        }
        // Re-running the migrations on a v4 database is a no-op.
        apply_migrations(&conn).unwrap();
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, CURRENT_VERSION);
    }

    /// F2a item 4: the timeline page query must use `idx_messages_chat_ts`
    /// (not a scan) and the starred list must use `idx_messages_starred`.
    #[test]
    fn explain_open_and_starred_use_indexes() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let plan: Vec<String> = conn
            .prepare(
                "EXPLAIN QUERY PLAN SELECT chat FROM messages
                 WHERE chat = ?1 AND ts < ?2 ORDER BY ts DESC, rowid DESC LIMIT ?3",
            )
            .unwrap()
            .query_map(rusqlite::params!["c", 100i64, 20i64], |r| {
                r.get::<_, String>(3)
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(
            plan.iter().any(|l| l.contains("idx_messages_chat_ts")),
            "page plan lost the chat/ts index: {plan:?}"
        );
        let plan: Vec<String> = conn
            .prepare(
                "EXPLAIN QUERY PLAN SELECT chat FROM messages
                 WHERE starred = 1 ORDER BY ts DESC, rowid DESC LIMIT ?1",
            )
            .unwrap()
            .query_map([200i64], |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(
            plan.iter().any(|l| l.contains("idx_messages_starred")),
            "starred plan scans messages: {plan:?}"
        );
    }

    /// Task 22 (wave-4 core): the v5 migration creates every wave-4 table.
    #[test]
    fn w4_schema_tables_exist() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for t in [
            "statuses",
            "status_mutes",
            "newsletters",
            "blocked",
            "privacy_cache",
            "scheduled_local",
            "quick_replies",
            "business_profiles",
            "catalog_products",
            "settings_kv",
        ] {
            let n: i64 = conn
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [t],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 1, "missing table {t}");
        }
    }
}
