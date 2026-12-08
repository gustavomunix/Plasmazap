// SPDX-License-Identifier: GPL-3.0-or-later
//! Own-profile edits (Task 27, P5-3): push name, about/status text and
//! profile picture. The phone accepts first, then the store moves, so
//! an offline tap never pretends the phone knows. Picture bytes reuse
//! the Task-5 avatar cache (`store::avatars`), never a second cache.
//! Never logs names or picture contents.

use std::path::Path;
use std::sync::Arc;

use super::actor::LinkDriver;
use super::messages::history::SharedDb;
use super::messages::{ErrorCode, ModelDelta};

/// Set the own push name: link first, then the `account` row. An
/// empty (after trim) name is rejected before the link, matching the
/// crate's own validation.
pub async fn set_self_name(
    link: &Arc<dyn LinkDriver>,
    store: &Option<SharedDb>,
    account_id: &str,
    name: &str,
) -> Result<ModelDelta, ErrorCode> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ErrorCode::Internal);
    }
    link.set_self_name(name.to_string())
        .await
        .map_err(|_| ErrorCode::Link)?;
    if let Some(db) = store {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        crate::store::contacts::set_self_name(&conn, account_id, name);
    }
    Ok(ModelDelta::SelfProfileChanged)
}

/// Set the own about/status text (empty clears it): link first, then store.
pub async fn set_self_about(
    link: &Arc<dyn LinkDriver>,
    store: &Option<SharedDb>,
    account_id: &str,
    about: &str,
) -> Result<ModelDelta, ErrorCode> {
    link.set_self_about(about.to_string())
        .await
        .map_err(|_| ErrorCode::Link)?;
    if let Some(db) = store {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        crate::store::contacts::set_self_about(&conn, account_id, about);
    }
    Ok(ModelDelta::SelfProfileChanged)
}

/// Set the own profile picture from a local file: read bytes, link
/// first, then cache through the Task-5 avatar store (`self` key half,
/// `current` picture id — the account row stores only the path).
pub async fn set_self_photo(
    link: &Arc<dyn LinkDriver>,
    store: &Option<SharedDb>,
    media_dir: &Path,
    account_id: &str,
    path: &str,
) -> Result<ModelDelta, ErrorCode> {
    let bytes = std::fs::read(path).map_err(|_| ErrorCode::Storage)?;
    if bytes.is_empty() {
        return Err(ErrorCode::Internal);
    }
    link.set_self_photo(bytes.clone())
        .await
        .map_err(|_| ErrorCode::Link)?;
    let written = crate::store::avatars::write_avatar(media_dir, "self", "current", &bytes)
        .ok_or(ErrorCode::Storage)?;
    if let Some(db) = store {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        crate::store::avatars::record_self_avatar(&conn, account_id, &written);
    }
    Ok(ModelDelta::SelfProfileChanged)
}

