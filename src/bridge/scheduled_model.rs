// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 scheduled-messages model (Task 22 stub): plain row holder
//! until the scheduled lot wires it to QML as a `QAbstractListModel`.
//! The backend stub answers `Unsupported` for every scheduled command
//! meanwhile.

/// Stub scheduled model: holds rows, exposes no QML surface yet.
#[derive(Debug, Default)]
pub struct ScheduledModel {
    rows: Vec<crate::store::scheduled::ScheduledRow>,
}

impl ScheduledModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Replace the cached rows (called by the scheduled lot's reload path).
    pub fn reload(&mut self, rows: Vec<crate::store::scheduled::ScheduledRow>) {
        self.rows = rows;
    }
}
