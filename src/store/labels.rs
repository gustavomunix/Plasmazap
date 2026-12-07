// SPDX-License-Identifier: GPL-3.0-or-later
//! `labels`, `chat_labels`, `message_labels` rows (§6).

/// One row of `labels`.
#[derive(Debug, Clone, Default)]
pub struct LabelRow {
    pub id: String,
    pub name: String,
    pub color: String,
    pub deleted: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[test]
    fn labels_tables_exist() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        for t in ["labels", "chat_labels", "message_labels"] {
            let n: i64 = conn
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [t],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 1, "missing table {t}");
        }
        let _ = LabelRow::default();
    }
}
