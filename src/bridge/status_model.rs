// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 status list model (Task 22 stub): plain row holder until the
//! status lot wires it to QML as a `QAbstractListModel`. The backend
//! stub answers `Unsupported` for every status command meanwhile.

/// Stub status model: holds rows, exposes no QML surface yet.
#[derive(Debug, Default)]
pub struct StatusModel {
    rows: Vec<crate::store::status::StatusRow>,
}

impl StatusModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Replace the cached rows (called by the status lot's reload path).
    pub fn reload(&mut self, rows: Vec<crate::store::status::StatusRow>) {
        self.rows = rows;
    }
}
