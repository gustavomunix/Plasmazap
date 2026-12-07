// SPDX-License-Identifier: GPL-3.0-or-later
//! `calls` rows (§6).

/// One row of `calls`.
#[derive(Debug, Clone, Default)]
pub struct CallRow {
    pub id: String,
    pub peer: String,
    pub group: Option<String>,
    pub video: bool,
    pub direction: String,
    pub outcome: String,
    pub started: i64,
    pub duration: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[test]
    fn calls_table_exists() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'calls'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        let _ = CallRow::default();
    }
}
