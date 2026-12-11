// SPDX-License-Identifier: GPL-3.0-or-later
//! SQLCipher-encrypted `app.db` (notes §H).

use std::path::Path;

use rusqlite::Connection;

pub mod active_db;
pub mod avatars;
pub mod business;
pub mod calls;
pub mod chats;
pub mod contacts;
pub mod groups;
pub mod labels;
pub mod media;
pub mod messages;
pub mod migrations;
pub mod names;
pub mod newsletters;
pub mod privacy;
pub mod scheduled;
pub mod schema;
pub mod status;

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
    // V8 (Task 8): fold the WAL back after migrations so a long-lived
    // handle does not pin pre-migration pages; passive never blocks.
    conn.pragma_update(None, "wal_checkpoint", "PASSIVE").ok();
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
    // V8 (Task 8): FULL synchronous — a committed write survives a power
    // loss; NORMAL under WAL can lose the last transactions on crash.
    conn.pragma_update(None, "synchronous", "FULL")?;
    // M-C2 (F5b): three connections write this one file (backend actor,
    // session hooks, GUI models); wait up to 5 s for the write lock
    // instead of failing instantly with SQLITE_BUSY. rusqlite already
    // defaults to 5000 on open, but the guarantee belongs to this
    // function, not to a library default.
    conn.pragma_update(None, "busy_timeout", "5000")?;
    // F2a item 4: set once per connection (SQLCipher ignores `mmap_size`,
    // so failures here must never break the open).
    conn.pragma_update(None, "cache_size", "-16384").ok();
    conn.pragma_update(None, "temp_store", "MEMORY").ok();
    conn.pragma_update(None, "mmap_size", "268435456").ok();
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

// Process-wide shared handle for the GUI thread (F2a item 4): every chat
// open used to pay a full `open_app_db` (key KDF, `PRAGMA`s, migration
// probe) plus a cold page cache, because each model owned its own
// `CachedConn`. All models live on the Qt thread, so one handle per
// `(path, key)` shared through this `thread_local` makes the second open
// reuse a warm connection with cached statements. Models on other threads
// get their own `thread_local` slot, so the GUI-thread-only contract of
// `CachedConn::ptr` is unchanged.
thread_local! {
    static SHARED_CONN: std::cell::RefCell<Option<(String, String, Connection)>> =
        const { std::cell::RefCell::new(None) };
}

/// Borrow the shared GUI-thread handle for `(path, key)`, opening it on
/// first use. Returns a raw pointer into the `thread_local` slot: valid
/// until the next `set`/`clear` (or a different database) on this thread —
/// the same contract as [`CachedConn::ptr`]. `None` when unconfigured or
/// the key fails.
fn shared_ptr(path: &str, key_hex: &str) -> Option<*const Connection> {
    if path.is_empty() {
        return None;
    }
    SHARED_CONN.with(|slot| {
        let mut slot = slot.borrow_mut();
        let matches = slot
            .as_ref()
            .is_some_and(|(p, k, _)| p == path && k == key_hex);
        if !matches {
            match open_p1(Path::new(path), key_hex) {
                Ok(conn) => *slot = Some((path.to_string(), key_hex.to_string(), conn)),
                Err(_) => {
                    *slot = None;
                    return None;
                }
            }
        }
        slot.as_ref().map(|(_, _, conn)| conn as *const Connection)
    })
}

