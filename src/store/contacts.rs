// SPDX-License-Identifier: GPL-3.0-or-later
//! `contacts` rows (§6). Queries land in Task 2.

/// One row of `contacts`.
#[derive(Debug, Clone, Default)]
pub struct ContactRow {
    pub jid: String,
    pub push_name: String,
    pub saved_name: String,
    pub business_name: String,
    pub about: String,
    pub avatar_id: Option<String>,
    pub blocked: bool,
    pub is_on_wa: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[test]
    fn contacts_table_exists() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::store::open_p1(&dir.path().join("app.db"), KEY).unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'contacts'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        let _ = ContactRow::default();
    }
}
