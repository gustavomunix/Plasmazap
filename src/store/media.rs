// SPDX-License-Identifier: GPL-3.0-or-later
//! `media` rows (§6): encrypted per-file cache index. Queries land in Task 2.

use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};

/// One row of `media`.
#[derive(Debug, Clone, Default)]
pub struct MediaRow {
    pub id: String,
    pub mime: String,
    pub size: i64,
    pub sha256: Option<Vec<u8>>,
    pub enc_sha256: Option<Vec<u8>>,
    pub direct_path: Option<String>,
    pub media_key: Option<Vec<u8>>,
    pub local_path: Option<String>,
    pub thumb_blob: Option<Vec<u8>>,
    pub duration: Option<i64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub waveform: Option<Vec<u8>>,
    pub state: String,
}

/// Per-file AEAD media cache (Task 9): ciphertext lives in `media/`, the
/// `media` table only indexes it. Files are `nonce(12) || AES-256-GCM`
/// under the account key; every error fails closed, never yielding plaintext.
///
/// Thumbnail long edge, matching the chat bubble size class.
pub const THUMB_LONG_EDGE: u32 = 320;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;

/// Cache failures: I/O, crypto/auth, image decoding, or a bad id.
/// Never carries plaintext.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum MediaCacheError {
    /// `media_id` is empty, too long, or outside `[A-Za-z0-9._-]`.
    #[error("invalid media id")]
    InvalidId,
    /// Filesystem failure (dir creation, atomic write, read).
    #[error("media file I/O failed: {0}")]
    Io(String),
    /// Encryption, authentication, or truncated-ciphertext failure.
    #[error("media crypto failed")]
    Crypto,
}

/// Cache file for `media_id` inside `dir` (no traversal: strict charset).
pub fn media_path(dir: &Path, media_id: &str) -> Result<PathBuf, MediaCacheError> {
    let ok = !media_id.is_empty()
        && media_id.len() <= 128
        && media_id != "."
        && media_id != ".."
        && media_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if !ok {
        return Err(MediaCacheError::InvalidId);
    }
    Ok(dir.join(media_id))
}

fn cipher(key: &[u8; 32]) -> Aes256Gcm {
    Aes256Gcm::new(&Key::<Aes256Gcm>::from(*key))
}

/// Encrypt `plaintext` into `dir/media_id` (atomic tmp+rename) without
/// touching the index. The transfer path pairs this with
/// [`mark_media_cached`] so existing CDN columns survive; [`cache_media`]
/// keeps the one-shot behaviour for fresh rows.
pub fn write_media_file(
    dir: &Path,
    key: &[u8; 32],
    media_id: &str,
    plaintext: &[u8],
) -> Result<PathBuf, MediaCacheError> {
    let path = media_path(dir, media_id)?;
    std::fs::create_dir_all(dir).map_err(|e| MediaCacheError::Io(e.to_string()))?;
    let mut nonce_bytes = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce_bytes).map_err(|_| MediaCacheError::Crypto)?;
    let mut out = nonce_bytes.to_vec();
    let nonce = Nonce::try_from(nonce_bytes.as_slice()).map_err(|_| MediaCacheError::Crypto)?;
    out.extend(
        cipher(key)
            .encrypt(&nonce, plaintext)
            .map_err(|_| MediaCacheError::Crypto)?,
    );
    // M-I7 (F5b): stage through a per-attempt unique tmp name — a fixed
    // `.{id}.tmp` let concurrent writers to the same id share (and
    // truncate/rename out from under) each other's staging file. The
    // counter is process-wide; the pid separates processes sharing a
    // cache dir. On any failure the tmp file is cleaned up.
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = dir.join(format!(".{media_id}.{}.{seq}.tmp", std::process::id()));
    let staged = (|| -> std::io::Result<()> {
        std::fs::write(&tmp, &out)?;
        std::fs::rename(&tmp, &path)
    })();
    if let Err(e) = staged {
        let _ = std::fs::remove_file(&tmp);
        return Err(MediaCacheError::Io(e.to_string()));
    }
    Ok(path)
}

/// Mark `id` cached after [`write_media_file`]: records the file path, the
/// decrypted size and the thumbnail without touching the CDN columns.
/// Unknown ids are a no-op; errors are logged and swallowed.
pub fn mark_media_cached(
    conn: &rusqlite::Connection,
    id: &str,
    local_path: &str,
    size: i64,
    thumb: Option<Vec<u8>>,
) {
    if let Err(e) = conn.execute(
        "UPDATE media SET local_path = ?1, size = ?2, thumb_blob = ?3, state = 'cached'
         WHERE id = ?4",
        rusqlite::params![local_path, size, thumb, id],
    ) {
        log::warn!("mark_media_cached failed: {e}");
    }
}