// Test-only statement counter for the brief's "statement-count assertion
// for `open`" (review r0): this build offers SQLite no statement hook
// (rusqlite without the `trace`/`hooks` features, and `Cargo.toml` is a
// forbidden file), so the query functions on the open path count their
// own prepared statements here. Every increment site issues exactly one
// statement; the counter is thread-local, so parallel tests never pollute
// each other — reset it immediately before the measured section. Compiled
// out entirely outside `cfg(test)`: the prod binary and hot path are
// untouched.
#[cfg(test)]
thread_local! {
    static TEST_QUERY_COUNT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Count one issued statement on the current thread (see above).
#[cfg(test)]
pub fn test_count_query() {
    TEST_QUERY_COUNT.with(|c| c.set(c.get() + 1));
}

/// Statements counted on the current thread since the last reset.
#[cfg(test)]
pub fn test_query_count() -> u64 {
    TEST_QUERY_COUNT.with(|c| c.get())
}

/// Zero the current thread's statement count before a measured section.
#[cfg(test)]
pub fn test_reset_query_count() {
    TEST_QUERY_COUNT.with(|c| c.set(0));
}

/// One lazily-opened, reused SQLCipher handle per model (F1b perf item
/// 7.1: `open_p1` runs the key KDF plus `PRAGMA`s plus migrations, so
/// every GUI-thread call reusing this handle removes one full open per
/// flush/open/load/filter switch). The handle lives on the GUI thread
/// only (Qt wrappers take a raw pointer while emitting signals; see the
/// `ptr` audit notes at each use).
///
/// Since F2a item 4 the handles are process-wide shared per `(path, key)`
/// through the GUI-thread `SHARED_CONN` slot: the per-model `conn` is only
/// a fallback that is dropped as soon as the shared slot serves the same
/// database.
#[derive(Default)]
pub struct CachedConn {
    path: String,
    key_hex: String,
    conn: Option<Connection>,
}

impl CachedConn {
    pub fn new() -> Self {
        Self::default()
    }

    /// Point at a new database, dropping any open handle (the next `ptr`
    /// reopens lazily, so `openDatabase`/re-key never serves a stale file).
    /// A shared slot holding a *different* database is dropped too, so a
    /// re-point never keeps two databases open; a matching slot is kept and
    /// shared.
    pub fn set(&mut self, path: &str, key_hex: &str) {
        self.conn = None;
        self.path = path.to_string();
        self.key_hex = key_hex.to_string();
        SHARED_CONN.with(|slot| {
            let mut slot = slot.borrow_mut();
            if let Some((p, k, _)) = slot.as_ref()
                && (p != path || k != key_hex)
            {
                *slot = None;
            }
        });
    }

    /// Forget everything (logout/account wipe): the next `ptr` is `None`.
    /// The shared slot is dropped as well so no model keeps serving the
    /// wiped database.
    pub fn clear(&mut self) {
        self.conn = None;
        self.path.clear();
        self.key_hex.clear();
        SHARED_CONN.with(|slot| *slot.borrow_mut() = None);
    }

    pub fn is_configured(&self) -> bool {
        !self.path.is_empty()
    }

    /// Database path this handle points at (empty when unconfigured).
    /// PERF-3: the timeline reader thread opens its *own* connection
    /// at this path instead of borrowing the GUI thread's handle.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// SQLCipher key hex paired with [`path`](Self::path) (empty when
    /// unconfigured; PERF-3 reader thread, same contract as `path`).
    pub fn key_hex(&self) -> &str {
        &self.key_hex
    }

    /// Lazily open (the first use runs `open_p1`); `false` when
    /// unconfigured or the key fails. The handle comes from the shared
    /// GUI-thread slot, so the second model opening the same database pays
    /// no second KDF and shares the warm page cache.
    pub fn ensure(&mut self) -> bool {
        if !self.is_configured() {
            return false;
        }
        if shared_ptr(&self.path, &self.key_hex).is_none() {
            return false;
        }
        // Served from the shared slot: drop any per-model duplicate.
        self.conn = None;
        true
    }

    /// Raw handle for Qt wrappers that must emit signals while reading.
    /// SAFETY at each use: valid until the next `set`/`clear` on this same
    /// object (or another model's `set` to a different database / `clear`);
    /// no wrapper drops or replaces the handle while derived references are
    /// live (audited per call site). All GUI-thread uses are sequential, so
    /// a pointer taken in one call never outlives that call.
    pub fn ptr(&mut self) -> Option<*const Connection> {
        if !self.ensure() {
            return None;
        }
        shared_ptr(&self.path, &self.key_hex)
    }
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
    fn cached_connection_is_reused() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("app.db").to_string_lossy().into_owned();
        let mut db = CachedConn::new();
        // Unconfigured: no handle, no open attempted.
        assert!(!db.is_configured());
        assert!(!db.ensure());
        assert_eq!(db.ptr(), None);
        db.set(&path, KEY);
        assert!(db.is_configured());
        // Two lazy opens return the same handle: the second `open_p1`
        // (key KDF + migrations) never runs.
        assert!(db.ensure());
        let first = db.ptr().unwrap() as usize;
        unsafe { &*db.ptr().unwrap() }
            .execute("INSERT INTO settings VALUES ('k', 'v')", [])
            .unwrap();
        assert!(db.ensure());
        let second = db.ptr().unwrap() as usize;
        assert_eq!(first, second, "ptr() twice must reuse one handle");
        // ...and the write through the first handle is visible: same conn.
        let v: String = unsafe { &*db.ptr().unwrap() }
            .query_row("SELECT value FROM settings WHERE key = 'k'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(v, "v");
        // Re-pointing drops the handle; logout clears everything.
        db.set(&path, KEY);
        assert!(db.is_configured());
        db.clear();
        assert!(!db.is_configured());
        assert_eq!(db.ptr(), None);
    }

    /// F2a item 4: two models on the same thread opening the same database
    /// share one handle (one KDF, one warm page cache). Proven through
    /// transaction visibility: an uncommitted write through one handle is
    /// visible through the other only when both are the same `Connection`.
    #[test]
    fn shared_slot_serves_two_models_with_one_handle() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("app.db").to_string_lossy().into_owned();
        let mut a = CachedConn::new();
        let mut b = CachedConn::new();
        a.set(&path, KEY);
        b.set(&path, KEY);
        assert!(a.ensure());
        assert!(b.ensure());
        unsafe { &*a.ptr().unwrap() }
            .execute_batch("BEGIN; INSERT INTO settings VALUES ('tx', '1')")
            .unwrap();
        let v: String = unsafe { &*b.ptr().unwrap() }
            .query_row("SELECT value FROM settings WHERE key = 'tx'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(v, "1", "same (path, key) must share one handle");
        unsafe { &*a.ptr().unwrap() }
            .execute_batch("ROLLBACK")
            .unwrap();
        // A re-point to another database serves a different handle: the
        // uncommitted write there stays invisible here.
        let other = d.path().join("other.db").to_string_lossy().into_owned();
        b.set(&other, KEY);
        assert!(b.ensure());
        unsafe { &*b.ptr().unwrap() }
            .execute_batch("BEGIN; INSERT INTO settings VALUES ('tx2', '1'); COMMIT")
            .unwrap();
        let missing: Result<String, _> = unsafe { &*a.ptr().unwrap() }.query_row(
            "SELECT value FROM settings WHERE key = 'tx2'",
            [],
            |r| r.get(0),
        );
        assert!(
            missing.is_err(),
            "different databases must not share a handle"
        );
        a.clear();
        b.clear();
    }

    /// M-C2 (F5b): a fresh connection reports busy_timeout 5000.
    #[test]
    fn busy_timeout_is_5000() {
        let d = tempfile::tempdir().unwrap();
        let c = open_app_db(&d.path().join("app.db"), KEY).unwrap();
        let v: i64 = c
            .pragma_query_value(None, "busy_timeout", |r| r.get(0))
            .unwrap();
        assert_eq!(v, 5000);
    }

    /// M-C2 (F5b): a writer blocked by a held write lock waits (up to the
    /// timeout) and then succeeds — never an instant fake success or a
    /// spurious instant Busy while the lock is about to free.
    #[test]
    fn busy_timeout_waits_for_the_write_lock() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("app.db");
        drop(open_app_db(&path, KEY).unwrap());
        let holder_path = path.clone();
        // Signal once the write lock is actually held (review r0 minor):
        // a fixed sleep could let the writer win the lock under load and
        // flake the elapsed assertion below.
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let holder = std::thread::spawn(move || {
            let c = open_app_db(&holder_path, KEY).unwrap();
            c.execute_batch("BEGIN IMMEDIATE; INSERT INTO settings VALUES ('held', '1')")
                .unwrap();
            locked_tx.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(600));
            c.execute_batch("COMMIT").unwrap();
        });
        locked_rx.recv().expect("holder takes the write lock");
        let start = std::time::Instant::now();
        let c = open_app_db(&path, KEY).unwrap();
        c.execute("INSERT INTO settings VALUES ('waited', '1')", [])
            .unwrap();
        let elapsed = start.elapsed();
        holder.join().unwrap();
        assert!(
            elapsed >= std::time::Duration::from_millis(200),
            "write must have waited for the lock, took {elapsed:?}"
        );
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
