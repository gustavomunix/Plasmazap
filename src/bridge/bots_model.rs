// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 bots model (Task 22 stub): plain row holder until the bots
//! lot wires it to QML as a `QAbstractListModel`. The backend stub
//! answers `Unsupported` for every bots command meanwhile.

/// Stub bots model: holds bot JIDs, exposes no QML surface yet.
#[derive(Debug, Default)]
pub struct BotsModel {
    rows: Vec<String>,
}

impl BotsModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Replace the cached rows (called by the bots lot's reload path).
    pub fn reload(&mut self, rows: Vec<String>) {
        self.rows = rows;
    }
}