/// Encrypt `plaintext` into `dir/media_id` (atomic tmp+rename) and index it
/// as `state = "cached"`. Returns the indexed row.
pub fn cache_media(
    conn: &rusqlite::Connection,
    dir: &Path,
    key: &[u8; 32],
    media_id: &str,
    mime: &str,
    plaintext: &[u8],
) -> Result<MediaRow, MediaCacheError> {
    let path = write_media_file(dir, key, media_id, plaintext)?;
    let row = MediaRow {
        id: media_id.to_string(),
        mime: mime.to_string(),
        size: plaintext.len() as i64,
        local_path: Some(path.to_string_lossy().into_owned()),
        state: "cached".to_string(),
        ..MediaRow::default()
    };
    insert_media(conn, &row);
    Ok(row)
}

/// Decrypt `dir/media_id`; wrong key, truncation, or tampering all fail
/// closed with [`MediaCacheError::Crypto`].
pub fn load_media_file(
    dir: &Path,
    key: &[u8; 32],
    media_id: &str,
) -> Result<Vec<u8>, MediaCacheError> {
    let path = media_path(dir, media_id)?;
    let blob = std::fs::read(&path).map_err(|e| MediaCacheError::Io(e.to_string()))?;
    if blob.len() < NONCE_LEN + TAG_LEN {
        return Err(MediaCacheError::Crypto);
    }
    let (nonce, ciphertext) = blob.split_at(NONCE_LEN);
    let nonce = Nonce::try_from(nonce).map_err(|_| MediaCacheError::Crypto)?;
    cipher(key)
        .decrypt(&nonce, ciphertext)
        .map_err(|_| MediaCacheError::Crypto)
}

/// Decode `bytes` and downscale to `THUMB_LONG_EDGE`, returning JPEG bytes
/// for `thumb_blob`. `None` for undecodable input (never panics).
pub fn make_thumbnail_jpeg(bytes: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory(bytes).ok()?;
    let thumb = img.thumbnail(THUMB_LONG_EDGE, THUMB_LONG_EDGE);
    let mut buf = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 80)
        .encode_image(&thumb)
        .ok()?;
    (!buf.is_empty()).then_some(buf)
}

fn row_to_media(r: &rusqlite::Row<'_>) -> Result<MediaRow, rusqlite::Error> {
    Ok(MediaRow {
        id: r.get(0)?,
        mime: r.get(1)?,
        size: r.get(2)?,
        sha256: r.get(3)?,
        enc_sha256: r.get(4)?,
        direct_path: r.get(5)?,
        media_key: r.get(6)?,
        local_path: r.get(7)?,
        thumb_blob: r.get(8)?,
        duration: r.get(9)?,
        width: r.get(10)?,
        height: r.get(11)?,
        waveform: r.get(12)?,
        state: r.get(13)?,
    })
}

/// Read one media index row by id; `None` when never indexed. Used by the
/// P2-1 transfer path to build CDN params from the stored columns.
pub fn get_media(conn: &rusqlite::Connection, id: &str) -> Option<MediaRow> {
    #[cfg(test)]
    crate::store::test_count_query();
    conn.prepare_cached(
        "SELECT id, mime, size, sha256, enc_sha256, direct_path, media_key,
            local_path, thumb_blob, duration, width, height, waveform, state
         FROM media WHERE id = ?1",
    )
    .and_then(|mut q| q.query_row([id], row_to_media))
    .ok()
}

/// Media index row by content hash (V9, Task 9vii dedup): identical
/// plaintext under a second id reuses the first cached index row.
/// `None` when the hash was never indexed.
pub fn media_by_sha(conn: &rusqlite::Connection, sha256: &[u8]) -> Option<MediaRow> {
    conn.prepare_cached(
        "SELECT id, mime, size, sha256, enc_sha256, direct_path, media_key,
            local_path, thumb_blob, duration, width, height, waveform, state
         FROM media WHERE sha256 = ?1 LIMIT 1",
    )
    .and_then(|mut q| q.query_row([sha256], row_to_media))
    .ok()
}

