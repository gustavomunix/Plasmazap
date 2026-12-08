// SPDX-License-Identifier: GPL-3.0-or-later
//! Profile-picture disk cache (Task 5): files under `<account>/media/avatars/`,
//! keyed by JID + server picture id. The store keeps the `avatar_id` half of
//! the key (already on `chats`/`contacts`) plus the cached `avatar_path` (v3);
//! the bridge exposes `avatarUrl` (`file://` URL or empty) from those columns.
//!
//! Files are plain JPEGs (WhatsApp previews are JPEG); no secrets, so no
//! encryption layer like `media.rs`. Writes are atomic (tmp + rename). All
//! storage errors are logged and swallowed so intake never loses traffic.

use std::path::{Path, PathBuf};

use rusqlite::Connection;

/// Subdirectory of the account `media/` dir holding avatar files.
pub const AVATAR_SUBDIR: &str = "avatars";

/// Chars kept per key half (JIDs and server picture ids are far shorter).
const MAX_PART_LEN: usize = 96;

/// Filesystem-safe key half: ASCII alphanumerics plus `-_.` survive,
/// everything else (including `@` and `/`) folds to `_`, so a hostile id
/// can never escape the avatars dir. Empty input stays empty.
fn safe_part(s: &str) -> String {
    let mut out = String::with_capacity(s.len().min(MAX_PART_LEN));
    for c in s.chars() {
        if out.len() >= MAX_PART_LEN {
            break;
        }
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    out
}

/// File name for `(jid, picture_id)`, or `None` when either half is empty.
pub fn avatar_file_name(jid: &str, picture_id: &str) -> Option<String> {
    let j = safe_part(jid);
    let p = safe_part(picture_id);
    if j.is_empty() || p.is_empty() {
        return None;
    }
    Some(format!("{j}__{p}.jpg"))
}

/// `<media_dir>/avatars` (created on write, never here).
pub fn avatar_dir(media_dir: &Path) -> PathBuf {
    media_dir.join(AVATAR_SUBDIR)
}

/// Cache path for `(jid, picture_id)`, or `None` when either half is empty.
pub fn avatar_cache_path(media_dir: &Path, jid: &str, picture_id: &str) -> Option<PathBuf> {
    avatar_file_name(jid, picture_id).map(|f| avatar_dir(media_dir).join(f))
}

/// `file://` URL for the cached avatar, or `""` when the picture is unknown.
/// Pure (no filesystem probe): callers only record paths for bytes already
/// on disk, and clear them on removal.
pub fn avatar_url(media_dir: &Path, jid: &str, picture_id: Option<&str>) -> String {
    match picture_id {
        Some(id) if !id.is_empty() => match avatar_cache_path(media_dir, jid, id) {
            Some(p) => format!("file://{}", p.to_string_lossy()),
            None => String::new(),
        },
        _ => String::new(),
    }
}

/// Atomically write `bytes` to the cache path for `(jid, picture_id)`,
/// creating the avatars dir. Returns the file path, or `None` on any I/O
/// failure or empty key half.
pub fn write_avatar(
    media_dir: &Path,
    jid: &str,
    picture_id: &str,
    bytes: &[u8],
) -> Option<PathBuf> {
    let path = avatar_cache_path(media_dir, jid, picture_id)?;
    if let Some(parent) = path.parent()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        log::warn!("write_avatar: cannot create {}: {e}", parent.display());
        return None;
    }
    let tmp = path.with_extension("tmp");
    if let Err(e) = std::fs::write(&tmp, bytes) {
        log::warn!("write_avatar: cannot stage {}: {e}", tmp.display());
        return None;
    }
    if let Err(e) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        log::warn!("write_avatar: cannot cache {}: {e}", path.display());
        return None;
    }
    Some(path)
}

/// Which table holds the avatar for a JID. Group/community chats resolve
/// sender avatars from `chats`; user JIDs additionally keep a `contacts`
/// row (the message list resolves sender avatars there).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvatarOwner {
    Chat,
    Contact,
}

fn owner_table(owner: AvatarOwner) -> &'static str {
    match owner {
        AvatarOwner::Chat => "chats",
        AvatarOwner::Contact => "contacts",
    }
}

