// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 newsletter list model (Task 22 stub): plain row holder until
//! the newsletter lot wires it to QML as a `QAbstractListModel`. The
//! backend stub answers `Unsupported` for every newsletter command
//! meanwhile.

/// Stub newsletter model: holds rows, exposes no QML surface yet.
#[derive(Debug, Default)]
pub struct NewsletterModel {
    rows: Vec<crate::store::newsletters::NewsletterRow>,
}

impl NewsletterModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Replace the cached rows (called by the newsletter lot's reload path).
    pub fn reload(&mut self, rows: Vec<crate::store::newsletters::NewsletterRow>) {
        self.rows = rows;
    }
}
