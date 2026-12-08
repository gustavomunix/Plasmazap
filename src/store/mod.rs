// SPDX-License-Identifier: GPL-3.0-or-later
//! SQLCipher-encrypted `app.db` (notes §H).

use std::path::Path;

use rusqlite::Connection;

pub mod active_db;
pub mod avatars;
pub mod calls;
pub mod chats;
pub mod contacts;
pub mod groups;
pub mod labels;
pub mod media;
pub mod messages;
pub mod migrations;
pub mod names;
pub mod schema;

#[derive(thiserror::Error, Debug)]
pub enum StoreError {
    #[error("wrong database key")]
    WrongKey,
    #[error("unsupported schema version {0}")]
    UnsupportedVersion(i64),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

/// True when `path` looks like a SQLCipher database (large enough to hold one,
/// without a plaintext SQLite header): only then does a master-table probe
/// failure mean a wrong key rather than a corrupt/plaintext file.
fn is_probably_encrypted(path: &Path) -> bool {
    const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";
    const MIN_SQLCIPHER_LEN: u64 = 4096;
    let Ok(md) = std::fs::metadata(path) else {
        return false;
    };
    if md.len() < MIN_SQLCIPHER_LEN {
        return false;
    }
    let mut header = [0u8; 16];
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    use std::io::Read as _;
    if f.read_exact(&mut header).is_err() {
        return false;
    }
    header != *SQLITE_MAGIC
}

/// Open `app.db` at schema v1: P0 open plus the v1 migrations.
pub fn open_p1(path: &Path, key_hex: &str) -> Result<Connection, StoreError> {
    let conn = open_app_db(path, key_hex)?;
    migrations::apply_migrations(&conn)?;
    Ok(conn)
}

pub fn open_app_db(path: &Path, key_hex: &str) -> Result<Connection, StoreError> {
    let conn = Connection::open(path)?;
    // §H: the key must be the first statement; silence SQLCipher's stderr log for the strict smoke test.
    conn.pragma_update(None, "cipher_log_level", "NONE").ok();
    conn.pragma_update(None, "key", format!("x'{key_hex}'"))?;
    if let Err(e) = conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
        r.get::<_, i64>(0)
    }) {
        if is_probably_encrypted(path) {
            return Err(StoreError::WrongKey);
        }
        return Err(StoreError::Sqlite(e));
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
        open_app_db(&p, KEY)
            .unwrap()
            .execute("INSERT INTO settings VALUES ('a', 'b')", [])
            .unwrap();
        let c = open_app_db(&p, KEY).unwrap();
        let v: String = c
            .query_row("SELECT value FROM settings WHERE key = 'a'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(v, "b");
    }

    #[test]
    fn wrong_key_is_rejected() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("app.db");
        drop(open_app_db(&p, KEY).unwrap());
        assert!(matches!(
            open_app_db(&p, OTHER).unwrap_err(),
            StoreError::WrongKey
        ));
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
    fn corrupt_header_is_sqlite_error() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("app.db");
        std::fs::write(&p, b"this file is not a database at all").unwrap();
        match open_app_db(&p, KEY) {
            Err(StoreError::Sqlite(_)) => {}
            other => panic!("expected Sqlite error, got {other:?}"),
        }
    }

    #[test]
    fn user_version_is_1() {
        let d = tempfile::tempdir().unwrap();
        let c = open_app_db(&d.path().join("app.db"), KEY).unwrap();
        let v: i64 = c
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v, 1);
    }
}
