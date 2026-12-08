// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 business model (Task 22 stub): plain row holder until the
//! business lot wires it to QML as a `QAbstractListModel`. The backend
//! stub answers `Unsupported` for every business command meanwhile.

/// Stub business model: holds profile rows, exposes no QML surface yet.
#[derive(Debug, Default)]
pub struct BusinessModel {
    rows: Vec<crate::store::business::BusinessProfileRow>,
}

impl BusinessModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Replace the cached rows (called by the business lot's reload path).
    pub fn reload(&mut self, rows: Vec<crate::store::business::BusinessProfileRow>) {
        self.rows = rows;
    }
}
