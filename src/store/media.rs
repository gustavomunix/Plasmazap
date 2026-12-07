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

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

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
