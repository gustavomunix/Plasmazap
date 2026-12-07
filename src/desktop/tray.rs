// SPDX-License-Identifier: GPL-3.0-or-later
use std::ffi::{c_char, c_void};
use std::pin::Pin;

use cxx_qt_lib::QQmlApplicationEngine;

// C ABI instead of a bridge module: cxx-qt-build 0.8.1 rejects bridge files spread over several
// directories (QTBUG-93443), and src/kde_shim.rs already lives in src/. Linking per notes §C.
unsafe extern "C" {
    fn wap_install_tray_c(engine: *mut c_void, app_id: *const c_char, app_id_len: usize, title: *const c_char, title_len: usize) -> bool;
}

/// Installs the KStatusNotifierItem for the first root window; false (and no changes) when there is none.
pub fn install_tray(engine: Pin<&mut QQmlApplicationEngine>) -> bool {
    let title = crate::kde_shim::ffi::kde_i18nc("@title", "WhatsApp-Plasma").to_string();
    let app_id = crate::APP_ID;
    // SAFETY: the engine is only borrowed for the call and never moved; strings outlive the call.
    unsafe {
        let engine = engine.get_unchecked_mut() as *mut QQmlApplicationEngine as *mut c_void;
        wap_install_tray_c(engine, app_id.as_ptr().cast(), app_id.len(), title.as_ptr().cast(), title.len())
    }
}
