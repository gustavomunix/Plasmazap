// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 scheduled-message cache (Task 22 stub): row shape for the
//! `scheduled_local` table (schema v5). Writers/queries land with the
//! scheduled lot.

/// Table holding locally scheduled messages.
pub const TABLE: &str = "scheduled_local";

/// One `scheduled_local` row.
#[derive(Debug, Clone, PartialEq)]
pub struct ScheduledRow {
    pub id: String,
    pub chat: String,
    pub body: String,
    pub quoted_id: Option<String>,
    pub due_ts_ms: i64,
    pub done: bool,
}
