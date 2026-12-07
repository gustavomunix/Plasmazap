// SPDX-License-Identifier: GPL-3.0-or-later
//! SQLCipher-encrypted `app.db` (notes §H).

use std::path::Path;

use rusqlite::Connection;

#[derive(thiserror::Error, Debug)]
pub enum StoreError {
    #[error("wrong database key")]
    WrongKey,
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

pub fn open_app_db(path: &Path, key_hex: &str) -> Result<Connection, StoreError> {
    let conn = Connection::open(path)?;
    // §H: the key must be the first statement; silence SQLCipher's stderr log for the strict smoke test.
    conn.pragma_update(None, "cipher_log_level", "NONE").ok();
    conn.pragma_update(None, "key", format!("x'{key_hex}'"))?;
    if conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0)).is_err() {
        return Err(StoreError::WrongKey);
    }
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version == 0 {
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             PRAGMA user_version = 1;
             COMMIT;",
        )?;
    }
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const OTHER: &str = "ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100";

    #[test]
    fn opens_and_persists() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("app.db");
        open_app_db(&p, KEY).unwrap().execute("INSERT INTO settings VALUES ('a', 'b')", []).unwrap();
        let c = open_app_db(&p, KEY).unwrap();
        let v: String = c.query_row("SELECT value FROM settings WHERE key = 'a'", [], |r| r.get(0)).unwrap();
        assert_eq!(v, "b");
    }

    #[test]
    fn wrong_key_is_rejected() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("app.db");
        drop(open_app_db(&p, KEY).unwrap());
        assert!(matches!(open_app_db(&p, OTHER).unwrap_err(), StoreError::WrongKey));
    }

    #[test]
    fn file_is_not_plaintext() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("app.db");
        drop(open_app_db(&p, KEY).unwrap());
        let bytes = std::fs::read(&p).unwrap();
        assert!(bytes.len() >= 16);
        assert_ne!(&bytes[..16], b"SQLite format 3\0");
    }

    #[test]
    fn user_version_is_1() {
        let d = tempfile::tempdir().unwrap();
        let c = open_app_db(&d.path().join("app.db"), KEY).unwrap();
        let v: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(v, 1);
    }
}
