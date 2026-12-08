// SPDX-License-Identifier: GPL-3.0-or-later
//! Wave-4 business cache (Task 22 stub): row shapes for the
//! `business_profiles` and `catalog_products` tables (schema v5).
//! Writers/queries land with the business lot.

/// Table holding cached business profiles.
pub const PROFILE_TABLE: &str = "business_profiles";
/// Table holding cached catalog products.
pub const CATALOG_TABLE: &str = "catalog_products";

/// One `business_profiles` row.
#[derive(Debug, Clone, PartialEq)]
pub struct BusinessProfileRow {
    pub jid: String,
    pub name: String,
    pub description: String,
    pub cover_id: Option<String>,
}

/// One `catalog_products` row.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogProductRow {
    pub id: String,
    pub jid: String,
    pub title: String,
    pub price_text: String,
    pub image_url: Option<String>,
}
