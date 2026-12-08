// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 privacy/blocking cache (Task 22 stub): row shapes for the
//! `blocked` and `privacy_cache` tables (schema v5). Writers/queries land
//! with the privacy lot.

/// Table holding blocked JIDs.
pub const BLOCKED_TABLE: &str = "blocked";
/// Table holding cached privacy settings.
pub const PRIVACY_TABLE: &str = "privacy_cache";

/// One `blocked` row.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockedRow {
    pub jid: String,
    pub ts_ms: i64,
}