/// Record a freshly cached avatar: picture id plus file path. Rows that do
/// not exist simply match nothing, so callers need no existence check.
pub fn record_avatar(
    conn: &Connection,
    owner: AvatarOwner,
    jid: &str,
    picture_id: &str,
    path: &Path,
) {
    let table = owner_table(owner);
    let sql = format!("UPDATE {table} SET avatar_id = ?1, avatar_path = ?2 WHERE jid = ?3");
    if let Err(e) = conn.execute(
        &sql,
        rusqlite::params![picture_id, path.to_string_lossy(), jid],
    ) {
        log::warn!("record_avatar failed for {jid} in {table}: {e}");
    }
}

/// Forget a removed or inaccessible avatar. The file itself is removed
/// best-effort by the caller.
pub fn clear_avatar(conn: &Connection, owner: AvatarOwner, jid: &str) {
    let table = owner_table(owner);
    let sql = format!("UPDATE {table} SET avatar_id = NULL, avatar_path = NULL WHERE jid = ?1");
    if let Err(e) = conn.execute(&sql, [jid]) {
        log::warn!("clear_avatar failed for {jid} in {table}: {e}");
    }
}

/// Stored `(avatar_id, avatar_path)` for `jid` (`None`s when the row or the
/// v3 columns are missing).
pub fn stored_avatar(
    conn: &Connection,
    owner: AvatarOwner,
    jid: &str,
) -> (Option<String>, Option<String>) {
    let table = owner_table(owner);
    let sql = format!("SELECT avatar_id, avatar_path FROM {table} WHERE jid = ?1");
    #[cfg(test)]
    crate::store::test_count_query();
    conn.prepare_cached(&sql)
        .and_then(|mut q| q.query_row([jid], |r| Ok((r.get(0)?, r.get(1)?))))
        .unwrap_or((None, None))
}

/// `file://` URL for a stored path, or `""` when unset or the file is gone:
/// an externally deleted cache must not surface as a dangling URL.
fn file_url(path: Option<String>) -> String {
    match path {
        Some(p) if !p.is_empty() && Path::new(&p).exists() => format!("file://{p}"),
        _ => String::new(),
    }
}

/// Stored `avatar_path` rendered as a `file://` URL, or `""` when none is
/// recorded (or its file is gone).
pub fn avatar_url_for(conn: &Connection, owner: AvatarOwner, jid: &str) -> String {
    file_url(stored_avatar(conn, owner, jid).1)
}

/// Record the paired account's own picture (`account.avatar_path`, upserting
/// the row; nothing else writes `account` yet). Returns the stored path.
pub fn record_self_avatar(conn: &Connection, account_id: &str, path: &Path) -> Option<String> {
    let path = path.to_string_lossy().into_owned();
    if let Err(e) = conn.execute(
        "INSERT INTO account(id, avatar_path) VALUES (?1, ?2)
         ON CONFLICT(id) DO UPDATE SET avatar_path = excluded.avatar_path",
        rusqlite::params![account_id, path],
    ) {
        log::warn!("record_self_avatar failed for {account_id}: {e}");
        return None;
    }
    Some(path)
}

/// Forget the paired account's own picture (removal path of `avatar_one`).
pub fn clear_self_avatar(conn: &Connection) {
    if let Err(e) = conn.execute("UPDATE account SET avatar_path = NULL", []) {
        log::warn!("clear_self_avatar failed: {e}");
    }
}