/// Messages carrying media in one chat, newest first (V9, Task 9viii):
/// the gallery query. `kinds` empty means any media kind; otherwise
/// only those message kinds (`image`, `video`, …) are returned.
pub fn messages_with_media(
    conn: &rusqlite::Connection,
    chat: &str,
    kinds: &[&str],
    limit: i64,
) -> Vec<crate::store::messages::MessageRow> {
    let canon = crate::store::chats::resolve_canonical(conn, chat);
    let kind_clause = if kinds.is_empty() {
        String::new()
    } else {
        let marks = kinds.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        format!(" AND kind IN ({marks})")
    };
    let sql = format!(
        "SELECT {} FROM messages
         WHERE chat = ? AND media_id IS NOT NULL{kind_clause}
         ORDER BY ts DESC, arrival_id DESC LIMIT ?",
        crate::store::messages::MESSAGE_COLS,
    );
    let params: Vec<&dyn rusqlite::ToSql> = std::iter::once(&canon as &dyn rusqlite::ToSql)
        .chain(kinds.iter().map(|k| k as &dyn rusqlite::ToSql))
        .chain(std::iter::once(&limit as &dyn rusqlite::ToSql))
        .collect();
    conn.prepare(&sql)
        .and_then(|mut q| {
            q.query_map(
                params.as_slice(),
                crate::store::messages::row_to_message_pub,
            )?
            .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default()
}

/// Media index rows for a whole window in one query (F2a item 4), keyed by
/// media id. Unknown ids are simply absent.
pub fn get_media_many(
    conn: &rusqlite::Connection,
    ids: &[String],
) -> std::collections::HashMap<String, MediaRow> {
    use std::collections::HashMap;
    let mut out = HashMap::new();
    if ids.is_empty() {
        return out;
    }
    #[cfg(test)]
    crate::store::test_count_query();
    let marks = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT id, mime, size, sha256, enc_sha256, direct_path, media_key,
            local_path, thumb_blob, duration, width, height, waveform, state
         FROM media WHERE id IN ({marks})"
    );
    let params: Vec<&dyn rusqlite::ToSql> =
        ids.iter().map(|id| id as &dyn rusqlite::ToSql).collect();
    if let Ok(mut q) = conn.prepare(&sql)
        && let Ok(rows) = q.query_map(params.as_slice(), row_to_media)
    {
        for row in rows.flatten() {
            out.insert(row.id.clone(), row);
        }
    }
    out
}

/// Move `media.id` to `state` (`pending` → `downloading` → `cached`, or
/// `expired`/`failed`). Unknown ids are a no-op; storage errors are logged
/// and swallowed like [`insert_media`] so transfers never lose traffic.
pub fn update_media_state(conn: &rusqlite::Connection, id: &str, state: &str) {
    if let Err(e) = conn.execute(
        "UPDATE media SET state = ?1 WHERE id = ?2",
        rusqlite::params![state, id],
    ) {
        log::warn!("update_media_state failed: {e}");
    }
}

/// Refresh the CDN columns after a phone reupload (`direct_path` rotated by
/// the retry notification). Keeps `local_path`/`thumb_blob` (stale bytes are
/// overwritten by the fresh download that follows).
#[allow(clippy::too_many_arguments)]
pub fn update_media_cdn(
    conn: &rusqlite::Connection,
    id: &str,
    direct_path: &str,
    media_key: &[u8],
    sha256: &[u8],
    enc_sha256: &[u8],
    size: i64,
) {
    if let Err(e) = conn.execute(
        "UPDATE media SET direct_path = ?1, media_key = ?2, sha256 = ?3,
            enc_sha256 = ?4, size = ?5 WHERE id = ?6",
        rusqlite::params![direct_path, media_key, sha256, enc_sha256, size, id,],
    ) {
        log::warn!("update_media_cdn failed: {e}");
    }
}

/// Insert or replace the media index row for `media.id`.
/// Storage errors are logged and swallowed so intake never loses traffic.
pub fn insert_media(conn: &rusqlite::Connection, media: &MediaRow) {
    if let Err(e) = conn.execute(
        "INSERT INTO media(id, mime, size, sha256, enc_sha256, direct_path, media_key,
            local_path, thumb_blob, duration, width, height, waveform, state)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)
         ON CONFLICT(id) DO UPDATE SET
           mime = excluded.mime, size = excluded.size, sha256 = excluded.sha256,
           enc_sha256 = excluded.enc_sha256, direct_path = excluded.direct_path,
           media_key = excluded.media_key, local_path = excluded.local_path,
           thumb_blob = excluded.thumb_blob, duration = excluded.duration,
           width = excluded.width, height = excluded.height,
           waveform = excluded.waveform, state = excluded.state",
        rusqlite::params![
            media.id,
            media.mime,
            media.size,
            media.sha256,
            media.enc_sha256,
            media.direct_path,
            media.media_key,
            media.local_path,
            media.thumb_blob,
            media.duration,
            media.width,
            media.height,
            media.waveform,
            media.state,
        ],
    ) {
        log::warn!("insert_media failed: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const FILE_KEY: [u8; 32] = [0x5a; 32];

    fn jpeg_bytes(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        let mut buf = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 90)
            .encode_image(&image::DynamicImage::ImageRgb8(img))
            .unwrap();
        buf
    }

    #[test]
    fn media_file_encrypted_at_rest() {
        let dir = tempfile::tempdir().unwrap();
        let media_dir = dir.path().join("media");
        let plaintext = b"not actually an image, just bytes with repetition repetition repetition";
        let row = cache_media(
            &crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap(),
            &media_dir,
            &FILE_KEY,
            "mid-enc-1",
            "application/octet-stream",
            plaintext,
        )
        .unwrap();
        assert_eq!(
            row.local_path.as_deref(),
            Some(media_dir.join("mid-enc-1").to_str().unwrap())
        );
        // Stored bytes are ciphertext, not plaintext.
        let stored = std::fs::read(media_dir.join("mid-enc-1")).unwrap();
        assert_ne!(stored.as_slice(), plaintext.as_slice());
        assert!(stored.len() > plaintext.len());
        // Roundtrip through the cache decrypts.
        assert_eq!(
            load_media_file(&media_dir, &FILE_KEY, "mid-enc-1")
                .unwrap()
                .as_slice(),
            plaintext.as_slice()
        );
        // Wrong key fails closed instead of returning garbage.
        assert!(load_media_file(&media_dir, &[0x11; 32], "mid-enc-1").is_err());
        // Index row exists for the cached file.
        assert_eq!(row.state.as_str(), "cached");
    }

    #[test]
    fn thumbnail_is_small_jpeg() {
        let big = jpeg_bytes(1600, 1200);
        let thumb = make_thumbnail_jpeg(&big).unwrap();
        assert!(thumb.len() < big.len());
        assert_eq!(&thumb[0..2], &[0xFF, 0xD8]);
        let decoded = image::load_from_memory(&thumb).unwrap();
        assert!(decoded.width() <= 320 && decoded.height() <= 320);
        // Garbage is not an image: no thumbnail, no panic.
        assert!(make_thumbnail_jpeg(b"definitely not image data").is_none());
    }

    #[test]
    fn media_path_rejects_traversal() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["../evil", "a/b", "", ".."] {
            assert!(media_path(dir.path(), bad).is_err(), "id accepted: {bad:?}");
        }
        assert_eq!(
            media_path(dir.path(), "mid-1").unwrap(),
            dir.path().join("mid-1")
        );
    }

    #[test]
    fn get_media_returns_indexed_row() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        assert!(get_media(&conn, "missing").is_none());
        insert_media(
            &conn,
            &MediaRow {
                id: "mid-get".to_string(),
                mime: "image/jpeg".to_string(),
                size: 7,
                direct_path: Some("/enc/file".to_string()),
                media_key: Some(vec![9u8; 32]),
                state: "pending".to_string(),
                ..MediaRow::default()
            },
        );
        let row = get_media(&conn, "mid-get").expect("indexed row reads back");
        assert_eq!(row.mime, "image/jpeg");
        assert_eq!(row.size, 7);
        assert_eq!(row.direct_path.as_deref(), Some("/enc/file"));
        assert_eq!(row.media_key, Some(vec![9u8; 32]));
        assert_eq!(row.state, "pending");
    }

    #[test]
    fn update_media_state_moves_pending_to_cached() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        insert_media(
            &conn,
            &MediaRow {
                id: "mid-state".to_string(),
                mime: "video/mp4".to_string(),
                size: 9,
                state: "pending".to_string(),
                ..MediaRow::default()
            },
        );
        update_media_state(&conn, "mid-state", "downloading");
        assert_eq!(get_media(&conn, "mid-state").unwrap().state, "downloading");
        update_media_state(&conn, "mid-state", "cached");
        assert_eq!(get_media(&conn, "mid-state").unwrap().state, "cached");
        // Unknown ids are a no-op, never an error.
        update_media_state(&conn, "mid-nope", "cached");
    }

    #[test]
    fn update_media_cdn_refreshes_direct_path_after_reupload() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        insert_media(
            &conn,
            &MediaRow {
                id: "mid-cdn".to_string(),
                mime: "image/jpeg".to_string(),
                size: 3,
                direct_path: Some("/enc/old".to_string()),
                state: "expired".to_string(),
                ..MediaRow::default()
            },
        );
        update_media_cdn(
            &conn, "mid-cdn", "/enc/new", &[4u8; 32], &[5u8; 32], &[6u8; 32], 11,
        );
        let row = get_media(&conn, "mid-cdn").unwrap();
        assert_eq!(row.direct_path.as_deref(), Some("/enc/new"));
        assert_eq!(row.media_key, Some(vec![4u8; 32]));
        assert_eq!(row.sha256, Some(vec![5u8; 32]));
        assert_eq!(row.enc_sha256, Some(vec![6u8; 32]));
        assert_eq!(row.size, 11);
    }

    #[test]
    fn media_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        insert_media(
            &conn,
            &MediaRow {
                id: "mid1".to_string(),
                mime: "image/jpeg".to_string(),
                size: 42,
                state: "ready".to_string(),
                ..MediaRow::default()
            },
        );
        let (n, mime, size): (i64, String, i64) = conn
            .query_row(
                "SELECT count(*), mime, size FROM media WHERE id = 'mid1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((n, mime.as_str(), size), (1, "image/jpeg", 42));
        let _ = MediaRow::default();
    }

    /// F2a item 4: the window fetches all its media rows in one query.
    #[test]
    fn get_media_many_batches_one_window() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for id in ["a", "b"] {
            insert_media(
                &conn,
                &MediaRow {
                    id: id.into(),
                    mime: "image/jpeg".into(),
                    size: 42,
                    state: "cached".into(),
                    ..MediaRow::default()
                },
            );
        }
        let many = get_media_many(&conn, &["a".into(), "b".into(), "zz".into()]);
        assert_eq!(many.len(), 2);
        assert_eq!(many["a"].size, 42);
        assert_eq!(get_media(&conn, "a").map(|r| r.size), Some(42));
        assert!(get_media_many(&conn, &[]).is_empty());
    }

    #[test]
    fn media_table_exists() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'media'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        let _ = MediaRow::default();
    }

    /// M-I7 (F5b): concurrent writers to the same cache id each stage
    /// through their own tmp file; the final file is one intact write
    /// and no tmp files are left behind.
    #[test]
    fn concurrent_writers_same_id_leave_valid_file_and_no_tmp() {
        let dir = tempfile::tempdir().unwrap();
        let media_dir = dir.path().join("media");
        let payloads: Vec<Vec<u8>> = (0..8)
            .map(|i| vec![b'A' + i as u8; 4096 * (i + 1)])
            .collect();
        std::thread::scope(|scope| {
            for payload in &payloads {
                let media_dir = media_dir.clone();
                scope.spawn(move || {
                    write_media_file(&media_dir, &FILE_KEY, "shared-id", payload).unwrap();
                });
            }
        });
        let loaded = load_media_file(&media_dir, &FILE_KEY, "shared-id").unwrap();
        assert!(
            payloads.iter().any(|p| p == &loaded),
            "final file must be exactly one intact write, got {} bytes",
            loaded.len()
        );
        let leftovers: Vec<_> = std::fs::read_dir(&media_dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "tmp leftovers: {leftovers:?}");
    }
    /// V9 (Task 9vii/viii): sha dedup lookup and per-chat media queries.
    #[test]
    fn media_by_sha_and_messages_with_media() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        insert_media(
            &conn,
            &MediaRow {
                id: "mid1".into(),
                sha256: Some(vec![1, 2, 3]),
                ..MediaRow::default()
            },
        );
        let found = media_by_sha(&conn, &[1, 2, 3]).expect("sha hits");
        assert_eq!(found.id, "mid1");
        assert!(media_by_sha(&conn, &[9, 9]).is_none());
        for (id, kind, media) in [
            ("m1", "image", Some("mid1")),
            ("m2", "video", Some("mid1")),
            ("m3", "text", None),
        ] {
            let m = crate::store::messages::MessageRow {
                chat: "c@s.whatsapp.net".to_string(),
                id: id.to_string(),
                sender: "s@s.whatsapp.net".to_string(),
                kind: kind.to_string(),
                media_id: media.map(str::to_string),
                ts: 10,
                ..crate::store::messages::MessageRow::default()
            };
            assert!(crate::store::messages::upsert_message(&conn, &m));
        }
        let images = messages_with_media(&conn, "c@s.whatsapp.net", &["image"], 10);
        assert_eq!(
            images.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["m1"]
        );
        let any = messages_with_media(&conn, "c@s.whatsapp.net", &[], 10);
        assert_eq!(any.len(), 2);
    }
}
