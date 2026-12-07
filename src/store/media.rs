// SPDX-License-Identifier: GPL-3.0-or-later
//! `media` rows (§6): encrypted per-file cache index. Queries land in Task 2.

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

    #[test]
    fn media_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        insert_media(&conn, &MediaRow {
            id: "mid1".to_string(),
            mime: "image/jpeg".to_string(),
            size: 42,
            state: "ready".to_string(),
            ..MediaRow::default()
        });
        let (n, mime, size): (i64, String, i64) = conn
            .query_row("SELECT count(*), mime, size FROM media WHERE id = 'mid1'", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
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
