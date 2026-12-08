// SPDX-License-Identifier: GPL-3.0-or-later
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
