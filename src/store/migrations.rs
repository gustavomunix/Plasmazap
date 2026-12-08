// SPDX-License-Identifier: GPL-3.0-or-later
//! `user_version` migration runner: P0 v1 (`settings`) → v2 (schema v1).

use rusqlite::Connection;

use super::StoreError;
use super::schema::{V2_SCHEMA, V3_DELTA};

/// Current schema version stamped in `PRAGMA user_version`.
pub const CURRENT_VERSION: i64 = 3;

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
            "BEGIN;\n{V3_DELTA}\nPRAGMA user_version = {CURRENT_VERSION};\nCOMMIT;"
        ))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{open_app_db, open_p1};
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[test]
    fn fresh_db_is_v3_with_avatar_columns() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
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
}
