// SPDX-License-Identifier: GPL-3.0-or-later
//! Process-wide "active database" registry: the `(app.db path, key hex)` the
//! backend actor opened for the active account.
//!
//! The QML models (`ChatListModel`, `MessageModel`, `ContactModel`) live on
//! the Qt thread and must never see the key through QML. Instead the actor
//! publishes here when it opens the active account's `app.db` (and clears on
//! logout/wipe), and each model auto-opens from the registry in its
//! `cxx_qt::Initialize` and at the head of every backlog flush — models are
//! often created before the actor finishes startup, so the actor also emits
//! `DomainEvent::DatabaseReady` through the hub to trigger a re-check.
//! Explicit `openDatabase` calls (smoke/fixture path) always win: auto-open
//! never overrides a model that already has a database.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

fn slot() -> &'static Mutex<Option<(PathBuf, String)>> {
    static SLOT: OnceLock<Mutex<Option<(PathBuf, String)>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// Publish the active account's database. Called by the backend actor after
/// it opens `app.db`.
pub fn set_active_db(path: &Path, key_hex: &str) {
    *slot().lock().unwrap_or_else(|e| e.into_inner()) =
        Some((path.to_path_buf(), key_hex.to_string()));
}

/// Forget the active database. Called by the backend actor on logout/wipe.
pub fn clear_active_db() {
    *slot().lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// The currently published database, if any.
pub fn active_db() -> Option<(PathBuf, String)> {
    slot().lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[cfg(test)]
static REGISTRY_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Serialize tests that touch the process-wide registry: actor startup
/// publishes real temp paths, so parallel tests would otherwise observe
/// each other's publishes. Async tests hold the guard for the whole test
/// (it only ever waits on its own harness, so no test can block another's
/// progress); the sync registry test uses the blocking variant.
#[cfg(test)]
pub async fn lock_registry_for_test() -> tokio::sync::MutexGuard<'static, ()> {
    REGISTRY_TEST_LOCK.lock().await
}

/// Blocking twin of [`lock_registry_for_test`] for sync tests (panics when
/// called from inside an async runtime).
#[cfg(test)]
pub fn lock_registry_for_test_blocking() -> tokio::sync::MutexGuard<'static, ()> {
    REGISTRY_TEST_LOCK.blocking_lock()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_get_clear_roundtrip() {
        let _guard = super::lock_registry_for_test_blocking();
        clear_active_db();
        assert_eq!(active_db(), None);
        set_active_db(Path::new("/tmp/a/app.db"), "key1");
        assert_eq!(
            active_db(),
            Some((PathBuf::from("/tmp/a/app.db"), "key1".to_string()))
        );
        // A second account replaces the first.
        set_active_db(Path::new("/tmp/b/app.db"), "key2");
        assert_eq!(
            active_db(),
            Some((PathBuf::from("/tmp/b/app.db"), "key2".to_string()))
        );
        clear_active_db();
        assert_eq!(active_db(), None);
    }
}
