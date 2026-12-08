// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 privacy/blocklist model (Task 22 stub): plain row holder until
//! the privacy lot wires it to QML as a `QAbstractListModel`. The backend
//! stub answers `Unsupported` for every privacy command meanwhile.

/// Stub privacy model: holds blocked rows, exposes no QML surface yet.
#[derive(Debug, Default)]
pub struct PrivacyModel {
    rows: Vec<crate::store::privacy::BlockedRow>,
}

impl PrivacyModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Replace the cached rows (called by the privacy lot's reload path).
    pub fn reload(&mut self, rows: Vec<crate::store::privacy::BlockedRow>) {
        self.rows = rows;
    }
}
