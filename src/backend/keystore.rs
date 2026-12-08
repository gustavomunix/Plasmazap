// SPDX-License-Identifier: GPL-3.0-or-later
//! Per-account database keys, kept in the Secret Service / Secret portal (oo7), behind a trait.

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;

use async_trait::async_trait;

use crate::APP_ID;

/// Overwrites `buf` with zeroes through volatile writes plus a compiler fence,
/// so the wipe cannot be elided as a dead store. `zeroize` is only a transitive
/// dependency (see Cargo.lock), so this stays dependency-free on purpose.
fn wipe_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        // SAFETY: `b` is a valid exclusive `&mut u8`; a volatile zero store.
        unsafe {
            core::ptr::write_volatile(b, 0);
        }
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

/// A 32-byte SQLCipher key. Wiped from memory on drop; `Debug` is redacted.
///
/// Note: hex copies (`to_hex`, PRAGMA strings) live in the allocator and cannot
/// be wiped — keep them as short-lived temporaries passed straight into the
/// open call, as `prepare`/`db_config`/`open_app_db` do.
#[derive(Clone, PartialEq, Eq)]
pub struct DbKey(pub [u8; 32]);

impl Drop for DbKey {
    fn drop(&mut self) {
        wipe_bytes(&mut self.0);
    }
}

impl DbKey {
    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }
}

impl fmt::Debug for DbKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DbKey(<redacted>)")
    }
}

#[derive(thiserror::Error, Debug)]
pub enum KeystoreError {
    #[error("secret service unavailable: {0}")]
    Unavailable(String),
    #[error("stored key is malformed")]
    Malformed,
}

#[async_trait]
pub trait SecretStore: Send + Sync {
    async fn get(&self, account_id: &str) -> Result<Option<DbKey>, KeystoreError>;
    async fn put(&self, account_id: &str, key: &DbKey) -> Result<(), KeystoreError>;
    async fn delete(&self, account_id: &str) -> Result<(), KeystoreError>;
}

pub async fn get_or_create_key(
    store: &dyn SecretStore,
    account_id: &str,
) -> Result<DbKey, KeystoreError> {
    if let Some(k) = store.get(account_id).await? {
        return Ok(k);
    }
    let mut b = [0u8; 32];
    getrandom::fill(&mut b)
        .map_err(|e| KeystoreError::Unavailable(format!("random source: {e}")))?;
    let key = DbKey(b);
    store.put(account_id, &key).await?;
    Ok(key)
}

/// Real store: `oo7::Keyring::new()` uses the Secret portal inside Flatpak and the host Secret Service otherwise.
#[derive(Default)]
pub struct Oo7Store;

impl Oo7Store {
    pub fn new() -> Self {
        Self
    }

    async fn keyring() -> Result<oo7::Keyring, KeystoreError> {
        let k = oo7::Keyring::new().await.map_err(unavailable)?;
        k.unlock().await.map_err(unavailable)?;
        Ok(k)
    }
}

fn unavailable(e: oo7::Error) -> KeystoreError {
    KeystoreError::Unavailable(e.to_string())
}

fn attributes(account_id: &str) -> HashMap<&str, &str> {
    HashMap::from([
        ("application", APP_ID),
        ("account", account_id),
        ("purpose", "app-db"),
    ])
}

#[async_trait]
impl SecretStore for Oo7Store {
    async fn get(&self, account_id: &str) -> Result<Option<DbKey>, KeystoreError> {
        let kr = Self::keyring().await?;
        let items = kr
            .search_items(&attributes(account_id))
            .await
            .map_err(unavailable)?;
        let Some(item) = items.first() else {
            return Ok(None);
        };
        let secret = item.secret().await.map_err(unavailable)?;
        let bytes: [u8; 32] = secret
            .as_bytes()
            .try_into()
            .map_err(|_| KeystoreError::Malformed)?;
        Ok(Some(DbKey(bytes)))
    }

    async fn put(&self, account_id: &str, key: &DbKey) -> Result<(), KeystoreError> {
        let kr = Self::keyring().await?;
        kr.create_item(
            "WhatsApp-Plasma database key",
            &attributes(account_id),
            oo7::Secret::blob(key.0),
            true,
        )
        .await
        .map_err(unavailable)
    }

    async fn delete(&self, account_id: &str) -> Result<(), KeystoreError> {
        let kr = Self::keyring().await?;
        kr.delete(&attributes(account_id))
            .await
            .map_err(unavailable)
    }
}

/// In-memory fake for tests.
#[derive(Default)]
pub struct MemoryStore {
    keys: Mutex<HashMap<String, DbKey>>,
    failing: std::sync::atomic::AtomicBool,
}

impl MemoryStore {
    pub fn failing() -> MemoryStore {
        let s = MemoryStore::default();
        s.set_failing(true);
        s
    }

    pub fn set_failing(&self, failing: bool) {
        self.failing
            .store(failing, std::sync::atomic::Ordering::SeqCst);
    }

    fn check(&self) -> Result<(), KeystoreError> {
        if self.failing.load(std::sync::atomic::Ordering::SeqCst) {
            Err(KeystoreError::Unavailable(
                "memory store set to fail".into(),
            ))
        } else {
            Ok(())
        }
    }

    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, DbKey>> {
        self.keys.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[async_trait]
impl SecretStore for MemoryStore {
    async fn get(&self, account_id: &str) -> Result<Option<DbKey>, KeystoreError> {
        self.check()?;
        Ok(self.map().get(account_id).cloned())
    }

    async fn put(&self, account_id: &str, key: &DbKey) -> Result<(), KeystoreError> {
        self.check()?;
        self.map().insert(account_id.to_owned(), key.clone());
        Ok(())
    }

    async fn delete(&self, account_id: &str) -> Result<(), KeystoreError> {
        self.check()?;
        self.map().remove(account_id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn get_or_create_generates_then_reuses() {
        let s = MemoryStore::default();
        let a = get_or_create_key(&s, "a").await.unwrap();
        let b = get_or_create_key(&s, "a").await.unwrap();
        assert_eq!(a, b);
        assert_eq!(a.to_hex().len(), 64);
    }

    #[tokio::test]
    async fn keys_differ_per_account() {
        let s = MemoryStore::default();
        assert_ne!(
            get_or_create_key(&s, "a").await.unwrap(),
            get_or_create_key(&s, "b").await.unwrap()
        );
    }

    #[tokio::test]
    async fn delete_removes() {
        let s = MemoryStore::default();
        get_or_create_key(&s, "a").await.unwrap();
        s.delete("a").await.unwrap();
        assert!(s.get("a").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn failing_store_propagates_unavailable() {
        let s = MemoryStore::failing();
        assert!(matches!(
            get_or_create_key(&s, "a").await,
            Err(KeystoreError::Unavailable(_))
        ));
    }

    #[test]
    fn wipe_zeroes_buffer() {
        let mut raw = [0x5a; 32];
        wipe_bytes(&mut raw);
        assert_eq!(raw, [0u8; 32]);
    }

    #[test]
    fn debug_redacts_key() {
        let k = DbKey([0xab; 32]);
        let dbg = format!("{k:?}");
        assert!(!dbg.contains("ab"));
        assert!(!dbg.contains(&k.to_hex()));
    }
}
