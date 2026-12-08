// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 status cache (Task 22 stub): row shapes for the `statuses` and
//! `status_mutes` tables (schema v5). Writers/queries land with the status
//! lot; this module only pins the table names and the row contract.

/// Table holding posted/received status items.
pub const TABLE: &str = "statuses";
/// Table holding muted status senders.
pub const MUTES_TABLE: &str = "status_mutes";

/// One `statuses` row.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusRow {
    pub status_id: String,
    pub sender_jid: String,
    pub ts_ms: i64,
    pub kind: String,
    pub body: String,
    pub media_id: Option<String>,
    pub privacy: String,
    pub revoked: bool,
    pub expired: bool,
}
