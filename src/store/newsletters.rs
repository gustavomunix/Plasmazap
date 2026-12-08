// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 newsletter cache (Task 22 stub): row shape for the `newsletters`
//! table (schema v2, extended by v5). Newsletter *messages* reuse the
//! `chats`/`messages` tables (chat `kind = 'newsletter'`). Writers/queries
//! land with the newsletter lot.

/// Table holding followed/owned newsletters.
pub const TABLE: &str = "newsletters";

/// One `newsletters` row.
#[derive(Debug, Clone, PartialEq)]
pub struct NewsletterRow {
    pub jid: String,
    pub name: String,
    pub description: String,
    pub invite_code: Option<String>,
    pub subscribers: i64,
    pub picture_id: Option<String>,
    pub role: String,
}