/// The paired account's own picture as a `file://` URL, or `""`.
pub fn self_avatar_url(conn: &Connection) -> String {
    let path: Option<String> = conn
        .query_row("SELECT avatar_path FROM account LIMIT 1", [], |r| r.get(0))
        .unwrap_or(None);
    file_url(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[test]
    fn avatar_cache_path_keys_by_jid_and_picture_id() {
        let media = Path::new("/root/accounts/abc/media");
        let a = avatar_cache_path(media, "5511999999999@s.whatsapp.net", "pic1").unwrap();
        let b = avatar_cache_path(media, "5511999999999@s.whatsapp.net", "pic2").unwrap();
        let c = avatar_cache_path(media, "other@s.whatsapp.net", "pic1").unwrap();
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert!(a.starts_with(media.join(AVATAR_SUBDIR)));
        assert_eq!(a.extension().and_then(|e| e.to_str()), Some("jpg"));
    }

    #[test]
    fn avatar_cache_path_rejects_empty_and_traversal() {
        let media = Path::new("/m");
        assert!(avatar_cache_path(media, "", "pic1").is_none());
        assert!(avatar_cache_path(media, "a@s.whatsapp.net", "").is_none());
        // A hostile picture id must not escape the avatars dir.
        let p = avatar_cache_path(media, "a@s.whatsapp.net", "../../evil").unwrap();
        assert!(p.starts_with(media.join(AVATAR_SUBDIR)));
    }

    #[test]
    fn avatar_url_is_empty_without_picture() {
        let media = Path::new("/m");
        assert_eq!(avatar_url(media, "a@s.whatsapp.net", None), "");
        assert_eq!(avatar_url(media, "a@s.whatsapp.net", Some("")), "");
        let url = avatar_url(media, "a@s.whatsapp.net", Some("pic1"));
        assert!(url.starts_with("file://"), "{url}");
    }

    #[test]
    fn write_avatar_roundtrip_is_atomic() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("media");
        let bytes = b"\xff\xd8fake-jpeg";
        let path = write_avatar(&media, "a@s.whatsapp.net", "p1", bytes).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        // No tmp litter beside the cached file.
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().is_some_and(|x| x == "tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn record_and_read_chat_avatar() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        crate::store::chats::upsert_chat(
            &conn,
            &crate::store::chats::ChatRow {
                jid: "g@g.us".into(),
                kind: "group".into(),
                ..Default::default()
            },
        );
        assert_eq!(avatar_url_for(&conn, AvatarOwner::Chat, "g@g.us"), "");
        let media = dir.path().join("media");
        let path = write_avatar(&media, "g@g.us", "pic9", b"\xff\xd8g").unwrap();
        record_avatar(&conn, AvatarOwner::Chat, "g@g.us", "pic9", &path);
        assert_eq!(
            stored_avatar(&conn, AvatarOwner::Chat, "g@g.us")
                .0
                .as_deref(),
            Some("pic9")
        );
        assert_eq!(
            avatar_url_for(&conn, AvatarOwner::Chat, "g@g.us"),
            format!("file://{}", path.display())
        );
        clear_avatar(&conn, AvatarOwner::Chat, "g@g.us");
        assert_eq!(avatar_url_for(&conn, AvatarOwner::Chat, "g@g.us"), "");
        // Unknown rows read empty and write silently.
        assert_eq!(avatar_url_for(&conn, AvatarOwner::Chat, "ghost@x"), "");
        record_avatar(
            &conn,
            AvatarOwner::Chat,
            "ghost@x",
            "p",
            Path::new("/m/x.jpg"),
        );
    }

    #[test]
    fn dangling_path_reads_empty_until_refresh() {
        // A recorded path whose file was deleted externally must not surface
        // as a dangling `file://` URL; the next refresh re-caches or clears.
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        crate::store::chats::upsert_chat(
            &conn,
            &crate::store::chats::ChatRow {
                jid: "g@g.us".into(),
                kind: "group".into(),
                ..Default::default()
            },
        );
        record_avatar(
            &conn,
            AvatarOwner::Chat,
            "g@g.us",
            "pic9",
            Path::new("/m/avatars/gone.jpg"),
        );
        assert_eq!(
            stored_avatar(&conn, AvatarOwner::Chat, "g@g.us")
                .0
                .as_deref(),
            Some("pic9")
        );
        assert_eq!(avatar_url_for(&conn, AvatarOwner::Chat, "g@g.us"), "");
    }

    #[test]
    fn self_avatar_upserts_and_clears_account_row() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert_eq!(self_avatar_url(&conn), "");
        let media = dir.path().join("media");
        let path = write_avatar(&media, "self@s.whatsapp.net", "p", b"\xff\xd8s").unwrap();
        record_self_avatar(&conn, "acc1", &path);
        assert_eq!(self_avatar_url(&conn), format!("file://{}", path.display()));
        clear_self_avatar(&conn);
        assert_eq!(self_avatar_url(&conn), "");
    }
}
