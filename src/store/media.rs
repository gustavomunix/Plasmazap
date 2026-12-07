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
    let tmp = dir.join(format!(".{media_id}.tmp"));
    std::fs::write(&tmp, &out).map_err(|e| MediaCacheError::Io(e.to_string()))?;
    std::fs::rename(&tmp, &path).map_err(|e| MediaCacheError::Io(e.to_string()))?;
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
        log::warn!("insert_media failed for {}: {e}", media.id);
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
}
