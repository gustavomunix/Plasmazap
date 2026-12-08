// SPDX-License-Identifier: GPL-3.0-or-later
//! Own-profile edits (Task 27, P5-3): push name, about/status text and
//! profile picture. The phone accepts first, then the store moves, so
//! an offline tap never pretends the phone knows. Picture bytes reuse
//! the Task-5 avatar cache (`store::avatars`), never a second cache.
//! Never logs names or picture contents.

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;

use super::actor::LinkDriver;
use super::messages::history::SharedDb;
use super::messages::{Command, ErrorCode, ModelDelta};

/// Live-link operations the self-profile edits need. Local to this
/// module (the brief's file list) for the same reason as
/// `contacts::ContactsOps`: the production adapter over the crate
/// `Client` must be wired where the client handle lives
/// (session/actor — outside this lot's files). Until then the
/// synchronous `handle_command` below answers `Unsupported`
/// explicitly instead of silently dropping edits.
#[async_trait]
pub trait ProfileOps: Send + Sync {
    async fn set_self_name(&self, name: String) -> Result<(), String>;
    async fn set_self_about(&self, about: String) -> Result<(), String>;
    async fn set_self_photo(&self, bytes: Vec<u8>) -> Result<(), String>;
    async fn remove_self_photo(&self) -> Result<(), String>;
}

/// Set the own push name: link first, then the `account` row. An
/// empty (after trim) name is rejected before the link, matching the
/// crate's own validation.
pub async fn set_self_name(
    link: &Arc<dyn ProfileOps>,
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
        if !crate::store::contacts::set_self_name(&conn, account_id, name) {
            return Err(ErrorCode::Storage);
        }
    }
    Ok(ModelDelta::SelfProfileChanged)
}

/// Set the own about/status text (empty clears it): link first, then
/// store. The value is trimmed once here so the link (which trims to
/// decide clear-vs-set) and the stored copy always agree.
pub async fn set_self_about(
    link: &Arc<dyn ProfileOps>,
    store: &Option<SharedDb>,
    account_id: &str,
    about: &str,
) -> Result<ModelDelta, ErrorCode> {
    let about = about.trim();
    link.set_self_about(about.to_string())
        .await
        .map_err(|_| ErrorCode::Link)?;
    if let Some(db) = store {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        if !crate::store::contacts::set_self_about(&conn, account_id, about) {
            return Err(ErrorCode::Storage);
        }
    }
    Ok(ModelDelta::SelfProfileChanged)
}

/// Largest accepted self-photo payload. The crate forwards the bytes
/// as the profile picture unchanged, so this backend owns the
/// contract: JPEG SOI magic and a sane size bound, checked before the
/// link ever sees the file (a PNG or oversize pick is rejected here,
/// not as a generic link failure on the phone).
const MAX_SELF_PHOTO_BYTES: usize = 8 * 1024 * 1024;

fn is_jpeg(bytes: &[u8]) -> bool {
    bytes.len() >= 2 && bytes[..2] == [0xff, 0xd8]
}

/// Set the own profile picture from a local file: read bytes, link
/// first, then cache through the Task-5 avatar store (`self` key half,
/// `current` picture id — the account row stores only the path).
pub async fn set_self_photo(
    link: &Arc<dyn ProfileOps>,
    store: &Option<SharedDb>,
    media_dir: &Path,
    account_id: &str,
    path: &str,
) -> Result<ModelDelta, ErrorCode> {
    let bytes = std::fs::read(path).map_err(|_| ErrorCode::Storage)?;
    if bytes.is_empty() || bytes.len() > MAX_SELF_PHOTO_BYTES || !is_jpeg(&bytes) {
        return Err(ErrorCode::Internal);
    }
    link.set_self_photo(bytes.clone())
        .await
        .map_err(|_| ErrorCode::Link)?;
    let written = crate::store::avatars::write_avatar(media_dir, "self", "current", &bytes)
        .ok_or(ErrorCode::Storage)?;
    if let Some(db) = store {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        crate::store::avatars::record_self_avatar(&conn, account_id, &written)
            .ok_or(ErrorCode::Storage)?;
    }
    Ok(ModelDelta::SelfProfileChanged)
}

/// Synchronous Task-22 dispatch entry. Every self-profile mutation
/// needs the live `ProfileOps` adapter (see the trait docs), which
/// this lot cannot wire from its file list, so each command answers
/// `Unsupported` explicitly; the actor surfaces that error instead
/// of pretending the edit landed.
pub fn handle_command(
    _cmd: Command,
    _link: &Arc<dyn LinkDriver>,
    _store: &Option<SharedDb>,
) -> Result<Option<ModelDelta>, ErrorCode> {
    Err(ErrorCode::Unsupported)
}

/// Remove the own profile picture: link first, then clear the cached
/// copy (file best-effort) and the account row.
pub async fn remove_self_photo(
    link: &Arc<dyn ProfileOps>,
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

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[derive(Default)]
    struct FakeProfile {
        names: Mutex<Vec<String>>,
        abouts: Mutex<Vec<String>>,
        photos: Mutex<Vec<Vec<u8>>>,
        removals: Mutex<usize>,
    }

    #[async_trait]
    impl ProfileOps for FakeProfile {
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
        let link: Arc<dyn ProfileOps> = fake.clone();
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
        assert_eq!(fake.photos.lock().unwrap()[0], b"\xff\xd8fake-jpeg");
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

        // Non-JPEG and oversize picks are rejected before the link.
        let png = dir.path().join("me.png");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\n").unwrap();
        assert!(
            set_self_photo(
                &link,
                &Some(db.clone()),
                &media_dir,
                "acc1",
                &png.to_string_lossy(),
            )
            .await
            .is_err()
        );
        let big = dir.path().join("big.jpg");
        let mut big_bytes = vec![0xff, 0xd8];
        big_bytes.resize(MAX_SELF_PHOTO_BYTES + 1, 0);
        std::fs::write(&big, &big_bytes).unwrap();
        assert!(
            set_self_photo(
                &link,
                &Some(db.clone()),
                &media_dir,
                "acc1",
                &big.to_string_lossy(),
            )
            .await
            .is_err()
        );
        assert_eq!(fake.photos.lock().unwrap().len(), 1);

        // Empty name is rejected before the link.
        assert!(
            set_self_name(&link, &Some(db), "acc1", "   ")
                .await
                .is_err()
        );
        assert_eq!(fake.names.lock().unwrap().len(), 1);
    }
}
