// SPDX-License-Identifier: GPL-3.0-or-later
// The Task 13 `WaLink::chat_action` match combines a dozen crate client
// futures into one async block; the compiler-suggested depth covers it.
#![recursion_limit = "256"]
// Force-link for `cargo test` (notes §D).
extern crate cxx_qt_lib_extras;

use std::sync::OnceLock;

pub mod backend;
pub mod bridge;
pub mod debug_names;
pub mod desktop;
#[path = "bridge/kde_shim.rs"]
pub mod kde_shim;
pub mod store;

pub const APP_ID: &str = "io.github.whatsapp_plasma.WhatsAppPlasma";
pub const BIN_NAME: &str = "whatsapp-plasma";

/// User-visible application display name (F2a item 1): the KAboutData
/// display name behind the window title, plus the tray strings. Pairing
/// and device names in `backend::session` and the keystore labels
/// intentionally keep their own values and never use this.
pub const DISPLAY_NAME: &str = "Plasmazap";

pub fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .thread_name("wap-tokio")
            .enable_all()
            .build()
            .expect("tokio runtime")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// F2a item 1: the user-visible display name is Plasmazap, not the
    /// repository/binary name.
    #[test]
    fn display_name_is_plasmazap() {
        assert_eq!(DISPLAY_NAME, "Plasmazap");
    }
}