/// Remove the own profile picture: link first, then clear the cached
/// copy (file best-effort) and the account row.
pub async fn remove_self_photo(
    link: &Arc<dyn LinkDriver>,
    store: &Option<SharedDb>,
    account_id: &str,
) -> Result<ModelDelta, ErrorCode> {
    let _ = account_id;
    link.remove_self_photo()
        .await
        .map_err(|_| ErrorCode::Link)?;
    if let Some(db) = store {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        let stale = crate::store::avatars::self_avatar_url(&conn)
            .strip_prefix("file://")
            .map(str::to_owned);
        crate::store::avatars::clear_self_avatar(&conn);
        drop(conn);
        if let Some(p) = stale {
            let _ = std::fs::remove_file(p);
        }
    }
    Ok(ModelDelta::SelfProfileChanged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::sync::Mutex;
    use tokio::sync::mpsc;

    use crate::backend::accounts::AccountPaths;
    use crate::backend::keystore::DbKey;
    use crate::backend::messages::{DomainEvent, PairMode};

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[derive(Default)]
    struct FakeProfile {
        names: Mutex<Vec<String>>,
        abouts: Mutex<Vec<String>>,
        photos: Mutex<Vec<Vec<u8>>>,
        removals: Mutex<usize>,
    }

    #[async_trait]
    impl LinkDriver for FakeProfile {
        async fn start(
            &self,
            _paths: &AccountPaths,
            _key: &DbKey,
            _mode: Option<PairMode>,
            _events: mpsc::UnboundedSender<DomainEvent>,
        ) -> Result<(), String> {
            Ok(())
        }
        async fn fetch_history(
            &self,
            _chat: String,
            _oldest_msg_id: String,
            _from_me: bool,
            _ts_ms: i64,
            _count: i32,
        ) -> Result<(), String> {
            Ok(())
        }
        async fn logout(&self) -> Result<(), String> {
            Ok(())
        }
        async fn stop(&self) {}
        async fn set_self_name(&self, name: String) -> Result<(), String> {
            self.names.lock().unwrap().push(name);
            Ok(())
        }
        async fn set_self_about(&self, about: String) -> Result<(), String> {
            self.abouts.lock().unwrap().push(about);
            Ok(())
        }
        async fn set_self_photo(&self, bytes: Vec<u8>) -> Result<(), String> {
            self.photos.lock().unwrap().push(bytes);
            Ok(())
        }
        async fn remove_self_photo(&self) -> Result<(), String> {
            *self.removals.lock().unwrap() += 1;
            Ok(())
        }
    }

    #[tokio::test]
    async fn self_profile_edit_mock() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let db: SharedDb = Arc::new(Mutex::new(conn));
        let fake = Arc::new(FakeProfile::default());
        let link: Arc<dyn LinkDriver> = fake.clone();
        let media_dir = dir.path().join("media");

        // Name: delta + persisted, link saw the trimmed value.
        let delta = set_self_name(&link, &Some(db.clone()), "acc1", "  Me Myself  ")
            .await
            .expect("name");
        assert_eq!(delta, ModelDelta::SelfProfileChanged);
        assert_eq!(fake.names.lock().unwrap().as_slice(), ["Me Myself"]);
        {
            let conn = db.lock().unwrap();
            assert_eq!(
                crate::store::contacts::get_self_profile(&conn),
                ("Me Myself".to_string(), String::new())
            );
        }

        // About: delta + persisted.
        let delta = set_self_about(&link, &Some(db.clone()), "acc1", "busy")
            .await
            .expect("about");
        assert_eq!(delta, ModelDelta::SelfProfileChanged);
        {
            let conn = db.lock().unwrap();
            assert_eq!(
                crate::store::contacts::get_self_profile(&conn),
                ("Me Myself".to_string(), "busy".to_string())
            );
        }

        // Photo: bytes reach the link, cache file + account row persist.
        let photo = dir.path().join("me.jpg");
        std::fs::write(&photo, b"\xff\xd8fake-jpeg").unwrap();
        let delta = set_self_photo(
            &link,
            &Some(db.clone()),
            &media_dir,
            "acc1",
            &photo.to_string_lossy(),
        )
        .await
        .expect("photo");
        assert_eq!(delta, ModelDelta::SelfProfileChanged);
        assert_eq!(fake.photos.lock().unwrap().len(), 1);
        {
            let conn = db.lock().unwrap();
            let url = crate::store::avatars::self_avatar_url(&conn);
            assert!(url.starts_with("file://"), "{url}");
            let path = url.strip_prefix("file://").unwrap();
            assert!(std::path::Path::new(path).exists());
        }

        // Remove: link called, cache cleared.
        let delta = remove_self_photo(&link, &Some(db.clone()), "acc1")
            .await
            .expect("remove");
        assert_eq!(delta, ModelDelta::SelfProfileChanged);
        assert_eq!(*fake.removals.lock().unwrap(), 1);
        {
            let conn = db.lock().unwrap();
            assert_eq!(crate::store::avatars::self_avatar_url(&conn), "");
        }

        // Empty name is rejected before the link.
        assert!(
            set_self_name(&link, &Some(db), "acc1", "   ")
                .await
                .is_err()
        );
        assert_eq!(fake.names.lock().unwrap().len(), 1);
    }
}
